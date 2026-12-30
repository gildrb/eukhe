use std::sync::{Arc, Mutex, PoisonError};

use eukhe_ai::providers::faux::{
  faux_assistant_message, FauxAssistantMessageOptions, FauxResponseStep,
};
use eukhe_durable::harness::define::define_extension;
use eukhe_durable::harness::types::Extension;
use eukhe_durable::storage::MemoryStorage;
use eukhe_types::pi_ai::{Message, UserContent, UserMessage};

use super::*;
use crate::orchestration::autonomous::tests::{entries, setup_with, submit, user_texts};
use crate::resources::skills::{
  create_synthetic_source_info, expand_skill_command, Skill, SkillKind, SourceScope,
};

fn skill(name: &str, dir: &std::path::Path) -> Skill {
  let file_path = dir.join("SKILL.md");
  std::fs::write(
    &file_path,
    format!("---\nname: {name}\ndescription: test skill\n---\nUse {name} well."),
  )
  .expect("write skill file");
  Skill {
    name: name.to_string(),
    description: "test skill".to_string(),
    file_path: file_path.clone(),
    base_dir: dir.to_path_buf(),
    source_info: create_synthetic_source_info(
      &file_path.display().to_string(),
      "user",
      SourceScope::User,
      None,
    ),
    disable_model_invocation: false,
    kind: SkillKind::Markdown,
    python: None,
  }
}

fn user_request(text: &str) -> RequestMessages {
  RequestMessages {
    messages: vec![Arc::new(Message::User(UserMessage {
      content: UserContent::Text(text.to_string()),
      timestamp: 0,
    }))],
    force_tool: None,
  }
}

fn text_of(expanded: &RequestMessages) -> String {
  let Message::User(message) = expanded.messages[0].as_ref() else {
    panic!("still a user message");
  };
  let UserContent::Text(text) = &message.content else {
    panic!("still text");
  };
  text.clone()
}

/// A mid-text `/skill:` token expands: the block leads and the
/// surrounding words follow as the request, the block the
/// `expand_skill_command` shape.
#[test]
fn a_mid_text_token_expands_on_the_request() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = vec![skill("web-search", dir.path())];
  let expanded = expand_request(
    user_request("please use /skill:web-search to plan"),
    &skills,
    /*notice*/ None,
  )
  .expect("expands");
  let text = text_of(&expanded);
  let (bare, used) = expand_skill_command("/skill:web-search", &skills);
  assert_eq!(used.map(|skill| skill.name.as_str()), Some("web-search"));
  assert!(text.starts_with(bare.trim_end()), "{text}");
  assert!(text.ends_with("please use to plan"), "{text}");
}

/// Several tokens in one message expand, in order.
#[test]
fn several_tokens_expand_in_order() {
  let dir = tempfile::tempdir().expect("tempdir");
  let one = dir.path().join("one");
  let two = dir.path().join("two");
  std::fs::create_dir_all(&one).expect("mkdir one");
  std::fs::create_dir_all(&two).expect("mkdir two");
  let skills = vec![skill("one", &one), skill("two", &two)];
  let expanded = expand_request(
    user_request("a /skill:one b /skill:two c"),
    &skills,
    /*notice*/ None,
  )
  .expect("expands");
  let text = text_of(&expanded);
  assert_eq!(text.matches("<skill name=").count(), 2, "{text}");
  assert!(text.find("\"one\"") < text.find("\"two\""), "{text}");
  assert!(text.ends_with("a b c"), "{text}");
}

/// An unknown name stays literal: the hook keeps the request.
#[test]
fn an_unknown_name_stays_literal() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = vec![skill("web-search", dir.path())];
  let request = user_request("talk to /skill:gone about it");
  assert_eq!(expand_request(request, &skills, /*notice*/ None), None);
}

/// The bare command line expands into the block alone.
#[test]
fn a_bare_line_expands_into_the_block_alone() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = vec![skill("web-search", dir.path())];
  let expanded = expand_request(
    user_request("/skill:web-search"),
    &skills,
    /*notice*/ None,
  )
  .expect("expands");
  let (bare, used) = expand_skill_command("/skill:web-search", &skills);
  assert_eq!(used.map(|skill| skill.name.as_str()), Some("web-search"));
  assert_eq!(text_of(&expanded), bare);
}

