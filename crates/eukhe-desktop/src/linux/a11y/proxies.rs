use atspi::{InterfaceSet, Role, StateSet};
use serde::{Deserialize, Deserializer};
use zbus::{names::UniqueName, proxy, ObjectPath, Result, Type};

use super::AxHandle;

#[derive(Deserialize, Type)]
#[serde(transparent)]
#[zbus(signature = "u")]
pub(super) struct NativeRole(Role);

#[derive(Deserialize, Type)]
#[serde(transparent)]
#[zbus(signature = "au")]
pub(super) struct States(StateSet);

#[derive(Deserialize, Type)]
#[serde(transparent)]
#[zbus(signature = "as")]
pub(super) struct Interfaces(InterfaceSet);

#[derive(Type)]
#[zbus(signature = "(so)")]
pub(super) struct Object(pub(super) Option<AxHandle>);

impl<'de> Deserialize<'de> for Object {
  fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
    let (name, path) = <(&str, ObjectPath<'_>)>::deserialize(deserializer)?;
    if path.as_str() == "/org/a11y/atspi/null" {
      return Ok(Self(None));
    }
    let bus = UniqueName::try_from(name).map_err(serde::de::Error::custom)?;
    Ok(Self(Some(AxHandle {
      bus: bus.into_owned(),
      path: path.into_owned(),
    })))
  }
}

#[proxy(
  interface = "org.a11y.Bus",
  default_service = "org.a11y.Bus",
  default_path = "/org/a11y/bus"
)]
pub(super) trait Bus {
  fn get_address(&self) -> Result<String>;
}

#[proxy(interface = "org.a11y.atspi.Accessible")]
pub(super) trait Accessible {
  fn get_children(&self) -> Result<Vec<Object>>;
  fn get_child_at_index(&self, index: i32) -> Result<Object>;
  fn get_application(&self) -> Result<Object>;
  fn get_role_name(&self) -> Result<String>;
  #[zbus(name = "GetRole")]
  fn role(&self) -> Result<NativeRole>;
  #[zbus(name = "GetState")]
  fn states(&self) -> Result<States>;
  #[zbus(name = "GetInterfaces")]
  fn interfaces(&self) -> Result<Interfaces>;
  #[zbus(property)]
  fn name(&self) -> Result<String>;
  #[zbus(property)]
  fn description(&self) -> Result<String>;
  #[zbus(property)]
  fn child_count(&self) -> Result<i32>;
  #[zbus(property)]
  fn parent(&self) -> Result<Object>;
}

impl AccessibleProxy<'_> {
  pub(super) async fn get_role(&self) -> Result<Role> {
    Ok(self.role().await?.0)
  }

  pub(super) async fn get_state(&self) -> Result<StateSet> {
    Ok(self.states().await?.0)
  }

  pub(super) async fn get_interfaces(&self) -> Result<InterfaceSet> {
    Ok(self.interfaces().await?.0)
  }
}

#[proxy(interface = "org.a11y.atspi.Action")]
pub(super) trait Action {
  #[zbus(property, name = "NActions")]
  fn n_actions(&self) -> Result<i32>;
  fn get_name(&self, index: i32) -> Result<String>;
  fn get_key_binding(&self, index: i32) -> Result<String>;
  fn do_action(&self, index: i32) -> Result<bool>;
}

#[proxy(interface = "org.a11y.atspi.Application")]
pub(super) trait Application {
  #[zbus(property)]
  fn toolkit_name(&self) -> Result<String>;
  #[zbus(property)]
  fn version(&self) -> Result<String>;
}

#[proxy(interface = "org.a11y.atspi.Component")]
pub(super) trait Component {
  fn get_extents(&self, coord_type: u32) -> Result<(i32, i32, i32, i32)>;
  fn grab_focus(&self) -> Result<bool>;
}

#[proxy(interface = "org.a11y.atspi.EditableText")]
pub(super) trait EditableText {
  fn set_text_contents(&self, text: &str) -> Result<bool>;
  fn insert_text(&self, position: i32, text: &str, length: i32) -> Result<bool>;
}

#[proxy(interface = "org.a11y.atspi.Text")]
pub(super) trait Text {
  #[zbus(property)]
  fn character_count(&self) -> Result<i32>;
  #[zbus(property)]
  fn caret_offset(&self) -> Result<i32>;
  fn get_text(&self, start: i32, end: i32) -> Result<String>;
  #[zbus(name = "GetNSelections")]
  fn get_n_selections(&self) -> Result<i32>;
  fn get_selection(&self, index: i32) -> Result<(i32, i32)>;
  fn set_caret_offset(&self, offset: i32) -> Result<bool>;
  fn set_selection(&self, index: i32, start: i32, end: i32) -> Result<bool>;
  fn add_selection(&self, start: i32, end: i32) -> Result<bool>;
}

#[proxy(interface = "org.a11y.atspi.Value")]
pub(super) trait Value {
  #[zbus(property)]
  fn current_value(&self) -> Result<f64>;
  #[zbus(property)]
  fn set_current_value(&self, value: f64) -> Result<()>;
}

#[cfg(test)]
#[path = "proxies_tests.rs"]
mod tests;
