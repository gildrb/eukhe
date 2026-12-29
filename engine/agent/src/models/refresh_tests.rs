use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use super::*;

fn now() -> SystemTime {
  UNIX_EPOCH + Duration::from_hours(498_514)
}

fn haiku() -> Model {
  ModelRegistry::built_in_catalog_models()
    .iter()
    .find(|model| model.provider == "anthropic" && model.id.as_ref() == "claude-haiku-5-5")
    .cloned()
    .expect("claude-haiku-5-5 in the built-in catalog")
}

fn renamed(model: &Model, id: &str, name: &str) -> Model {
  Model {
    id: id.into(),
    name: name.into(),
    ..model.clone()
  }
}

fn listed(id: &str, name: &str) -> ListedModel {
  ListedModel {
    id: id.to_owned(),
    name: Some(name.to_owned()),
    ..ListedModel::default()
  }
}

#[test]
fn account_lists_keep_first_seen_order_and_metadata() {
  let lists = vec![
    ("a".to_owned(), vec![listed("z", "Z"), listed("b", "First")]),
    (
      "b".to_owned(),
      vec![listed("b", "Second"), listed("a", "A")],
    ),
  ];
  assert_eq!(
    merge_listings(lists, &[]),
    LiveListing::Listed {
      models: vec![listed("z", "Z"), listed("b", "First"), listed("a", "A")],
      warning: None,
    }
  );
}

#[test]
fn a_failed_account_is_visible_even_if_another_returns_an_empty_list() {
  let failure = "account 1: login expired".to_owned();
  assert_eq!(
    merge_listings(
      vec![("b".to_owned(), vec![])],
      std::slice::from_ref(&failure)
    ),
    LiveListing::Listed {
      models: vec![],
      warning: Some(format!("partial model list: {failure}")),
    }
  );
  assert_eq!(
    merge_listings(vec![], std::slice::from_ref(&failure)),
    LiveListing::Failed(failure)
  );
}

#[test]
fn partial_refresh_keeps_prior_additions_without_claiming_missing_models_are_unavailable() {
  let provider = OPENAI_CODEX_PROVIDER_ID;
  let pinned = ModelRegistry::built_in_catalog_models();
  let mut overlay = with_provider_listing(
    RefreshOverlay::default(),
    provider,
    provider_listing(
      pinned,
      provider,
      &[listed("old", "Old"), listed("same", "Before")],
    ),
    "then",
  );
  overlay
    .providers
    .insert("anthropic".to_owned(), vec![haiku()]);
  overlay
    .offered
    .insert("anthropic".to_owned(), BTreeSet::new());
  partial_refresh(
    &mut overlay,
    provider,
    provider_listing(
      pinned,
      provider,
      &[listed("same", "After"), listed("new", "New")],
    ),
    "now",
  );
  assert_eq!(
    overlay.providers[provider]
      .iter()
      .map(|model| (model.id.as_ref(), model.name.as_ref()))
      .collect::<Vec<_>>(),
    [("same", "After"), ("new", "New"), ("old", "Old")]
  );
  assert_eq!(
    overlay.account_offer(provider, "absent"),
    eukhe_types::ai::AccountOffer::NotRefreshed
  );
  assert_eq!(overlay.providers["anthropic"], [haiku()]);
  assert_eq!(
    overlay.offered,
    BTreeMap::from([("anthropic".to_owned(), BTreeSet::new())])
  );
}

fn write_overlay(dir: &Path, models: Vec<Model>) {
  let overlay = RefreshOverlay {
    refreshed_at: "2026-11-13T09:00:00.000Z".to_owned(),
    providers: BTreeMap::from([("anthropic".to_owned(), models)]),
    offered: BTreeMap::new(),
  };
  std::fs::write(
    dir.join(OVERLAY_FILE_NAME),
    serde_json::to_string(&overlay).expect("json"),
  )
  .expect("write overlay");
}

#[test]
fn the_registry_and_the_session_add_the_overlay_and_keep_the_pinned_entries() {
  let dir = tempfile::tempdir().expect("tempdir");
  let haiku = haiku();
  write_overlay(
    dir.path(),
    vec![
      renamed(&haiku, "claude-haiku-5-5", "Overlay copy"),
      renamed(&haiku, "claude-refresh-test", "Refresh Test"),
    ],
  );
  let registry = ModelRegistry::create(
    AuthStorage::create(dir.path()),
    dir.path().join("models.json"),
  );
  let find = |id: &str| -> Vec<Model> {
    registry
      .get_all()
      .filter(|model| model.provider == "anthropic" && model.id.as_ref() == id)
      .cloned()
      .collect()
  };
  assert_eq!(
    (find("claude-haiku-5-5"), find("claude-refresh-test")),
    (
      vec![haiku.clone()],
      vec![renamed(&haiku, "claude-refresh-test", "Refresh Test")]
    )
  );
  let session = crate::lifecycle::create_models(dir.path());
  assert_eq!(
    (
      session
        .models
        .get_model("anthropic", "claude-refresh-test")
        .map(|model| model.name),
      session
        .models
        .get_model("anthropic", "claude-haiku-5-5")
        .map(|model| model.name),
    ),
    (Some("Refresh Test".into()), Some(haiku.name))
  );
}

