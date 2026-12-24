import Base
import ../bend/infer.bend as If
import ../bend/infer_threshold.bend as M
import ../bend/ffi_infer_threshold.bend as FT
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def above(t: Nat, r: M.Z, w: Nat) -> Bool:
  match r:
    case M.Up{a}:
      Nat.is_lt(w, Nat.add(a, t))
    case M.Down{a}:
      Nat.is_lt(Nat.add(1n+a, w), t)

def above_by(t: Nat, r: M.Z, c: Nat, w: Nat) -> Bool:
  match r:
    case M.Up{a}:
      Nat.is_lt(w, Nat.add(a, Nat.add(c, t)))
    case M.Down{a}:
      Nat.is_lt(Nat.add(1n+a, w), Nat.add(c, t))

def over_spec.early(b: Bool) -> M.Over:
  match b:
    case True{}:
      M.Early{}
    case False{}:
      M.Under{}

def over_spec.margin(+t: Nat, +r: M.Z, m: M.Z, +w: Nat) -> M.Over:
  match m:
    case M.Up{c}:
      match c:
        case 0n:
          M.Under{}
        case 1n+b:
          over_spec.early(above_by(t, r, 1n+b, w))
    case M.Down{c}:
      M.Under{}

def over_spec.on(blocks: Bool, +t: Nat, +r: M.Z, m: M.Z, +w: Nat) -> M.Over:
  match blocks:
    case True{}:
      M.Blocks{}
    case False{}:
      over_spec.margin(t, r, m, w)

def over_spec(on: Bool, +t: Nat, w: Nat, +r: M.Z, m: M.Z) -> M.Over:
  match on:
    case False{}:
      M.Under{}
    case True{}:
      match w:
        case 0n:
          M.Under{}
        case 1n++v:
          over_spec.on(above(t, r, 1n+v), t, r, m, 1n+v)

law infer_threshold_over_exact:
  for on: Bool
  for +t: Nat
  for w: Nat
  for +r: M.Z
  for m: M.Z
  {M.over(on, t, w, r, m) == over_spec(on, t, w, r, m) : M.Over}

def lim_spec(w: Nat, r: M.Z) -> Nat:
  match r:
    case M.Up{a}:
      Nat.sub(1n+w, a)
    case M.Down{a}:
      Nat.add(2n+a, w)

law infer_threshold_limit_at:
  for +w: Nat
  for r: M.Z
  for +t: Nat
  {Nat.is_le(M.limit_at(w, r), t) == above(t, r, w) : Bool}

law infer_threshold_start_at:
  for +w: Nat
  for +r: M.Z
  for +c: Nat
  for +t: Nat
  {Nat.is_le(Nat.sub(M.limit_at(w, r), c), t) == above_by(t, r, c, w) : Bool}

def past_spec(t: Nat, r: M.Z, w: Nat) -> Bool:
  match r:
    case M.Up{a}:
      Nat.is_lt(w, t)
    case M.Down{a}:
      Nat.is_lt(Nat.add(1n+a, w), t)

def due_spec.at(past: Bool, +last: Nat, +r: M.Z, m: M.Z, +w: Nat) -> M.Over:
  match past:
    case True{}:
      M.Blocks{}
    case False{}:
      over_spec(True{}, last, w, r, m)

def due_spec(on: Bool, +t: Nat, +last: Nat, w: Nat, +r: M.Z, m: M.Z) -> M.Over:
  match on:
    case False{}:
      M.Under{}
    case True{}:
      match w:
        case 0n:
          M.Under{}
        case 1n++v:
          due_spec.at(past_spec(t, r, 1n+v), last, r, m, 1n+v)

def held(k: Nat, xs: List<&2, Nat>) -> Nat:
  match k:
    case 0n:
      0n
    case 1n+j:
      match xs:
        case Nil{}:
          0n
        case x <> rest:
          Nat.add(held(j, rest), x)

