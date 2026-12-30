pub(crate) mod autoresearch;
pub mod bounded_output;
pub(crate) mod claims;
pub(crate) mod codemode;
#[cfg(feature = "desktop")]
pub(crate) mod computer;
pub mod documents;
pub(crate) mod editor_permission;
pub(crate) mod env;
pub mod image_dimensions;
pub mod kernel;
pub(crate) mod path_policy;
pub mod ran_effects;
pub mod read_path;
pub mod rlm;
mod runner;
pub(crate) mod shell;
pub(crate) mod skill_expand;
pub(crate) mod tool_contract;
pub mod tool_surface;

#[cfg(feature = "desktop")]
pub use computer::DesktopPort;
pub use env::env_factory;
