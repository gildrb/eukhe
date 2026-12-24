use std::collections::HashMap;
use std::fmt;
use std::sync::{LazyLock, OnceLock};

use eukhe_bend::rules::cvar::expand;
use eukhe_bend::rules::cvar_layers as cl;
use eukhe_types::cvar::{Aliases, Binds, Command, ExpandError, ParseError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod table;

#[cfg(test)]
mod tests;

pub(crate) const OFF_WORDS: &[&str] = &["off", "none"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CvarType {
  Bool,
  Nat,
  NatOrOff,
  Text,
  Choice(&'static [&'static str]),
  List,
  ChoiceList(&'static [&'static str]),
  Json,
}

impl CvarType {
  #[must_use]
  pub fn admits(self, value: &Value) -> bool {
    match self {
      CvarType::Bool => value.is_boolean(),
      CvarType::Nat => value.is_u64(),
      CvarType::NatOrOff => {
        CvarType::Nat.admits(value) || CvarType::Choice(OFF_WORDS).admits(value)
      }
      CvarType::Text => value.is_string(),
      CvarType::Choice(options) => value.as_str().is_some_and(|text| options.contains(&text)),
      CvarType::List => value
        .as_array()
        .is_some_and(|items| items.iter().all(Value::is_string)),
      CvarType::ChoiceList(options) => value.as_array().is_some_and(|items| {
        items
          .iter()
          .all(|item| CvarType::Choice(options).admits(item))
      }),
      CvarType::Json => true,
    }
  }

  #[must_use]
  pub fn parse(self, text: &str) -> Option<Value> {
    match self {
      CvarType::Bool => match text {
        "true" | "on" | "yes" | "1" => Some(Value::Bool(true)),
        "false" | "off" | "no" | "0" => Some(Value::Bool(false)),
        _ => None,
      },
      CvarType::Nat => text.parse::<u64>().ok().map(Value::from),
      CvarType::NatOrOff => CvarType::Nat
        .parse(text)
        .or_else(|| CvarType::Choice(OFF_WORDS).parse(text)),
      CvarType::Text => Some(Value::String(text.to_string())),
      CvarType::Choice(options) => options
        .contains(&text)
        .then(|| Value::String(text.to_string())),
      CvarType::List | CvarType::ChoiceList(_) => {
        let value = if text.trim_start().starts_with('[') {
          serde_json::from_str::<Value>(text).ok()?
        } else {
          Value::Array(
            text
              .split(',')
              .map(str::trim)
              .filter(|item| !item.is_empty())
              .map(|item| Value::String(item.to_string()))
              .collect(),
          )
        };
        self.admits(&value).then_some(value)
      }
      CvarType::Json => serde_json::from_str(text).ok(),
    }
  }

  #[must_use]
  pub fn name(self) -> String {
    match self {
      CvarType::Bool => "a bool".to_string(),
      CvarType::Nat => "a whole number".to_string(),
      CvarType::NatOrOff => "a whole number, off or none".to_string(),
      CvarType::Text => "a text".to_string(),
      CvarType::Choice(options) => format!("one of {}", options.join(", ")),
      CvarType::List => "a list".to_string(),
      CvarType::ChoiceList(options) => format!("a list of {}", options.join(", ")),
      CvarType::Json => "JSON".to_string(),
    }
  }
}

