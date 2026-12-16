//! Per-subscription operation encoders and decoders for every replicated
//! state in one service subscription (port of `services/state-codec.ts`).
//!
//! Each state member of each instance has its own path dictionary. Snapshots,
//! resets, singleton replacements, and unavailability restart every
//! dictionary; a closed instance drops its own.

use std::collections::HashMap;
use std::sync::Arc;

use crate::delta::{decoder, encoder, Decoder, Encoder, Op, WireOp};
use crate::error::ChordError;
use crate::types::{
    ServiceInstanceAddress, ServiceInstanceSnapshot, ServiceMemberSnapshot, ServiceProviderUpdate,
    ServiceSubscriptionSnapshot,
};

use super::wire::{WireServiceProviderUpdate, WireServiceSubscriptionSnapshot};

/// Converts operation batches between a codec's input and output types.
trait BatchCodec {
    type Input;
    type Output;

    fn transform(&mut self, ops: &[Self::Input]) -> Result<Vec<Self::Output>, ChordError>;
}

impl BatchCodec for Encoder {
    type Input = Op;
    type Output = WireOp;

    fn transform(&mut self, ops: &[Op]) -> Result<Vec<WireOp>, ChordError> {
        Ok(self.encode(ops))
    }
}

impl BatchCodec for Decoder {
    type Input = WireOp;
    type Output = Op;

    fn transform(&mut self, ops: &[WireOp]) -> Result<Vec<Op>, ChordError> {
        Ok(self.decode(ops)?)
    }
}

impl<C: BatchCodec> StateCodecRegistry<C> {
    fn subscription(
        &mut self,
        snapshot: &ServiceSubscriptionSnapshot<C::Input>,
    ) -> Result<ServiceSubscriptionSnapshot<C::Output>, ChordError> {
        self.reset();
        Ok(ServiceSubscriptionSnapshot {
            service_id: snapshot.service_id.clone(),
            mode: snapshot.mode,
            instances: snapshot
                .instances
                .iter()
                .map(|instance| self.instance(instance))
                .collect::<Result<_, _>>()?,
        })
    }

    fn update(
        &mut self,
        update: &ServiceProviderUpdate<C::Input>,
    ) -> Result<ServiceProviderUpdate<C::Output>, ChordError> {
        Ok(match update {
            ServiceProviderUpdate::Reset { snapshot } => ServiceProviderUpdate::Reset {
                snapshot: self.subscription(snapshot)?,
            },
            ServiceProviderUpdate::State {
                instance,
                member,
                sequence,
                ops,
            } => ServiceProviderUpdate::State {
                instance: instance.clone(),
                member: member.clone(),
                sequence: *sequence,
                ops: Arc::from(self.get(instance.as_ref(), member)?.transform(ops)?),
            },
            ServiceProviderUpdate::Replaced { snapshot } => {
                self.reset();
                ServiceProviderUpdate::Replaced {
                    snapshot: self.instance(snapshot)?,
                }
            }
            ServiceProviderUpdate::Spawned { instance } => ServiceProviderUpdate::Spawned {
                instance: self.instance(instance)?,
            },
            ServiceProviderUpdate::Unavailable => {
                self.reset();
                ServiceProviderUpdate::Unavailable
            }
            ServiceProviderUpdate::Closed { instance } => {
                self.remove_instance(instance);
                ServiceProviderUpdate::Closed {
                    instance: instance.clone(),
                }
            }
        })
    }

    fn instance(
        &mut self,
        instance: &ServiceInstanceSnapshot<C::Input>,
    ) -> Result<ServiceInstanceSnapshot<C::Output>, ChordError> {
        let mut members = Vec::with_capacity(instance.members.len());
        for member in &instance.members {
            members.push(match member {
                ServiceMemberSnapshot::Method { name } => {
                    ServiceMemberSnapshot::Method { name: name.clone() }
                }
                ServiceMemberSnapshot::State {
                    name,
                    sequence,
                    ops,
                } => {
                    let ops = self.add(instance.instance.as_ref(), name)?.transform(ops)?;
                    ServiceMemberSnapshot::State {
                        name: name.clone(),
                        sequence: *sequence,
                        ops: Arc::from(ops),
                    }
                }
            });
        }
        Ok(ServiceInstanceSnapshot {
            instance: instance.instance.clone(),
            members,
        })
    }
}

