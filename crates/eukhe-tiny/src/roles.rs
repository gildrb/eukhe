use eukhe_bend::wire::WireError;
use eukhe_bend::{decide, Entry};

use crate::catalog::{CatalogModel, CATALOG};

pub const LOCAL_PREFIX: &str = "local/";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
  Tiny,
  Judge,
  Translate,
  Speech,
  Dictation,
}

impl Role {
  pub const ALL: [Role; 5] = [
    Role::Tiny,
    Role::Judge,
    Role::Translate,
    Role::Speech,
    Role::Dictation,
  ];

  #[must_use]
  pub fn id(self) -> &'static str {
    match self {
      Role::Tiny => "tiny",
      Role::Judge => "judge",
      Role::Translate => "translate",
      Role::Speech => "speech",
      Role::Dictation => "dictation",
    }
  }

  #[must_use]
  pub fn takes_remote(self) -> bool {
    match self {
      Role::Tiny | Role::Judge | Role::Translate => true,
      Role::Speech | Role::Dictation => false,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Candidate {
  Local(String),
  Remote(String),
}

impl Candidate {
  #[must_use]
  pub fn parse(selector: &str) -> Candidate {
    match selector.strip_prefix(LOCAL_PREFIX) {
      Some(id) => Candidate::Local(id.to_owned()),
      None => Candidate::Remote(selector.to_owned()),
    }
  }

  #[must_use]
  pub fn local_model(&self) -> Option<&'static CatalogModel> {
    match self {
      Candidate::Local(id) => crate::catalog::find(id),
      Candidate::Remote(_) => None,
    }
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FallbackChain {
  Unset,
  Explicit(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleSettings {
  pub primary: String,
  pub fallback: FallbackChain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick<T> {
  Use(T),
  Unavailable,
}

#[must_use]
pub fn pick<'a, T: PartialEq>(chain: &'a [T], up: &[T]) -> Pick<&'a T> {
  let all: Vec<&T> = chain.iter().chain(up).collect();
  decide(
    Entry::Tiny,
    |writer| {
      for models in [chain, up] {
        writer.count(models.len());
        for model in models {
          let id = all
            .iter()
            .position(|other| *other == model)
            .unwrap_or(all.len());
          writer.count(id);
        }
      }
    },
    |reader| {
      Ok(match reader.tag_of(2, "a pick")? {
        0 => {
          let bound = u32::try_from(chain.len()).unwrap_or(u32::MAX);
          let at = reader.tag_of(bound, "a model of the chain")?;
          match usize::try_from(at).ok().and_then(|at| chain.get(at)) {
            Some(model) => Pick::Use(model),
            None => {
              return Err(WireError::Malformed {
                at: 0,
                expected: "a model of the chain",
              });
            }
          }
        }
        1.. => Pick::Unavailable,
      })
    },
  )
}

const TRANSLATE_FIRST: &str = "lfm2.5-350m";

#[must_use]
pub fn chain(role: Role, settings: &RoleSettings, session_model: &str) -> Vec<Candidate> {
  let mut selectors: Vec<Candidate> = Vec::new();
  if !settings.primary.is_empty() {
    selectors.push(Candidate::parse(&settings.primary));
  }
  match &settings.fallback {
    FallbackChain::Explicit(list) => {
      selectors.extend(list.iter().map(|selector| Candidate::parse(selector)));
    }
    FallbackChain::Unset => {
      let mut local: Vec<&CatalogModel> = CATALOG
        .iter()
        .filter(|model| model.roles.contains(&role))
        .collect();
      match role {
        Role::Translate => local.sort_by_key(|model| model.id != TRANSLATE_FIRST),
        Role::Tiny | Role::Judge | Role::Speech | Role::Dictation => {}
      }
      selectors.extend(
        local
          .into_iter()
          .map(|model| Candidate::Local(model.id.to_owned())),
      );
      if role.takes_remote() && !session_model.is_empty() {
        selectors.push(Candidate::Remote(session_model.to_owned()));
      }
    }
  }
  let mut chain: Vec<Candidate> = Vec::with_capacity(selectors.len());
  for candidate in selectors {
    if !chain.contains(&candidate) {
      chain.push(candidate);
    }
  }
  chain
}