#[test]
fn peer_paths_cannot_invoke_skills() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = vec![skill("web-search", dir.path())];
  let notice = "Peer path: files /skill:web-search notes";
  let request =
    expand_request(user_request("plan"), &skills, Some(notice.to_owned())).expect("peer notice");
  assert_eq!(request.messages[1], user_request(notice).messages[0]);
}

fn test_extension(dir: &Path, skills: Vec<Skill>) -> Arc<Extension> {
  let resources = Arc::new(LoadedResources {
    skills,
    ..LoadedResources::default()
  });
  let claims = Arc::new(Claims::new(dir, "current"));
  define_extension(Extension {
    hooks: vec![hook_registration(resources, claims, dir)],
    ..Extension::named("test.skill-expand")
  })
}

#[tokio::test]
async fn peer_claims_refresh_without_skills_and_stay_out_of_storage() {
  let dir = tempfile::tempdir().expect("tempdir");
  let cwd = dir.path().canonicalize().expect("resolved cwd");
  let peer = Claims::new(&cwd, "peer");
  peer.claim(&[cwd.join("shared.rs")]).expect("peer claim");
  let setup = setup_with(|_| vec![test_extension(&cwd, Vec::new())]);
  let seen = Arc::new(Mutex::new(Vec::new()));
  let recorded = Arc::clone(&seen);
  let record = FauxResponseStep::factory(move |context, _, _, _| {
    let count = context
      .messages()
      .iter()
      .filter_map(|message| {
        let Message::User(UserMessage {
          content: UserContent::Text(text),
          ..
        }) = message
        else {
          return None;
        };
        Some(text.matches("shared.rs").count())
      })
      .sum::<usize>();
    recorded
      .lock()
      .unwrap_or_else(PoisonError::into_inner)
      .push(count);
    Ok(faux_assistant_message(
      "done",
      FauxAssistantMessageOptions::default(),
    ))
  });
  setup.faux.set_responses(vec![record; 3]);
  let (_, root) = setup.open(Arc::new(MemoryStorage::new())).await;
  submit(&root, "first").await;
  submit(&root, "second").await;
  peer.release();
  submit(&root, "third").await;
  assert_eq!(
    user_texts(&entries(&root).await),
    ["first", "second", "third"]
  );
  assert_eq!(
    *seen.lock().unwrap_or_else(PoisonError::into_inner),
    [1, 1, 0]
  );
}

/// On the session's Harness: the stored entry keeps the typed text
/// and the model-facing request carries the expansion.
#[tokio::test]
async fn storage_keeps_the_typed_text_the_request_expands() {
  let dir = tempfile::tempdir().expect("tempdir");
  let skills = vec![skill("web-search", dir.path())];
  let seen: Arc<Mutex<Vec<String>>> = Arc::default();
  let recorded = Arc::clone(&seen);
  let setup = setup_with(|_| vec![test_extension(dir.path(), skills)]);
  setup
    .faux
    .set_responses(vec![FauxResponseStep::Factory(Arc::new(
      move |context, _, _, _| {
        recorded
          .lock()
          .unwrap_or_else(PoisonError::into_inner)
          .push(serde_json::to_string(context.messages()).unwrap());
        Box::pin(async {
          Ok(faux_assistant_message(
            "done",
            FauxAssistantMessageOptions::default(),
          ))
        })
      },
    ))]);
  let (_, root) = setup.open(Arc::new(MemoryStorage::new())).await;
  submit(&root, "/skill:web-search find rust tuis").await;
  let stored = user_texts(&entries(&root).await);
  assert_eq!(stored, vec!["/skill:web-search find rust tuis"]);
  let requests = seen.lock().unwrap_or_else(PoisonError::into_inner);
  assert_eq!(requests.len(), 1, "{requests:?}");
  let messages: Vec<Message> = serde_json::from_str(&requests[0]).expect("messages");
  let request_texts: Vec<String> = messages
    .iter()
    .filter_map(|message| {
      if let Message::User(message) = message {
        match &message.content {
          UserContent::Text(text) => Some(text.clone()),
          UserContent::Blocks(_) => None,
        }
      } else {
        None
      }
    })
    .collect();
  assert!(
    request_texts
      .iter()
      .any(|text| text.starts_with("<skill name=\"web-search\"")),
    "{request_texts:?}"
  );
  assert!(
    request_texts
      .iter()
      .all(|text| !text.contains("/skill:web-search")),
    "{request_texts:?}"
  );
}