#[must_use]
pub fn value_text(value: &Value) -> String {
  match value {
    Value::String(text) => text.clone(),
    Value::Bool(_) | Value::Number(_) | Value::Null | Value::Array(_) | Value::Object(_) => {
      value.to_string()
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CvarScope {
  Global,
  Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Init {
  Bool(bool),
  Nat(u64),
  Text(&'static str),
  EmptyList,
  List(&'static [&'static str]),
  Null,
}

impl Init {
  #[must_use]
  pub fn value(self) -> Value {
    match self {
      Init::Bool(value) => Value::Bool(value),
      Init::Nat(value) => Value::from(value),
      Init::Text(value) => Value::String(value.to_string()),
      Init::EmptyList => Value::Array(Vec::new()),
      Init::List(items) => Value::Array(
        items
          .iter()
          .map(|item| Value::String((*item).to_string()))
          .collect(),
      ),
      Init::Null => Value::Null,
    }
  }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decl {
  pub id: &'static str,
  pub ty: CvarType,
  pub scope: CvarScope,
  pub persist: bool,
  pub replicate: bool,
  pub init: Init,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flag {
  Persist,
  Replicate,
}

impl Flag {
  fn model(self) -> cl::Flag {
    match self {
      Flag::Persist => cl::Flag::Persist,
      Flag::Replicate => cl::Flag::Replicate,
    }
  }
}

impl Decl {
  pub(super) fn in_document<'a>(&self, document: &'a Value) -> Option<&'a Value> {
    self
      .id
      .split('.')
      .try_fold(document, |node, key| node.get(key))
      .filter(|value| !value.is_null())
  }

  fn model(&self, number: u64, default: u64) -> cl::Decl {
    cl::Decl {
      id: number,
      ty: match self.ty {
        CvarType::Bool => cl::Ty::Bool,
        CvarType::Nat
        | CvarType::NatOrOff
        | CvarType::Text
        | CvarType::Choice(_)
        | CvarType::List
        | CvarType::ChoiceList(_)
        | CvarType::Json => cl::Ty::Nat,
      },
      local: self.scope == CvarScope::Local,
      persist: self.persist,
      replicate: self.replicate,
      init: self.model_val(Some(&self.init.value()), default),
    }
  }

  fn model_val(&self, value: Option<&Value>, reference: u64) -> cl::Val {
    match (self.ty, value) {
      (CvarType::Bool, Some(Value::Bool(b))) => cl::Val::Bool(*b),
      (CvarType::Bool, _) => cl::Val::Nat(reference),
      (ty, Some(value)) if ty.admits(value) => cl::Val::Nat(reference),
      _ => cl::Val::Bool(false),
    }
  }
}

/// # Panics
fn place(n: u64, len: usize) -> usize {
  match usize::try_from(n) {
    Ok(at) if at < len => at,
    _ => panic!("the cvar core answered the number {n}, past the {len} it was sent"),
  }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
  Duplicate { id: &'static str },
  BadDefault { id: &'static str },
}

impl fmt::Display for RegistryError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      RegistryError::Duplicate { id } => write!(f, "cvar `{id}` is declared twice"),
      RegistryError::BadDefault { id } => {
        write!(f, "the default of cvar `{id}` does not have its type")
      }
    }
  }
}

impl std::error::Error for RegistryError {}

#[derive(Debug, PartialEq)]
pub struct Registry {
  decls: &'static [Decl],
  index: HashMap<&'static str, usize>,
  model: Vec<cl::Decl>,
}

impl Registry {
  /// # Errors
  pub fn new(decls: &'static [Decl]) -> Result<Self, RegistryError> {
    let mut index: HashMap<&'static str, usize> = HashMap::with_capacity(decls.len());
    let mut model = Vec::with_capacity(decls.len());
    for (at, decl) in decls.iter().enumerate() {
      let number = *index.entry(decl.id).or_insert(at);
      model.push(decl.model(number as u64, at as u64));
    }
    let refused_id = |n| decls[place(n, decls.len())].id;
    match cl::refusal(&model) {
      None => Ok(Self {
        decls,
        index,
        model,
      }),
      Some(cl::Refusal::Twice(n)) => Err(RegistryError::Duplicate { id: refused_id(n) }),
      Some(cl::Refusal::BadInit(n)) => Err(RegistryError::BadDefault { id: refused_id(n) }),
    }
  }

  fn number(&self, id: &str) -> usize {
    self.index.get(id).copied().unwrap_or(self.decls.len())
  }

  #[must_use]
  pub fn find(&self, id: &str) -> Option<&'static Decl> {
    let decls: &'static [Decl] = self.decls;
    self.index.get(id).map(|at| &decls[*at])
  }

  #[must_use]
  pub fn decls(&self) -> &'static [Decl] {
    self.decls
  }
}

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| match Registry::new(table::DECLS) {
  Ok(registry) => registry,
  Err(error) => panic!("the cvar table is broken: {error}"),
});

/// # Panics
#[must_use]
pub fn registry() -> &'static Registry {
  &REGISTRY
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Set {
  pub id: String,
  pub value: Value,
}

impl Set {
  pub(super) fn write_line(&self, out: &mut String) {
    use std::fmt::Write as _;
    let command = Command::Set {
      id: self.id.clone(),
      value: value_text(&self.value),
    };
    let _ = writeln!(out, "{command}");
  }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Sets(pub Vec<Set>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
  Config,
  Agent,
}

impl LayerKind {
  fn model(self) -> cl::Layer {
    match self {
      LayerKind::Config => cl::Layer::Config,
      LayerKind::Agent => cl::Layer::Agent,
    }
  }
}

struct Refs<'a> {
  registry: &'a Registry,
  values: Vec<&'a Value>,
}

impl<'a> Refs<'a> {
  fn new(registry: &'a Registry) -> Self {
    Self {
      registry,
      values: Vec::new(),
    }
  }

