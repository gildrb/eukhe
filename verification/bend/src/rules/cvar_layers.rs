use crate::wire::{Reader, WireError, Writer};
use crate::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Val {
  Nat(u64),
  Bool(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ty {
  Nat,
  Bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decl {
  pub id: u64,
  pub ty: Ty,
  pub local: bool,
  pub persist: bool,
  pub replicate: bool,
  pub init: Val,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bind {
  pub id: u64,
  pub val: Val,
}

#[derive(Clone, Copy, Debug)]
pub struct Agent<'a> {
  pub profile: &'a [Bind],
  pub sets: &'a [Bind],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
  Config,
  Agent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
  Persist,
  Replicate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
  Twice(u64),
  BadInit(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolved {
  pub value: Val,
  pub layered: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
  Undeclared,
  Global,
  NotBool,
  Flip(Bind),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Check {
  Undeclared,
  Global,
  BadType,
  Valid,
}

fn val(w: &mut Writer, v: Val) {
  match v {
    Val::Nat(n) => w.tag(0).nat(n),
    Val::Bool(b) => w.tag(1).bool(b),
  };
}

fn decls(w: &mut Writer, decls: &[Decl]) {
  w.list(decls, |w, d| {
    w.nat(d.id)
      .tag(d.ty as u32)
      .tag(u32::from(d.local))
      .bool(d.persist)
      .bool(d.replicate);
    val(w, d.init);
  });
}

fn binds(w: &mut Writer, binds: &[Bind]) {
  w.list(binds, |w, b| {
    w.nat(b.id);
    val(w, b.val);
  });
}

fn family(w: &mut Writer, family: &[Agent<'_>]) {
  w.list(family, |w, a| {
    binds(w, a.profile);
    binds(w, a.sets);
  });
}

fn layer(w: &mut Writer, layer: Layer) {
  w.tag(layer as u32);
}

fn read_val(r: &mut Reader<'_>) -> Result<Val, WireError> {
  Ok(if let 0 = r.tag_of(2, "a value")? {
    Val::Nat(r.nat()?)
  } else {
    Val::Bool(r.bool()?)
  })
}

fn read_bind(r: &mut Reader<'_>) -> Result<Bind, WireError> {
  let id = r.nat()?;
  Ok(Bind {
    id,
    val: read_val(r)?,
  })
}

fn read_binds(r: &mut Reader<'_>) -> Result<Vec<Bind>, WireError> {
  r.list(read_bind)
}

#[must_use]
pub fn refusal(table: &[Decl]) -> Option<Refusal> {
  let mut w = Writer::new();
  w.tag(0);
  decls(&mut w, table);
  Entry::CvarLayers.evaluate(&mut w, |r| {
    Ok(match r.tag_of(3, "a refusal")? {
      0 => None,
      1 => Some(Refusal::Twice(r.nat()?)),
      _ => Some(Refusal::BadInit(r.nat()?)),
    })
  })
}

#[must_use]
pub fn values(table: &[Decl], cfg: &[Bind], chain: &[Agent<'_>]) -> Vec<Resolved> {
  let mut w = Writer::new();
  w.tag(1);
  decls(&mut w, table);
  binds(&mut w, cfg);
  family(&mut w, chain);
  Entry::CvarLayers.evaluate(&mut w, |r| {
    r.list(|r| {
      let Some(value) = r.optional(read_val)? else {
        return Err(::core::convert::Into::into(WireError::malformed(
          "the value of a declared cvar",
        )));
      };
      let layered = r.optional(read_val)?.is_some();
      Ok(Resolved { value, layered })
    })
  })
}

#[must_use]
pub fn toggle(table: &[Decl], cfg: &[Bind], chain: &[Agent<'_>], into: Layer, id: u64) -> Toggle {
  let mut w = Writer::new();
  w.tag(2);
  decls(&mut w, table);
  binds(&mut w, cfg);
  family(&mut w, chain);
  layer(&mut w, into);
  w.nat(id);
  Entry::CvarLayers.evaluate(&mut w, |r| {
    Ok(match r.tag_of(4, "a toggle verdict")? {
      0 => Toggle::Undeclared,
      1 => Toggle::Global,
      2 => Toggle::NotBool,
      _ => Toggle::Flip(read_bind(r)?),
    })
  })
}

#[must_use]
pub fn check(table: &[Decl], into: Layer, set: Bind) -> Check {
  let mut w = Writer::new();
  w.tag(3);
  decls(&mut w, table);
  layer(&mut w, into);
  w.nat(set.id);
  val(&mut w, set.val);
  Entry::CvarLayers.evaluate(&mut w, |r| {
    r.choice(
      "a set verdict",
      &[
        Check::Undeclared,
        Check::Global,
        Check::BadType,
        Check::Valid,
      ],
    )
  })
}

#[must_use]
pub fn written(table: &[Decl], sets: &[Bind], flag: Flag) -> Vec<Bind> {
  let mut w = Writer::new();
  w.tag(4);
  decls(&mut w, table);
  binds(&mut w, sets);
  w.tag(flag as u32);
  Entry::CvarLayers.evaluate(&mut w, read_binds)
}

#[must_use]
pub fn document(table: &[Decl], merged: &[Bind], global: &[Bind]) -> Vec<Bind> {
  let mut w = Writer::new();
  w.tag(5);
  decls(&mut w, table);
  binds(&mut w, merged);
  binds(&mut w, global);
  Entry::CvarLayers.evaluate(&mut w, read_binds)
}
