use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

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

const BOOL_TRUE: &[&str] = &["true", "on", "yes", "1"];
const BOOL_FALSE: &[&str] = &["false", "off", "no", "0"];

fn admits_bool(value: &Value, _options: &[&'static str]) -> bool {
  value.is_boolean()
}

fn parse_bool(text: &str, _options: &[&'static str]) -> Option<Value> {
  BOOL_TRUE
    .contains(&text)
    .then_some(Value::Bool(true))
    .or_else(|| BOOL_FALSE.contains(&text).then_some(Value::Bool(false)))
}

fn admits_nat(value: &Value, _options: &[&'static str]) -> bool {
  value.is_u64()
}

fn parse_nat(text: &str, _options: &[&'static str]) -> Option<Value> {
  text.parse::<u64>().ok().map(Value::from)
}

fn admits_nat_or_off(value: &Value, _options: &[&'static str]) -> bool {
  admits_nat(value, &[]) || OFF_WORDS.iter().any(|word| value.as_str() == Some(word))
}

fn parse_nat_or_off(text: &str, _options: &[&'static str]) -> Option<Value> {
  parse_nat(text, &[]).or_else(|| {
    OFF_WORDS
      .contains(&text)
      .then(|| Value::String(text.to_string()))
  })
}

fn admits_text(value: &Value, _options: &[&'static str]) -> bool {
  value.is_string()
}

#[allow(clippy::unnecessary_wraps)] // TypeRow's parse entries share one fallible signature.
fn parse_text(text: &str, _options: &[&'static str]) -> Option<Value> {
  Some(Value::String(text.to_string()))
}

fn admits_choice(value: &Value, options: &[&'static str]) -> bool {
  value.as_str().is_some_and(|text| options.contains(&text))
}

fn parse_choice(text: &str, options: &[&'static str]) -> Option<Value> {
  options
    .contains(&text)
    .then(|| Value::String(text.to_string()))
}

fn admits_list(value: &Value, _options: &[&'static str]) -> bool {
  value
    .as_array()
    .is_some_and(|items| items.iter().all(Value::is_string))
}

fn parse_list_value(text: &str) -> Option<Value> {
  let comma_separated = || {
    Value::Array(
      text
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| Value::String(item.to_string()))
        .collect(),
    )
  };
  if text.trim_start().starts_with('[') {
    serde_json::from_str::<Value>(text).ok()
  } else {
    Some(comma_separated())
  }
}

fn parse_list(text: &str, _options: &[&'static str]) -> Option<Value> {
  parse_list_value(text).filter(|value| admits_list(value, &[]))
}

fn admits_choice_list(value: &Value, options: &[&'static str]) -> bool {
  value
    .as_array()
    .is_some_and(|items| items.iter().all(|item| admits_choice(item, options)))
}

fn parse_choice_list(text: &str, options: &[&'static str]) -> Option<Value> {
  parse_list_value(text).filter(|value| admits_choice_list(value, options))
}

fn admits_json(_value: &Value, _options: &[&'static str]) -> bool {
  true
}

fn parse_json(text: &str, _options: &[&'static str]) -> Option<Value> {
  serde_json::from_str(text).ok()
}

fn name_bool(_options: &[&'static str]) -> String {
  "a bool".to_string()
}

fn name_nat(_options: &[&'static str]) -> String {
  "a whole number".to_string()
}

fn name_nat_or_off(_options: &[&'static str]) -> String {
  "a whole number, off or none".to_string()
}

fn name_text(_options: &[&'static str]) -> String {
  "a text".to_string()
}

fn name_choice(options: &[&'static str]) -> String {
  format!("one of {}", options.join(", "))
}

fn name_list(_options: &[&'static str]) -> String {
  "a list".to_string()
}

fn name_choice_list(options: &[&'static str]) -> String {
  format!("a list of {}", options.join(", "))
}

fn name_json(_options: &[&'static str]) -> String {
  "JSON".to_string()
}

struct TypeRow {
  admits: fn(&Value, &[&'static str]) -> bool,
  parse: fn(&str, &[&'static str]) -> Option<Value>,
  name: fn(&[&'static str]) -> String,
  cl_ty: cl::Ty,
}

const TYPE_ROWS: [TypeRow; 8] = [
  TypeRow {
    admits: admits_bool,
    parse: parse_bool,
    name: name_bool,
    cl_ty: cl::Ty::Bool,
  },
  TypeRow {
    admits: admits_nat,
    parse: parse_nat,
    name: name_nat,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_nat_or_off,
    parse: parse_nat_or_off,
    name: name_nat_or_off,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_text,
    parse: parse_text,
    name: name_text,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_choice,
    parse: parse_choice,
    name: name_choice,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_list,
    parse: parse_list,
    name: name_list,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_choice_list,
    parse: parse_choice_list,
    name: name_choice_list,
    cl_ty: cl::Ty::Nat,
  },
  TypeRow {
    admits: admits_json,
    parse: parse_json,
    name: name_json,
    cl_ty: cl::Ty::Nat,
  },
];

impl CvarType {
  fn index(self) -> usize {
    match self {
      CvarType::Bool => 0,
      CvarType::Nat => 1,
      CvarType::NatOrOff => 2,
      CvarType::Text => 3,
      CvarType::Choice(_) => 4,
      CvarType::List => 5,
      CvarType::ChoiceList(_) => 6,
      CvarType::Json => 7,
    }
  }

  fn row(self) -> &'static TypeRow {
    &TYPE_ROWS[self.index()]
  }

  fn options(self) -> &'static [&'static str] {
    if let CvarType::Choice(options) | CvarType::ChoiceList(options) = self {
      options
    } else {
      &[]
    }
  }

  /// `value` has this type.
  #[must_use]
  pub fn admits(self, value: &Value) -> bool {
    (self.row().admits)(value, self.options())
  }

  #[must_use]
  pub fn parse(self, text: &str) -> Option<Value> {
    (self.row().parse)(text, self.options())
  }

  #[must_use]
  pub fn name(self) -> String {
    (self.row().name)(self.options())
  }
}

#[must_use]
pub fn value_text(value: &Value) -> String {
  if let Value::String(text) = value {
    text.clone()
  } else {
    value.to_string()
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
    if self == Flag::Persist {
      cl::Flag::Persist
    } else {
      cl::Flag::Replicate
    }
  }
}

fn document_path<'a>(document: &'a Value, path: &str) -> Option<&'a Value> {
  path
    .split('.')
    .try_fold(document, |node, key| node.get(key))
    .filter(|value| !value.is_null())
}

impl Decl {
  pub(super) fn in_document<'a>(&self, document: &'a Value) -> Option<&'a Value> {
    document_path(document, self.id)
  }

  fn model(&self, number: u64, default: u64) -> cl::Decl {
    cl::Decl {
      id: number,
      ty: self.ty.row().cl_ty,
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
  usize::try_from(n)
    .ok()
    .filter(|at| *at < len)
    .unwrap_or_else(|| panic!("the cvar core answered the number {n}, past the {len} it was sent"))
}

/// Why a declaration table is not a registry.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RegistryError {
  /// A second declaration of `id`.
  #[error("cvar `{id}` is declared twice")]
  Duplicate { id: &'static str },
  /// The default of `id` does not have its type.
  #[error("the default of cvar `{id}` does not have its type")]
  BadDefault { id: &'static str },
}

/// The checked declarations: each id once, each default of its type.
#[derive(Debug, PartialEq)]
pub struct Registry {
  decls: &'static [Decl],
  index: HashMap<&'static str, usize>,
  nested: HashMap<&'static str, Vec<(usize, &'static str)>>,
  model: Vec<cl::Decl>,
}

impl Registry {
  /// # Errors
  pub fn new(decls: &'static [Decl]) -> Result<Self, RegistryError> {
    let mut index: HashMap<&'static str, usize> = HashMap::with_capacity(decls.len());
    let mut nested = HashMap::<_, Vec<_>>::new();
    let mut model = Vec::with_capacity(decls.len());
    for (at, decl) in decls.iter().enumerate() {
      let number = *index.entry(decl.id).or_insert(at);
      if let Some((root, path)) = decl.id.split_once('.') {
        nested.entry(root).or_default().push((at, path));
      }
      model.push(decl.model(number as u64, at as u64));
    }
    let refused_id = |n| decls[place(n, decls.len())].id;
    match cl::refusal(&model) {
      None => Ok(Self {
        decls,
        index,
        nested,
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

static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
  Registry::new(table::DECLS).unwrap_or_else(|error| panic!("the cvar table is broken: {error}"))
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
    if self == LayerKind::Config {
      cl::Layer::Config
    } else {
      cl::Layer::Agent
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
        if let Some(given) = at.checked_sub(decls.len()) {
          self.values[given].clone()
        } else {
          decls[at].init.value()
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

/// Why a command did not apply.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CvarError {
  /// A line of a cfg that does not parse.
  #[error("{0}")]
  Parse(ParseError),
  /// An alias that runs itself, or a run of an alias that does not exist.
  #[error("{0}")]
  Expand(ExpandError),
  /// No cvar `id` is declared.
  #[error("no cvar `{id}`")]
  Undeclared { id: String },
  /// `value` does not have the type of cvar `id`.
  #[error("`{value}` is not a value of `{id}` ({expected})")]
  BadValue {
    id: String,
    value: String,
    expected: String,
  },
  /// Cvar `id` is Global: an agent cannot set it; only the global config
  /// can (`/set --global`).
  #[error("`{id}` is a Global cvar: a session cannot set it (use `/set --global`)")]
  Global { id: String },
  /// `toggle` of cvar `id`, which is not a Bool.
  #[error("`{id}` is not a bool: it cannot toggle")]
  NotBool { id: String },
  /// `action <id>` outside a key bind: only a client runs actions.
  #[error("`action {id}` runs only from a key bind")]
  Action { id: String },
  /// Cvar `id` is kept as a document: only `settings.json` holds it.
  #[error("`{id}` is kept in settings.json only: a cfg file or `/set` cannot set it")]
  Document { id: String },
}

/// Why a write of a cfg file did not happen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CvarWriteError {
  /// The set is not valid (an undeclared cvar, a bad value, a Global
  /// cvar in an agent's cfg).
  #[error("{0}")]
  Cvar(CvarError),
  /// The cfg file could not be read or written, or its name is not a
  /// plain file name.
  #[error("{0}")]
  Io(String),
}

/// The values of one agent: the config layer and its family, root first
/// (the agent itself last).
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
      static PLANS: Plans<Vec<cl::Bind>, cl::Resolved> = Mutex::new([None, None]);
      let model = Model::of(self);
      let resolve = |values: &[cl::Resolved]| {
        assert_eq!(
          values.len(),
          self.registry.decls.len(),
          "the cvar core answered a value per cvar"
        );
        values
          .iter()
          .map(|resolved| (model.refs.value(resolved.value), resolved.layered))
          .collect()
      };
      match model.family.as_slice() {
        [(profile, sets)]
          if profile.is_empty()
            && sets.is_empty()
            && model.config.len() <= self.registry.decls.len() =>
        {
          let values = self.registry.select(&PLANS, model.config, |config| {
            cl::values(&self.registry.model, config, &[cl::Agent { profile, sets }])
          });
          resolve(&values)
        }
        _ => resolve(&cl::values(
          &self.registry.model,
          &model.config,
          &model.chain(),
        )),
      }
    })
  }

  /// # Panics
  fn resolved_of(&self, decl: &Decl) -> &(Value, bool) {
    if let Some(&at) = self.registry.index.get(decl.id) {
      &self.resolved()[at]
    } else {
      panic!("cvar `{}` is not in this registry", decl.id)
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
    let resolved = self.resolved_of(decl);
    let Value::Bool(value) = &resolved.0 else {
      panic!("cvar `{}` is not a bool: {}", decl.id, resolved.0);
    };
    *value
  }

  /// # Panics
  #[must_use]
  pub fn nat(&self, decl: &Decl) -> u64 {
    if let Some(value) = self.as_u64(decl) {
      value
    } else {
      panic!("cvar `{}` is not a whole number", decl.id)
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
    let resolved = self.resolved_of(decl);
    let Value::String(value) = &resolved.0 else {
      panic!("cvar `{}` is not a text: {}", decl.id, resolved.0);
    };
    value
  }

  #[must_use]
  pub fn optional_text(&self, decl: &Decl) -> Option<String> {
    let trimmed = self.text_ref(decl).trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
  }

  /// # Panics
  #[must_use]
  pub fn list(&self, decl: &Decl) -> Vec<String> {
    let resolved = self.resolved_of(decl);
    let Value::Array(items) = &resolved.0 else {
      panic!("cvar `{}` is not a list: {}", decl.id, resolved.0);
    };
    items
      .iter()
      .filter_map(Value::as_str)
      .map(str::to_string)
      .collect()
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
    let kind = if target == Target::Config {
      LayerKind::Config
    } else {
      LayerKind::Agent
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
      let layer = self.layer_mut(target);
      outcome.map_or_else(|error| errors.push(error), |sets| layer.0.extend(sets));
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

type Plans<K, T> = Mutex<[Option<Plan<K, T>>; 2]>;

struct Plan<K, T> {
  decls: &'static [Decl],
  input: K,
  selected: Arc<[T]>,
}

impl Registry {
  fn select<K: Eq, T>(
    &self,
    cache: &Plans<K, T>,
    input: K,
    compute: impl FnOnce(&K) -> Vec<T>,
  ) -> Arc<[T]> {
    let plans = cache.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(plan) = plans
      .iter()
      .flatten()
      .find(|plan| std::ptr::eq(plan.decls, self.decls) && plan.input == input)
    {
      return Arc::clone(&plan.selected);
    }
    drop(plans);
    let selected: Arc<[T]> = compute(&input).into();
    let mut plans = cache.lock().unwrap_or_else(PoisonError::into_inner);
    plans[1] = plans[0].take();
    plans[0] = Some(Plan {
      decls: self.decls,
      input,
      selected: Arc::clone(&selected),
    });
    selected
  }

  fn document_values<'a>(&self, document: &'a Value, values: &mut Vec<(usize, &'a Value)>) {
    let Value::Object(fields) = document else {
      return;
    };
    for (key, value) in fields {
      if value.is_null() || key.contains('.') {
        continue;
      }
      if let Some(&at) = self.index.get(key.as_str()) {
        values.push((at, value));
      }
      if !value.is_object() {
        continue;
      }
      if let Some(paths) = self.nested.get(key.as_str()) {
        for &(at, path) in paths {
          if let Some(child) = document_path(value, path) {
            values.push((at, child));
          }
        }
      }
    }
    values.sort_unstable_by_key(|&(at, _)| at);
  }

  fn select_document(&self, merged: Vec<cl::Bind>, global: Vec<cl::Bind>) -> Arc<[cl::Bind]> {
    static PLANS: Plans<(Vec<cl::Bind>, Vec<cl::Bind>), cl::Bind> = Mutex::new([None, None]);
    self.select(&PLANS, (merged, global), |(merged, global)| {
      cl::document(&self.model, merged, global)
    })
  }
}

#[must_use]
pub fn document_sets(registry: &Registry, merged: &Value, global_only: &Value) -> Sets {
  let mut refs = Refs::new(registry);
  let mut values = Vec::new();
  let mut sets_of = |document| -> Vec<cl::Bind> {
    registry.document_values(document, &mut values);
    values
      .drain(..)
      .map(|(at, value)| cl::Bind {
        id: at as u64,
        val: refs.value_of(at, value),
      })
      .collect()
  };
  let merged = sets_of(merged);
  let global = sets_of(global_only);
  Sets(
    registry
      .select_document(merged, global)
      .iter()
      .map(|&bind| refs.set(bind))
      .collect(),
  )
}
