use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::content::UserContentBlock;
use super::string_enum::string_enum;
use super::usage::Usage;
use super::{ImageApi, ProviderId};

pub type ImagesInputContent = UserContentBlock;

pub type ImagesOutputContent = UserContentBlock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagesContext {
  pub input: Vec<ImagesInputContent>,
}

string_enum! {
    pub enum ImagesStopReason {
        Stop => "stop",
        Error => "error",
        Aborted => "aborted",
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantImages {
  pub api: ImageApi,
  pub provider: ProviderId,
  pub model: Arc<str>,
  pub output: Vec<ImagesOutputContent>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub response_id: Option<String>,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub usage: Option<Usage>,
  pub stop_reason: ImagesStopReason,
  #[serde(default, skip_serializing_if = "Option::is_none")]
  pub error_message: Option<String>,
  pub timestamp: u64,
}
