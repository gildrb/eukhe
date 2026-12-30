import Base
import ../bend/ffi_tool_surface.bend as FTs
import ../bend/tools.bend as Tl
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def spell_ns(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def spell_req(q: FTs.Req, rest: String) -> String:
  match q:
    case FTs.QBuild{ps, v}:
      Wr.put_nat(0n, spell_ns(ps, Wr.put_nat(v, rest)))
    case FTs.QJoin{d, t}:
      Wr.put_nat(1n, spell_ns(d, Wr.put_nat(t, rest)))
    case FTs.QQuit{d, t}:
      Wr.put_nat(2n, spell_ns(d, Wr.put_nat(t, rest)))
    case FTs.QReach{d, t}:
      Wr.put_nat(3n, spell_ns(d, Wr.put_nat(t, rest)))

def ns_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def req_fits(q: FTs.Req) -> Bool:
  match q:
    case FTs.QBuild{ps, v}:
      Bool.and(ns_fit(ps), LawsBase.wire_fits(v))
    case FTs.QJoin{d, t}:
      Bool.and(ns_fit(d), LawsBase.wire_fits(t))
    case FTs.QQuit{d, t}:
      Bool.and(ns_fit(d), LawsBase.wire_fits(t))
    case FTs.QReach{d, t}:
      Bool.and(ns_fit(d), LawsBase.wire_fits(t))

def spell_schema(x: Tl.Schema) -> String:
  match x:
    case Tl.Schema{ps, v}:
      spell_ns(ps, Wr.put_nat(v, ""))

def sess(d: List<&2, Nat>) -> Tl.Sess:
  Tl.Sess{Nil{}, d, Nil{}}

def spell_answer(q: FTs.Req) -> String:
  match q:
    case FTs.QBuild{ps, v}:
      spell_schema(Tl.build(Tl.Schema{ps, v}))
    case FTs.QJoin{d, t}:
      spell_ns(Tl.Sess.dyn(Tl.step(sess(d), Tl.Join{t})), "")
    case FTs.QQuit{d, t}:
      spell_ns(Tl.Sess.dyn(Tl.step(sess(d), Tl.Quit{t})), "")
    case FTs.QReach{d, t}:
      Wr.put_bool(Tl.dyn_call(sess(d), t), "")

def malformed() -> String:
  SCon{'E', SCon{' ', "tool_surface: malformed request"}}

law tool_surface_ffi_answers:
  for +q: FTs.Req
  for fits: {req_fits(q) == True{} : Bool}
  {FTs.ffi(spell_req(q, "")) == spell_answer(q) : String}

law tool_surface_ffi_left_over:
  for +q: FTs.Req
  for +more: String
  for fits: {req_fits(q) == True{} : Bool}
  for some: {String.is_empty(more) == False{} : Bool}
  {FTs.ffi(spell_req(q, more)) == malformed() : String}

law tool_surface_ffi_example:
  {FTs.ffi("0,2,2,3,0,") == "3,0,2,3,1," : String} &
  {FTs.ffi("0,2,0,2,5,") == "2,0,2,5," : String} &
  {FTs.ffi("1,1,4,4,") == "2,4,4," : String} &
  {FTs.ffi("2,3,4,2,4,4,") == "1,2," : String} &
  {FTs.ffi("3,1,4,4,") == "T" : String} &
  {FTs.ffi("3,0,4,") == "F" : String} &
  {FTs.ffi("4,") == malformed() : String}

law tool_surface_ffi_reads_only_requests:
  for +s: String
  for other: {String.eq(FTs.ffi(s), malformed()) == False{} : Bool}
  exs q: FTs.Req
  {(s, (req_fits(q), FTs.ffi(s))) == (spell_req(q, ""), (True{}, spell_answer(q))) : String & (Bool & String)}

def ts_one(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def ts_count(xs: List<&2, Nat>, +t: Nat) -> Nat:
  match xs:
    case Nil{}:
      0n
    case y <> rest:
      Nat.add(ts_one(Nat.is_eq(y, t)), ts_count(rest, t))

def ts_join_all(ts: List<&2, Nat>, s: Tl.Sess) -> Tl.Sess:
  match ts:
    case Nil{}:
      s
    case t <> rest:
      ts_join_all(rest, Tl.step(s, Tl.Join{t}))

law tool_surface_build_adds_at_most_one:
  for +ps: List<&2, Nat>
  for v: Nat
  exs pre: List<&2, Nat>
  {(Tl.Schema.params(Tl.build(Tl.Schema{ps, v})), Nat.is_le(List.length(&2, Nat, pre), 1n)) == (List.append(&2, Nat, pre, ps), True{}) : List<&2, Nat> & Bool}

law tool_surface_build_keeps_declared_intent:
  for +pre: List<&2, Nat>
  for +post: List<&2, Nat>
  for v: Nat
  {Tl.Schema.params(Tl.build(Tl.Schema{List.append(&2, Nat, pre, 0n <> post), v})) == List.append(&2, Nat, pre, 0n <> post) : List<&2, Nat>}

law tool_surface_build_version:
  for +ps: List<&2, Nat>
  for +w: Nat
  {(Tl.Schema.version(Tl.build(Tl.Schema{ps, 0n})), Tl.Schema.version(Tl.build(Tl.Schema{ps, 1n+w}))) == (1n, 1n+w) : Nat & Nat}

law tool_surface_joins_newest_first:
  for +ts: List<&2, Nat>
  for r: List<&2, Nat>
  for +d: List<&2, Nat>
  for x: List<&2, List<&2, Nat>>
  {Tl.Sess.dyn(ts_join_all(ts, Tl.Sess{r, d, x})) == List.append(&2, Nat, List.reverse(&2, Nat, ts), d) : List<&2, Nat>}

law tool_surface_quit_keeps_absent:
  for r: List<&2, Nat>
  for +d: List<&2, Nat>
  for x: List<&2, List<&2, Nat>>
  for +t: Nat
  for none: {ts_count(d, t) == 0n : Nat}
  {Tl.Sess.dyn(Tl.step(Tl.Sess{r, d, x}, Tl.Quit{t})) == d : List<&2, Nat>}

law tool_surface_quit_drops_every_copy:
  for r: List<&2, Nat>
  for +pre: List<&2, Nat>
  for +post: List<&2, Nat>
  for x: List<&2, List<&2, Nat>>
  for +t: Nat
  {Tl.Sess.dyn(Tl.step(Tl.Sess{r, List.append(&2, Nat, pre, t <> post), x}, Tl.Quit{t})) == Tl.Sess.dyn(Tl.step(Tl.Sess{r, List.append(&2, Nat, pre, post), x}, Tl.Quit{t})) : List<&2, Nat>}

law tool_surface_reaches_present:
  for r: List<&2, Nat>
  for +pre: List<&2, Nat>
  for +t: Nat
  for post: List<&2, Nat>
  for x: List<&2, List<&2, Nat>>
  {Tl.dyn_call(Tl.Sess{r, List.append(&2, Nat, pre, t <> post), x}, t) == True{} : Bool}

law tool_surface_misses_absent:
  for r: List<&2, Nat>
  for +d: List<&2, Nat>
  for x: List<&2, List<&2, Nat>>
  for +t: Nat
  for none: {ts_count(d, t) == 0n : Nat}
  {Tl.dyn_call(Tl.Sess{r, d, x}, t) == False{} : Bool}