  fn value_of(&mut self, at: usize, value: &'a Value) -> cl::Val {
    let reference = (self.registry.decls.len() + self.values.len()) as u64;
    self.values.push(value);
    self.registry.decls[at].model_val(Some(value), reference)
  }

  fn bind(&mut self, set: &'a Set) -> cl::Bind {
    let at = self.registry.number(&set.id);
    let val = if at < self.registry.decls.len() {
      self.value_of(at, &set.value)
    } else {
      cl::Val::Nat(0)
    };
    cl::Bind { id: at as u64, val }
  }

  fn binds(&mut self, sets: &'a Sets) -> Vec<cl::Bind> {
    sets.0.iter().map(|set| self.bind(set)).collect()
  }

  fn value(&self, val: cl::Val) -> Value {
    match val {
      cl::Val::Bool(b) => Value::Bool(b),
      cl::Val::Nat(n) => {
        let decls = self.registry.decls;
        let at = place(n, decls.len() + self.values.len());
        match at.checked_sub(decls.len()) {
          Some(given) => self.values[given].clone(),
          None => decls[at].init.value(),
        }
      }
    }
  }

  fn set(&self, bind: cl::Bind) -> Set {
    Set {
      id: self.registry.decls[place(bind.id, self.registry.decls.len())]
        .id
        .to_string(),
      value: self.value(bind.val),
    }
  }
}

impl Sets {
  #[must_use]
  pub fn written(&self, registry: &Registry, flag: Flag) -> Sets {
    let mut refs = Refs::new(registry);
    let binds = refs.binds(self);
    Sets(
      cl::written(&registry.model, &binds, flag.model())
        .into_iter()
        .map(|bind| refs.set(bind))
        .collect(),
    )
  }

  #[must_use]
  pub fn render(&self) -> String {
    let mut out = String::new();
    for set in &self.0 {
      set.write_line(&mut out);
    }
    out
  }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AgentLayer {
  pub profile: Sets,
  pub sets: Sets,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
  Config,
  Profile,
  Sets,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CvarError {
  Parse(ParseError),
  Expand(ExpandError),
  Undeclared {
    id: String,
  },
  BadValue {
    id: String,
    value: String,
    expected: String,
  },
  Global {
    id: String,
  },
  NotBool {
    id: String,
  },
  Action {
    id: String,
  },
  Document {
    id: String,
  },
}

impl fmt::Display for CvarError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      CvarError::Parse(error) => write!(f, "{error}"),
      CvarError::Expand(error) => write!(f, "{error}"),
      CvarError::Undeclared { id } => write!(f, "no cvar `{id}`"),
      CvarError::BadValue {
        id,
        value,
        expected,
      } => write!(f, "`{value}` is not a value of `{id}` ({expected})"),
      CvarError::Global { id } => write!(
        f,
        "`{id}` is a Global cvar: a session cannot set it (use `/set --global`)"
      ),
      CvarError::NotBool { id } => write!(f, "`{id}` is not a bool: it cannot toggle"),
      CvarError::Action { id } => write!(f, "`action {id}` runs only from a key bind"),
      CvarError::Document { id } => write!(
        f,
        "`{id}` is kept in settings.json only: a cfg file or `/set` cannot set it"
      ),
    }
  }
}

impl std::error::Error for CvarError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CvarWriteError {
  Cvar(CvarError),
  Io(String),
}

impl fmt::Display for CvarWriteError {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    match self {
      CvarWriteError::Cvar(error) => write!(f, "{error}"),
      CvarWriteError::Io(message) => write!(f, "{message}"),
    }
  }
}

impl std::error::Error for CvarWriteError {}

#[derive(Debug, Clone)]
pub struct Cvars {
  registry: &'static Registry,
  config: Sets,
  family: Vec<AgentLayer>,
  resolved: OnceLock<Vec<(Value, bool)>>,
}

impl PartialEq for Cvars {
  fn eq(&self, other: &Self) -> bool {
    self.registry == other.registry && self.config == other.config && self.family == other.family
  }
}

struct Model<'a> {
  refs: Refs<'a>,
  config: Vec<cl::Bind>,
  family: Vec<(Vec<cl::Bind>, Vec<cl::Bind>)>,
}

impl<'a> Model<'a> {
  fn of(cvars: &'a Cvars) -> Self {
    let mut refs = Refs::new(cvars.registry);
    let config = refs.binds(&cvars.config);
    let family = cvars
      .family
      .iter()
      .map(|agent| (refs.binds(&agent.profile), refs.binds(&agent.sets)))
      .collect();
    Self {
      refs,
      config,
      family,
    }
  }