#[test]
fn a_damaged_overlay_counts_as_empty() {
  let dir = tempfile::tempdir().expect("tempdir");
  std::fs::write(dir.path().join(OVERLAY_FILE_NAME), "{broken").expect("write");
  assert_eq!(load_overlay(dir.path()), RefreshOverlay::default());
}

#[test]
fn a_running_session_joins_the_refreshed_models() {
  let dir = tempfile::tempdir().expect("tempdir");
  let session = crate::lifecycle::create_models(dir.path());
  let added = renamed(&haiku(), "claude-joined-test", "Joined");
  crate::lifecycle::join_refreshed_models(&session.models, std::slice::from_ref(&added));
  assert_eq!(
    session
      .models
      .get_model("anthropic", "claude-joined-test")
      .map(|model| model.name),
    Some("Joined".into())
  );
}

async fn serve_once(body: Value) -> (String, tokio::task::JoinHandle<String>) {
  let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
  let root = format!("http://{}", listener.local_addr().expect("address"));
  let handle = tokio::spawn(async move {
    let (mut socket, _) = listener.accept().await.expect("accept");
    let mut received = Vec::new();
    let mut buffer = [0_u8; 4096];
    while !received.windows(4).any(|window| window == b"\r\n\r\n") {
      let read = socket.read(&mut buffer).await.expect("read");
      assert!(read > 0, "the client closed before the request head");
      received.extend_from_slice(&buffer[..read]);
    }
    let text = body.to_string();
    let response = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
            text.len()
        );
    socket.write_all(response.as_bytes()).await.expect("write");
    socket.shutdown().await.ok();
    String::from_utf8_lossy(&received)
      .lines()
      .next()
      .unwrap_or_default()
      .to_owned()
  });
  (root, handle)
}

#[tokio::test]
async fn a_refresh_saves_the_new_models_and_reports_each_provider() {
  let dir = tempfile::tempdir().expect("tempdir");
  let (root, server) = serve_once(json!({
      "data": [
          { "id": "claude-haiku-5-5", "display_name": "Claude Haiku 5.5" },
          {
              "id": "claude-haiku-5-5-refresh",
              "display_name": "Claude Refresh New",
              "max_input_tokens": 300_000,
              "max_tokens": 50_000
          }
      ],
      "has_more": false
  }))
  .await;
  std::fs::write(
    dir.path().join("models.json"),
    json!({ "providers": { "anthropic": { "baseUrl": root, "apiKey": "sk-test" } } }).to_string(),
  )
  .expect("models.json");
  let session = crate::lifecycle::create_models(dir.path());
  let refreshed = refresh_models(
    dir.path(),
    &session.models,
    &ProviderSelection::Named(vec![
      "anthropic".to_owned(),
      "xai".to_owned(),
      "no-such-provider".to_owned(),
    ]),
    now(),
  )
  .await
  .expect("refresh");
  let added = Model {
    context_window: 300_000,
    max_tokens: 50_000,
    featured: None,
    int: None,
    tps: None,
    ..renamed(&haiku(), "claude-haiku-5-5-refresh", "Claude Refresh New")
  };
  assert_eq!(
    refreshed,
    Refreshed {
      report: ModelsRefreshReport {
        refreshed_at: "2026-11-14T10:00:00.000Z".to_owned(),
        providers: vec![
          ProviderRefresh {
            provider: "anthropic".to_owned(),
            outcome: RefreshOutcome::Refreshed {
              added: vec![AddedModel {
                id: "claude-haiku-5-5-refresh".to_owned(),
                name: "Claude Refresh New".to_owned(),
              }],
              known: 1,
            },
          },
          ProviderRefresh {
            provider: "xai".to_owned(),
            outcome: RefreshOutcome::Skipped {
              reason: SkipReason::NotSignedIn,
            },
          },
          ProviderRefresh {
            provider: "no-such-provider".to_owned(),
            outcome: RefreshOutcome::Skipped {
              reason: SkipReason::NotInCatalog,
            },
          },
        ],
      },
      models: vec![added.clone()],
    }
  );
  assert_eq!(
    (server.await.expect("server"), load_overlay(dir.path())),
    (
      "GET /v1/models?limit=1000 HTTP/1.1".to_owned(),
      RefreshOverlay {
        refreshed_at: "2026-11-14T10:00:00.000Z".to_owned(),
        providers: BTreeMap::from([("anthropic".to_owned(), vec![added])]),
        offered: BTreeMap::from([(
          "anthropic".to_owned(),
          BTreeSet::from([
            "claude-haiku-5-5".to_owned(),
            "claude-haiku-5-5-refresh".to_owned(),
          ]),
        )]),
      }
    )
  );
}