/// A generation owns a separate dictionary for each state member.
type StateKey = (Option<ServiceInstanceAddress>, String);

struct StateCodecRegistry<C> {
    create: fn() -> C,
    entries: HashMap<StateKey, C>,
}

impl<C> StateCodecRegistry<C> {
    fn new(create: fn() -> C) -> Self {
        Self {
            create,
            entries: HashMap::new(),
        }
    }

    fn reset(&mut self) {
        self.entries.clear();
    }

    fn add(
        &mut self,
        instance: Option<&ServiceInstanceAddress>,
        member: &str,
    ) -> Result<&mut C, ChordError> {
        let std::collections::hash_map::Entry::Vacant(slot) =
            self.entries.entry(state_key(instance, member))
        else {
            return Err(ChordError::error(format!(
                "Duplicate service state {}",
                describe_state(instance, member)
            )));
        };
        Ok(slot.insert((self.create)()))
    }

    fn get(
        &mut self,
        instance: Option<&ServiceInstanceAddress>,
        member: &str,
    ) -> Result<&mut C, ChordError> {
        match self.entries.get_mut(&state_key(instance, member)) {
            Some(codec) => Ok(codec),
            None => Err(ChordError::error(format!(
                "Unknown service state {}",
                describe_state(instance, member)
            ))),
        }
    }

    fn remove_instance(&mut self, instance: &ServiceInstanceAddress) {
        self.entries
            .retain(|(address, _), _| address.as_ref() != Some(instance));
    }
}

/// Stateful operation encoders for every replicated state in one service
/// subscription.
pub struct ServiceStateEncoder {
    codecs: StateCodecRegistry<Encoder>,
}

/// Stateful operation decoders for every replicated state in one service
/// subscription.
pub struct ServiceStateDecoder {
    codecs: StateCodecRegistry<Decoder>,
}

/// A fresh encoder for one subscription.
#[must_use]
pub fn create_service_state_encoder() -> ServiceStateEncoder {
    ServiceStateEncoder {
        codecs: StateCodecRegistry::new(encoder),
    }
}

/// A fresh decoder for one subscription.
#[must_use]
pub fn create_service_state_decoder() -> ServiceStateDecoder {
    ServiceStateDecoder {
        codecs: StateCodecRegistry::new(decoder),
    }
}

impl Default for ServiceStateEncoder {
    fn default() -> Self {
        create_service_state_encoder()
    }
}

impl Default for ServiceStateDecoder {
    fn default() -> Self {
        create_service_state_decoder()
    }
}

impl ServiceStateEncoder {
    /// Encode a subscription baseline, restarting every dictionary.
    ///
    /// # Errors
    ///
    /// A duplicate state member.
    pub fn encode_snapshot(
        &mut self,
        snapshot: &ServiceSubscriptionSnapshot,
    ) -> Result<WireServiceSubscriptionSnapshot, ChordError> {
        self.codecs.subscription(snapshot)
    }

    /// Encode one update.
    ///
    /// # Errors
    ///
    /// A duplicate or unknown state member.
    pub fn encode_update(
        &mut self,
        update: &ServiceProviderUpdate,
    ) -> Result<WireServiceProviderUpdate, ChordError> {
        self.codecs.update(update)
    }
}

impl ServiceStateDecoder {
    /// Decode a subscription baseline, restarting every dictionary.
    ///
    /// # Errors
    ///
    /// A duplicate state member or an undecodable op.
    pub fn decode_snapshot(
        &mut self,
        snapshot: &WireServiceSubscriptionSnapshot,
    ) -> Result<ServiceSubscriptionSnapshot, ChordError> {
        self.codecs.subscription(snapshot)
    }

    /// Decode one update.
    ///
    /// # Errors
    ///
    /// A duplicate or unknown state member, or an undecodable op.
    pub fn decode_update(
        &mut self,
        update: &WireServiceProviderUpdate,
    ) -> Result<ServiceProviderUpdate, ChordError> {
        self.codecs.update(update)
    }
}

fn state_key(instance: Option<&ServiceInstanceAddress>, member: &str) -> StateKey {
    (instance.cloned(), member.to_owned())
}

fn describe_state(instance: Option<&ServiceInstanceAddress>, member: &str) -> String {
    match instance {
        None => member.to_owned(),
        Some(instance) => format!("{}@{}.{member}", instance.key, instance.generation),
    }
}