def sum(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      Nat.add(sum(rest), x)

def mem.at(eq: Bool, rest: Bool) -> Bool:
  match eq:
    case True{}:
      True{}
    case False{}:
      rest

def mem(cuts: List<&2, Nat>, +k: Nat) -> Bool:
  match cuts:
    case Nil{}:
      False{}
    case c <> rest:
      mem.at(Nat.is_eq(c, k), mem(rest, k))

def is_cut(cuts: List<&2, Nat>, +n: Nat, +k: Nat) -> Bool:
  Bool.and(Nat.is_lt(0n, k), Bool.and(Nat.is_le(k, n), mem(cuts, k)))

def fit_spec.at(ok: Bool, +k: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{k}
    case False{}:
      rest

def fit_spec(+xs: List<&2, Nat>, +cuts: List<&2, Nat>, +n: Nat, +b: Nat, j: Nat) -> Maybe<&2, Nat>:
  match j:
    case 0n:
      None{}
    case 1n++i:
      fit_spec.at(Bool.and(is_cut(cuts, n, 1n+i), Nat.is_le(held(1n+i, xs), b)), 1n+i, fit_spec(xs, cuts, n, b, i))

def least_cut(d: Nat, +cuts: List<&2, Nat>, +n: Nat, +k: Nat) -> Maybe<&2, Nat>:
  match d:
    case 0n:
      None{}
    case 1n+e:
      fit_spec.at(is_cut(cuts, n, k), k, least_cut(e, cuts, n, 1n+k))

def or_else(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match a:
    case None{}:
      b
    case Some{k}:
      Some{k}

def left_spec(c: Maybe<&2, Nat>, +full: Nat) -> Maybe<&2, Nat>:
  match c:
    case None{}:
      None{}
    case Some{+k}:
      fit_spec.at(Nat.is_lt(k, full), k, None{})

def newest_spec(+xs: List<&2, Nat>, +cuts: List<&2, Nat>) -> Maybe<&2, Nat>:
  +n = List.length(&2, Nat, xs)
  least_cut(n, cuts, n, 1n)

def cut_spec(+xs: List<&2, Nat>, +cuts: List<&2, Nat>, +b: Nat, +full: Nat) -> Maybe<&2, Nat>:
  +n = List.length(&2, Nat, xs)
  left_spec(or_else(fit_spec(xs, cuts, n, b, n), newest_spec(xs, cuts)), full)

def start_spec(+w: Nat, +r: M.Z, m: M.Z) -> Nat:
  match m:
    case M.Up{c}:
      Nat.sub(lim_spec(w, r), c)
    case M.Down{c}:
      lim_spec(w, r)

def target_spec(+w: Nat, +r: M.Z, m: M.Z) -> Nat:
  Nat.div(start_spec(w, r, m), 2n)

def budget_spec.min(le: Bool, a: Nat, b: Nat) -> Nat:
  match le:
    case True{}:
      a
    case False{}:
      b

def budget_spec(w: Nat, +r: M.Z, m: M.Z, +keep: Nat, +base: Nat) -> Nat:
  match w:
    case 0n:
      keep
    case 1n+v:
      +room = Nat.sub(target_spec(1n+v, r, m), base)
      budget_spec.min(Nat.is_le(keep, room), keep, room)

def reach_spec.at(le: Bool) -> M.Over:
  match le:
    case True{}:
      M.Early{}
    case False{}:
      M.Under{}

def reach_spec(c: Maybe<&2, Nat>, +xs: List<&2, Nat>, +base: Nat, +tgt: Nat) -> M.Over:
  match c:
    case None{}:
      M.Under{}
    case Some{k}:
      reach_spec.at(Nat.is_le(Nat.add(base, held(k, xs)), tgt))

def gate_spec(o: M.Over, c: Maybe<&2, Nat>, +xs: List<&2, Nat>, +base: Nat, +tgt: Nat) -> M.Over:
  match o:
    case M.Under{}:
      M.Under{}
    case M.Early{}:
      reach_spec(c, xs, base, tgt)
    case M.Blocks{}:
      match c:
        case None{}:
          M.Under{}
        case Some{k}:
          M.Blocks{}

def plan_spec(on: Bool, +t: Nat, +last: Nat, +w: Nat, +r: M.Z, +m: M.Z, +keep: Nat, +full: Nat, +xs: List<&2, Nat>, +cuts: List<&2, Nat>) -> M.Plan:
  +base = Nat.sub(t, sum(xs))
  +c = cut_spec(xs, cuts, budget_spec(w, r, m, keep, base), full)
  M.Plan{gate_spec(due_spec(on, t, last, w, r, m), c, xs, base, target_spec(w, r, m)), c}

law infer_threshold_plan_exact:
  for on: Bool
  for +t: Nat
  for +last: Nat
  for +w: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  {M.plan(on, t, last, w, r, m, keep, full, xs, cuts) == plan_spec(on, t, last, w, r, m, keep, full, xs, cuts) : M.Plan}

def fits_spec(+k: Nat, +xs: List<&2, Nat>, +base: Nat, +tgt: Nat, +keep: Nat) -> Bool:
  Bool.and(Nat.is_le(Nat.add(base, held(k, xs)), tgt), Nat.is_le(held(k, xs), keep))

def is_newest(n: Maybe<&2, Nat>, +k: Nat) -> Bool:
  match n:
    case None{}:
      False{}
    case Some{j}:
      Nat.is_eq(j, k)

def within(+k: Nat, +xs: List<&2, Nat>, +cuts: List<&2, Nat>, +base: Nat, +tgt: Nat, +keep: Nat) -> Bool:
  Bool.or(fits_spec(k, xs, base, tgt, keep), is_newest(newest_spec(xs, cuts), k))

law infer_threshold_cut_within_target:
  for on: Bool
  for +t: Nat
  for +last: Nat
  for +v: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  for +k: Nat
  for room: {Nat.is_le(Nat.sub(t, sum(xs)), target_spec(1n+v, r, m)) == True{} : Bool}
  for cut: {M.Plan.cut(M.plan(on, t, last, 1n+v, r, m, keep, full, xs, cuts)) == Some{k} : Maybe<&2, Nat>}
  {within(k, xs, cuts, Nat.sub(t, sum(xs)), target_spec(1n+v, r, m), keep) == True{} : Bool}

law infer_threshold_target_under:
  for +t: Nat
  for +last: Nat
  for +v: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  for live: {over_spec(True{}, 0n, 1n+v, r, m) == M.Under{} : M.Over}
  for small: {Nat.is_le(t, target_spec(1n+v, r, m)) == True{} : Bool}
  for settled: {Nat.is_le(last, target_spec(1n+v, r, m)) == True{} : Bool}
  {M.Plan.over(M.plan(True{}, t, last, 1n+v, r, m, keep, full, xs, cuts)) == M.Under{} : M.Over}

law infer_threshold_turn_under:
  for +t: Nat
  for +last: Nat
  for +v: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  for within: {past_spec(t, r, 1n+v) == False{} : Bool}
  for under: {over_spec(True{}, last, 1n+v, r, m) == M.Under{} : M.Over}
  {M.Plan.over(M.plan(True{}, t, last, 1n+v, r, m, keep, full, xs, cuts)) == M.Under{} : M.Over}

law infer_threshold_past_window_blocks:
  for +t: Nat
  for +last: Nat
  for +v: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  for +k: Nat
  for past: {past_spec(t, r, 1n+v) == True{} : Bool}
  for cut: {M.Plan.cut(M.plan(True{}, t, last, 1n+v, r, m, keep, full, xs, cuts)) == Some{k} : Maybe<&2, Nat>}
  {M.Plan.over(M.plan(True{}, t, last, 1n+v, r, m, keep, full, xs, cuts)) == M.Blocks{} : M.Over}

def spell_z(z: M.Z, rest: String) -> String:
  match z:
    case M.Up{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case M.Down{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def spell_nats(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def spell_req(on: Bool, t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, full: Nat, xs: List<&2, Nat>, cuts: List<&2, Nat>) -> String:
  Wr.put_bool(on, Wr.put_nat(t, Wr.put_nat(last, Wr.put_nat(w, spell_z(r, spell_z(m, Wr.put_nat(keep, Wr.put_nat(full, spell_nats(xs, spell_nats(cuts, ""))))))))))

def spell_over(o: M.Over, rest: String) -> String:
  match o:
    case M.Under{}:
      Wr.put_nat(0n, rest)
    case M.Early{}:
      Wr.put_nat(1n, rest)
    case M.Blocks{}:
      Wr.put_nat(2n, rest)

def spell_cut(c: Maybe<&2, Nat>) -> String:
  match c:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{k}:
      Wr.put_nat(1n, Wr.put_nat(k, ""))

def spell_plan(p: M.Plan) -> String:
  match p:
    case M.Plan{o, c}:
      spell_over(o, spell_cut(c))

def z_fits(z: M.Z) -> Bool:
  match z:
    case M.Up{n}:
      LawsBase.wire_fits(n)
    case M.Down{n}:
      LawsBase.wire_fits(n)

def nats_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def req_fits(t: Nat, last: Nat, w: Nat, r: M.Z, m: M.Z, keep: Nat, full: Nat, xs: List<&2, Nat>, cuts: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(t), Bool.and(LawsBase.wire_fits(last), Bool.and(LawsBase.wire_fits(w), Bool.and(z_fits(r), Bool.and(z_fits(m), Bool.and(LawsBase.wire_fits(keep), Bool.and(LawsBase.wire_fits(full), Bool.and(nats_fit(xs), nats_fit(cuts)))))))))

def spell_ask(q: FT.Req) -> String:
  match q:
    case FT.Req{on, t, last, w, r, m, keep, full, xs, cuts}:
      spell_req(on, t, last, w, r, m, keep, full, xs, cuts)

def ask_fits(q: FT.Req) -> Bool:
  match q:
    case FT.Req{on, t, last, w, r, m, keep, full, xs, cuts}:
      req_fits(t, last, w, r, m, keep, full, xs, cuts)

law infer_threshold_ffi_answers:
  for +on: Bool
  for +t: Nat
  for +last: Nat
  for +w: Nat
  for +r: M.Z
  for +m: M.Z
  for +keep: Nat
  for +full: Nat
  for +xs: List<&2, Nat>
  for +cuts: List<&2, Nat>
  for fits: {req_fits(t, last, w, r, m, keep, full, xs, cuts) == True{} : Bool}
  {FT.ffi(spell_req(on, t, last, w, r, m, keep, full, xs, cuts)) == spell_plan(M.plan(on, t, last, w, r, m, keep, full, xs, cuts)) : String}

law infer_threshold_ffi_reads:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FT.ffi(s)) == False{} : Bool}
  exs q: FT.Req
  {s == spell_ask(q) : String} & {ask_fits(q) == True{} : Bool}

law infer_threshold_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FT.ffi(s)) == True{} : Bool}
  {FT.ffi(s) == SCon{'E', SCon{' ', "infer_threshold: malformed request"}} : String}

law infer_threshold_ffi_example:
  {FT.ffi("T5,5,10,0,2,0,3,9,2,2,1,3,1,1,") == "0,1,1," : String} &
  {FT.ffi("T9,5,10,0,2,0,3,9,2,2,1,3,1,1,") == "0,1,1," : String} &
  {FT.ffi("T6,6,10,0,2,0,3,9,2,2,1,3,1,1,") == "1,1,1," : String} &
  {FT.ffi("T6,6,10,0,2,0,3,9,2,2,2,2,1,1,") == "0,1,1," : String} &
  {FT.ffi("T9,9,10,0,2,0,3,9,2,2,1,3,1,1,") == "2,1,1," : String} &
  {FT.ffi("T11,0,10,0,2,0,3,9,2,2,1,3,1,1,") == "2,1,1," : String} &
  {FT.ffi("T9,9,10,0,2,0,3,9,2,2,1,3,0,") == "0,0," : String} &
  {FT.ffi("F9,9,10,0,2,0,3,9,2,2,1,3,1,1,") == "0,1,1," : String} &
  {FT.ffi("T5,5,0,0,2,0,3,2,3,3,1,1,1,3,1,2,3,") == "0,1,2," : String} &
  {FT.ffi("T5,5,0,0,2,0,3,9,1,2,1,1,1,1,") == "0,0," : String} &
  {FT.ffi("T5,5,10,0,2,2,3,9,2,2,1,3,1,1,") == SCon{'E', SCon{' ', "infer_threshold: malformed request"}} : String} &
  {FT.ffi("T5,5,10,0,2,0,3,9,2,2,1,3,1,1,x") == SCon{'E', SCon{' ', "infer_threshold: malformed request"}} : String}

def is_blocks(o: M.Over) -> Bool:
  match o:
    case M.Blocks{}:
      True{}
    case M.Early{}:
      False{}
    case M.Under{}:
      False{}

def head.blocks(xs: List<&2, Nat>, +w: Nat, +r: M.Z, +m: M.Z) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      is_blocks(M.over(True{}, x, w, r, m))

def first_blocks(xs: List<&2, Nat>, +i: Nat, +w: Nat, +r: M.Z, +m: M.Z, hit: Bool) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case x <> +rest:
      match hit:
        case True{}:
          Some{i}
        case False{}:
          first_blocks(rest, 1n+i, w, r, m, head.blocks(rest, w, r, m))

law infer_threshold_blocks_steps:
  for +xs: List<&2, Nat>
  for +v: Nat
  for +r: M.Z
  for +m: M.Z
  {first_blocks(xs, 0n, 1n+v, r, m, head.blocks(xs, 1n+v, r, m)) == If.first_at(xs, lim_spec(1n+v, r), 0n) : Maybe<&2, Nat>}

def is_over(o: M.Over) -> Bool:
  match o:
    case M.Blocks{}:
      True{}
    case M.Early{}:
      True{}
    case M.Under{}:
      False{}

def head.over(xs: List<&2, Nat>, +w: Nat, +r: M.Z, +m: M.Z) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      is_over(M.over(True{}, x, w, r, m))

def first_over(xs: List<&2, Nat>, +i: Nat, +w: Nat, +r: M.Z, +m: M.Z, hit: Bool) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case x <> +rest:
      match hit:
        case True{}:
          Some{i}
        case False{}:
          first_over(rest, 1n+i, w, r, m, head.over(rest, w, r, m))

law infer_threshold_early_steps:
  for +xs: List<&2, Nat>
  for +v: Nat
  for +r: M.Z
  for +b: Nat
  {first_over(xs, 0n, 1n+v, r, M.Up{1n+b}, head.over(xs, 1n+v, r, M.Up{1n+b})) == If.first_at(xs, Nat.sub(lim_spec(1n+v, r), 1n+b), 0n) : Maybe<&2, Nat>}
