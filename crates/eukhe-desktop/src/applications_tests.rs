use super::*;

fn app(id: &str, name: &str, path: &str) -> Application {
  Application {
    id: id.to_owned(),
    name: name.to_owned(),
    path: PathBuf::from(path),
    state: AppState::NotRunning,
  }
}

#[test]
fn a_name_shared_with_helpers_names_the_regular_app() {
  let apps = [
    app(
      "com.apple.AddressBook",
      "Contacts",
      "/System/Applications/Contacts.app",
    ),
    app(
      "com.apple.people",
      "Contacts",
      "/System/Library/PeopleViewService.appex",
    ),
  ];
  let kind = |app: &Application| {
    if is_app_bundle(&app.path) {
      AppKind::Regular
    } else {
      AppKind::Helper
    }
  };
  assert_eq!(resolve(&apps, "contacts", kind), Ok(Some(&apps[0])));
  assert_eq!(
    resolve(&apps, "contacts", |_| AppKind::Regular),
    Err(AppError::Ambiguous {
      input: "contacts".to_owned(),
      first: apps[0].path.clone(),
      second: apps[1].path.clone(),
    })
  );
}

#[test]
fn urls_and_explicit_routes_open_as_documents() {
  let request = |target: &str, document| OpenRequest {
    target: target.to_owned(),
    activation: Activation::Background,
    document,
  };
  let apps = [app(
    "org.mozilla.firefox",
    "Firefox",
    "/usr/share/applications/firefox.desktop",
  )];
  assert_eq!(
    route(
      &apps,
      &request("https://eukhe.com", DocumentRoute::Default),
      Support::Supported
    ),
    Route::Document
  );
  assert_eq!(
    route(
      &apps,
      &request("org.mozilla.firefox", DocumentRoute::Default),
      Support::Supported
    ),
    Route::Application
  );
  assert_eq!(
    route(
      &apps,
      &request("C:\\x", DocumentRoute::Default),
      Support::Supported
    ),
    Route::Application
  );
  assert_eq!(
    route(
      &apps,
      &request("Firefox", DocumentRoute::Reveal),
      Support::Unsupported
    ),
    Route::Document
  );
}