  fn chain(&self) -> Vec<cl::Agent<'_>> {
    self
      .family
      .iter()
      .map(|(profile, sets)| cl::Agent { profile, sets })
      .collect()
  }
}

impl Cvars {
  #[must_use]
  pub fn new(registry: &'static Registry, config: Sets) -> Self {
    Self {
      registry,
      config,
      family: vec![AgentLayer::default()],
      resolved: OnceLock::new(),
    }
  }

  #[must_use]
  pub fn registry(&self) -> &'static Registry {
    self.registry
  }

  #[must_use]
  pub fn config(&self) -> &Sets {
    &self.config
  }

  pub(super) fn into_config(self) -> Sets {
    self.config
  }

  #[must_use]
  pub fn family(&self) -> &[AgentLayer] {
    &self.family
  }

  pub fn set_family(&mut self, family: Vec<AgentLayer>) {
    self.family = family;
    if self.family.is_empty() {
      self.family.push(AgentLayer::default());
    }
    self.resolved.take();
  }

  #[must_use]
  pub fn agent(&self) -> &AgentLayer {
    &self.family[self.family.len() - 1]
  }

  fn layer_mut(&mut self, target: Target) -> &mut Sets {
    self.resolved.take();
    let last = self.family.len() - 1;
    match target {
      Target::Config => &mut self.config,
      Target::Profile => &mut self.family[last].profile,
      Target::Sets => &mut self.family[last].sets,
    }
  }

  #[must_use]
  pub fn child(&self) -> Self {
    let mut family = self.family.clone();
    family.push(AgentLayer::default());
    Self {
      registry: self.registry,
      config: self.config.clone(),
      family,
      resolved: OnceLock::new(),
    }
  }

  fn resolved(&self) -> &[(Value, bool)] {
    self.resolved.get_or_init(|| {
      let model = Model::of(self);
      let values = cl::values(&self.registry.model, &model.config, &model.chain());
      assert_eq!(
        values.len(),
        self.registry.decls.len(),
        "the cvar core answered a value per cvar"
      );
      values
        .into_iter()
        .map(|resolved| (model.refs.value(resolved.value), resolved.layered))
        .collect()
    })
  }

  /// # Panics
  fn resolved_of(&self, decl: &Decl) -> &(Value, bool) {
    match self.registry.index.get(decl.id) {
      Some(&at) => &self.resolved()[at],
      None => panic!("cvar `{}` is not in this registry", decl.id),
    }
  }

  /// # Panics
  #[must_use]
  pub fn value(&self, decl: &Decl) -> Value {
    self.resolved_of(decl).0.clone()
  }

  /// # Panics
  #[must_use]
  pub fn layered(&self, decl: &Decl) -> Option<Value> {
    let (value, set) = self.resolved_of(decl);
    set.then(|| value.clone())
  }

  #[must_use]
  pub fn value_of(&self, id: &str) -> Option<Value> {
    let at = *self.registry.index.get(id)?;
    Some(self.resolved()[at].0.clone())
  }

  /// # Panics
  #[must_use]
  pub fn bool(&self, decl: &Decl) -> bool {
    match &self.resolved_of(decl).0 {
      Value::Bool(value) => *value,
      other => panic!("cvar `{}` is not a bool: {other}", decl.id),
    }
  }

  /// # Panics
  #[must_use]
  pub fn nat(&self, decl: &Decl) -> u64 {
    match self.as_u64(decl) {
      Some(value) => value,
      None => panic!("cvar `{}` is not a whole number", decl.id),
    }
  }

  pub(super) fn as_u64(&self, decl: &Decl) -> Option<u64> {
    self.resolved_of(decl).0.as_u64()
  }

  /// # Panics
  #[must_use]
  pub fn text(&self, decl: &Decl) -> String {
    self.text_ref(decl).to_string()
  }

  pub(super) fn text_ref(&self, decl: &Decl) -> &str {
    match &self.resolved_of(decl).0 {
      Value::String(value) => value,
      other => panic!("cvar `{}` is not a text: {other}", decl.id),
    }
  }

  #[must_use]
  pub fn optional_text(&self, decl: &Decl) -> Option<String> {
    let trimmed = self.text_ref(decl).trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
  }

  /// # Panics
  #[must_use]
  pub fn list(&self, decl: &Decl) -> Vec<String> {
    match &self.resolved_of(decl).0 {
      Value::Array(items) => items
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect(),
      other => panic!("cvar `{}` is not a list: {other}", decl.id),
    }
  }

  #[must_use]
  pub fn replicated(&self) -> Vec<Set> {
    self
      .registry
      .decls()
      .iter()
      .filter(|decl| decl.replicate)
      .map(|decl| Set {
        id: decl.id.to_string(),
        value: self.value(decl),
      })
      .collect()
  }

  /// # Errors
  /// # Panics
  pub fn check(&self, kind: LayerKind, id: &str, text: &str) -> Result<Set, CvarError> {
    document_key(id)?;
    let at = self.registry.number(id);
    let decl = self.registry.decls.get(at);
    let parsed = decl.and_then(|decl| decl.ty.parse(text));
    let set = cl::Bind {
      id: at as u64,
      val: decl.map_or(cl::Val::Nat(0), |decl| decl.model_val(parsed.as_ref(), 0)),
    };
    let id = id.to_string();
    match (
      cl::check(&self.registry.model, kind.model(), set),
      decl,
      parsed,
    ) {
      (cl::Check::Undeclared, _, _) => Err(CvarError::Undeclared { id }),
      (cl::Check::Global, _, _) => Err(CvarError::Global { id }),
      (cl::Check::BadType, Some(decl), _) => Err(CvarError::BadValue {
        id,
        value: text.to_string(),
        expected: decl.ty.name(),
      }),
      (cl::Check::Valid, Some(_), Some(value)) => Ok(Set { id, value }),
      (verdict, _, _) => {
        panic!("the cvar core answered {verdict:?} for `{id}` = `{text}`, which it was not sent")
      }
    }
  }

  pub fn execute(
    &mut self,
    target: Target,
    commands: &[Command],
    aliases: &mut Aliases,
    binds: &mut Binds,
  ) -> Vec<CvarError> {
    let kind = match target {
      Target::Config => LayerKind::Config,
      Target::Profile | Target::Sets => LayerKind::Agent,
    };
    let mut errors = Vec::new();
    for command in commands {
      let outcome = match command {
        Command::Set { id, value } => self.check(kind, id, value).map(Some),
        Command::Toggle { id } => self.toggled(kind, id).map(Some),
        Command::Alias { name, body } => {
          aliases.define(name.clone(), body.clone());
          Ok(None)
        }
        Command::Bind { key, body } => {
          binds.push(key.clone(), body.clone());
          Ok(None)
        }
        Command::Action { id } => Err(CvarError::Action { id: id.clone() }),
        Command::Run { .. } => expand(std::slice::from_ref(command), aliases)
          .map(|expanded| {
            errors.extend(self.execute(target, &expanded, aliases, binds));
            None
          })
          .map_err(CvarError::Expand),
      };
      match outcome {
        Ok(sets) => self.layer_mut(target).0.extend(sets),
        Err(error) => errors.push(error),
      }
    }
    errors
  }

  fn toggled(&self, kind: LayerKind, id: &str) -> Result<Set, CvarError> {
    document_key(id)?;
    let number = self.registry.number(id);
    let model = Model::of(self);
    let id = id.to_string();
    match cl::toggle(
      &self.registry.model,
      &model.config,
      &model.chain(),
      kind.model(),
      number as u64,
    ) {
      cl::Toggle::Undeclared => Err(CvarError::Undeclared { id }),
      cl::Toggle::Global => Err(CvarError::Global { id }),
      cl::Toggle::NotBool => Err(CvarError::NotBool { id }),
      cl::Toggle::Flip(cl::Bind {
        val: cl::Val::Bool(value),
        ..
      }) => Ok(Set {
        id,
        value: Value::Bool(value),
      }),
      cl::Toggle::Flip(set) => {
        panic!("the cvar core flipped `{id}` to {set:?}, which is not a Bool")
      }
    }
  }
}

fn document_key(id: &str) -> Result<(), CvarError> {
  if table::DOCUMENTS.iter().any(|decl| decl.id == id) {
    return Err(CvarError::Document { id: id.to_string() });
  }
  Ok(())
}

#[must_use]
pub fn document_sets(registry: &Registry, merged: &Value, global_only: &Value) -> Sets {
  let mut refs = Refs::new(registry);
  let mut sets_of = |document| -> Vec<cl::Bind> {
    registry
      .decls
      .iter()
      .enumerate()
      .filter_map(|(at, decl)| {
        decl.in_document(document).map(|value| cl::Bind {
          id: at as u64,
          val: refs.value_of(at, value),
        })
      })
      .collect()
  };
  let merged = sets_of(merged);
  let global = sets_of(global_only);
  Sets(
    cl::document(&registry.model, &merged, &global)
      .into_iter()
      .map(|bind| refs.set(bind))
      .collect(),
  )
}
