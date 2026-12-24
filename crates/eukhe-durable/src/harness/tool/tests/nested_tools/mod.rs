mod aborts;
mod calls;
mod progress;
mod version1;

use eukhe_ai::providers::faux::RegisterFauxProviderOptions;

use crate::harness::tests::chat_support::{chat_setup, ChatSetup};

fn setup() -> ChatSetup {
  chat_setup(RegisterFauxProviderOptions::default())
}
