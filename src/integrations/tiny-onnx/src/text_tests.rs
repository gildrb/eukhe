use std::path::PathBuf;
use std::time::Instant;

use eukhe_tiny::{
  ChatMessage, ChatRequest, ChatRole, ChatTemplate, Device, Engine, EngineOptions, StopReason,
};

use super::{render, TextEngine};
use crate::runtime::Runtime;

fn title_request() -> ChatRequest {
  ChatRequest {
    messages: vec![
      ChatMessage {
        role: ChatRole::System,
        content: "Write a short title for the user's request.".to_owned(),
      },
      ChatMessage {
        role: ChatRole::User,
        content: "How do I resize a btrfs partition on an encrypted LUKS volume?".to_owned(),
      },
    ],
    prefill: "<title>".to_owned(),
    stop: vec!["</title>".to_owned()],
    max_tokens: 24,
  }
}

#[test]
fn chat_ml_prompt() {
  assert_eq!(
            render(ChatTemplate::ChatMl, &title_request()),
            "<|startoftext|><|im_start|>system\nWrite a short title for the user's request.<|im_end|>\n\
             <|im_start|>user\nHow do I resize a btrfs partition on an encrypted LUKS volume?<|im_end|>\n\
             <|im_start|>assistant\n<title>"
        );
}

/// Needs `EUKHE_TINY_TEST_MODELS` (a directory with `lfm2.5-230m/` and,
/// optionally, `lfm2.5-350m/`, whose graph has a `num_logits_to_keep`
/// input) and `ORT_DYLIB_PATH`; skipped otherwise.
#[test]
fn lfm2_writes_a_title() {
  let Some(models) = std::env::var_os("EUKHE_TINY_TEST_MODELS") else {
    println!("SKIPPED: EUKHE_TINY_TEST_MODELS is not set");
    return;
  };
  let Some(library) = std::env::var_os("ORT_DYLIB_PATH") else {
    println!("SKIPPED: ORT_DYLIB_PATH is not set");
    return;
  };
  for model in ["lfm2.5-230m", "lfm2.5-350m"] {
    let dir = PathBuf::from(&models).join(model);
    if !dir.is_dir() {
      println!("SKIPPED {model}: {} is not a directory", dir.display());
      continue;
    }
    let runtime = Runtime::new(&EngineOptions {
      device: Device::Cpu,
      dtype: String::new(),
      runtime_library: PathBuf::from(&library),
    })
    .expect("runtime options");
    let mut engine = TextEngine::new(dir, ChatTemplate::ChatMl, runtime);
    let started = Instant::now();
    engine.load().expect("load");
    let loaded = started.elapsed();
    let started = Instant::now();
    let reply = engine.chat(&title_request()).expect("chat");
    let generated = started.elapsed();
    println!(
      "{model} title: {:?} ({:?}); load {loaded:?}, chat {generated:?}",
      reply.text, reply.stop
    );
    match reply.stop {
      StopReason::Stop | StopReason::Eos => {}
      StopReason::Length => panic!("{model}: no end within 24 tokens: {reply:?}"),
    }
    assert!(
      !reply.text.trim().is_empty(),
      "{model}: empty title: {reply:?}"
    );
    assert!(
      !reply.text.contains("</title>"),
      "{model}: stop string kept: {reply:?}"
    );
  }
}
