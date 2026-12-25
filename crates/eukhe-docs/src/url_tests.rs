use super::*;

fn names(authored: &str) -> Option<Result<Vec<&str>, UrlError>> {
  Url::parse(authored).map(|url| url.and_then(Url::names))
}

#[test]
fn parses_known_schemes_and_rejects_the_rest() {
  assert_eq!(
    [
      names("repo://src/./lib.rs"),
      names("REPO://a/b/../c"),
      names("memory://"),
      names("skill://s/../t/x.md"),
      names("sftp://host/etc"),
      names("src/a.rs"),
      names("C:/x"),
    ],
    [
      Some(Ok(vec!["src", "lib.rs"])),
      Some(Ok(vec!["a", "c"])),
      Some(Ok(vec![])),
      Some(Ok(vec!["t", "x.md"])),
      Some(Err(UrlError::UnknownScheme {
        scheme: "sftp".to_owned()
      })),
      None,
      None,
    ]
  );
}

#[test]
fn rejects_a_path_above_its_root() {
  assert_eq!(
    [
      names("repo://../x"),
      names("repo://a/../../x"),
      names("agent:///.."),
    ],
    [
      Some(Err(UrlError::Escapes {
        scheme: "repo",
        path: "../x".to_owned()
      })),
      Some(Err(UrlError::Escapes {
        scheme: "repo",
        path: "a/../../x".to_owned()
      })),
      Some(Err(UrlError::Escapes {
        scheme: "agent",
        path: "/..".to_owned()
      })),
    ]
  );
}

fn remote(authored: &str) -> Result<Remote<'_>, UrlError> {
  Url::parse(authored).expect("a URL").and_then(Url::remote)
}

fn at<'a>(host: &'a str, path: &str) -> Remote<'a> {
  Remote {
    host,
    path: path.to_owned(),
  }
}

#[test]
fn an_ssh_url_names_a_host_and_a_path_under_slash_or_the_home() {
  assert_eq!(
    [
      remote("ssh://box/etc/hosts"),
      remote("SSH://me@box.lan/a/./b//c/../d"),
      remote("ssh://box"),
      remote("ssh://box/"),
      remote("ssh://box/~"),
      remote("ssh://box/~/notes/a.md"),
      remote("ssh://box/~notes/a.md"),
      remote("ssh://box/a/~/b"),
      remote("ssh://box/~/-rf"),
      remote("ssh://box/x'; rm -rf ~ #"),
    ],
    [
      at("box", "/etc/hosts"),
      at("me@box.lan", "/a/b/d"),
      at("box", "/"),
      at("box", "/"),
      at("box", "."),
      at("box", "notes/a.md"),
      at("box", "/~notes/a.md"),
      at("box", "/a/~/b"),
      at("box", "-rf"),
      at("box", "/x'; rm -rf ~ #"),
    ]
    .map(Ok)
  );
}

#[test]
fn an_ssh_url_rejects_an_option_or_shell_text_as_host_and_a_path_above_its_root() {
  let host = |host: &str| {
    Err(UrlError::Host {
      host: host.to_owned(),
    })
  };
  let escapes = |path: &str| {
    Err(UrlError::Escapes {
      scheme: "ssh",
      path: path.to_owned(),
    })
  };
  assert_eq!(
    [
      remote("ssh:///etc/hosts"),
      remote("ssh://-oProxyCommand=touch%20x/etc"),
      remote("ssh://box;id/etc"),
      remote("ssh://$(id)/etc"),
      remote("ssh://box id/etc"),
      remote("ssh://`id`/etc"),
      remote("ssh://box:22/etc"),
      remote("ssh://box/../etc"),
      remote("ssh://box/~/../etc"),
      remote("ssh://box/~/a/../../b"),
    ],
    [
      host(""),
      host("-oProxyCommand=touch%20x"),
      host("box;id"),
      host("$(id)"),
      host("box id"),
      host("`id`"),
      host("box:22"),
      escapes("box/../etc"),
      escapes("box/~/../etc"),
      escapes("box/~/a/../../b"),
    ]
  );
}
