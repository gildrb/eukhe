import Base
import ../../bend/effort.bend as Ef

def effort_rank(l: Ef.Lv) -> Nat:
  match l:
    case Ef.Off{}:
      0n
    case Ef.Minimal{}:
      1n
    case Ef.Low{}:
      2n
    case Ef.Medium{}:
      3n
    case Ef.High{}:
      4n
    case Ef.Xhigh{}:
      5n
    case Ef.Max{}:
      6n

def effort_skipped.at(same: Bool, down: Bool, +a: Nat, +b: Nat, +c: Nat) -> Bool:
  match same:
    case True{}:
      False{}
    case False{}:
      match down:
        case True{}:
          Nat.is_lt(b, c)
        case False{}:
          Bool.and(Nat.is_le(a, c), Nat.is_lt(c, b))

def effort_skipped(+l: Ef.Lv, +k: Ef.Lv, x: Ef.Lv) -> Bool:
  effort_skipped.at(Nat.is_eq(effort_rank(l), effort_rank(k)), Nat.is_lt(effort_rank(k), effort_rank(l)), effort_rank(l), effort_rank(k), effort_rank(x))

def effort_clear(xs: List<&2, Ef.Lv>, +l: Ef.Lv, +k: Ef.Lv) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(Bool.not(effort_skipped(l, k, x)), effort_clear(rest, l, k))

def effort_lands(+xs: List<&2, Ef.Lv>, +l: Ef.Lv, +k: Ef.Lv) -> Bool:
  Bool.and(Ef.has(xs, k), effort_clear(xs, l, k))

def effort_fits.of(+xs: List<&2, Ef.Lv>, +l: Ef.Lv, +k: Ef.Lv) -> Bool:
  Bool.or(effort_lands(xs, l, k), Bool.and(Nat.is_eq(List.length(&2, Ef.Lv, xs), 0n), Nat.is_eq(effort_rank(k), 0n)))

def effort_fits(mo: Maybe<&2, Ef.Mdl>, +l: Ef.Lv, +k: Ef.Lv) -> Bool:
  match mo:
    case None{}:
      Nat.is_eq(effort_rank(l), effort_rank(k))
    case Some{m}:
      effort_fits.of(Ef.offered(m), l, k)

def effort_fits_m(mo: Maybe<&2, Ef.Mdl>, st: Maybe<&2, Ef.Lv>, r: Maybe<&2, Ef.Lv>) -> Bool:
  match st:
    case None{}:
      match r:
        case None{}:
          True{}
        case Some{k}:
          False{}
    case Some{l}:
      match r:
        case None{}:
          False{}
        case Some{k}:
          effort_fits(mo, l, k)

def effort_no_set(acts: List<&2, Ef.Act>) -> Bool:
  match acts:
    case Nil{}:
      True{}
    case a <> rest:
      match a:
        case Ef.Switch{m}:
          effort_no_set(rest)
        case Ef.SetLevel{l}:
          False{}
        case Ef.Step{d}:
          effort_no_set(rest)

law effort_offered_wired:
  for +map: Ef.LvMap
  for +l: Ef.Lv
  for wire: {Ef.entry(l, map) == Ef.Wire{} : Ef.Ent}
  {Ef.has(Ef.offered(Ef.Mdl{True{}, map}), l) == True{} : Bool}

law effort_offered_missing:
  for +map: Ef.LvMap
  for +l: Ef.Lv
  for below: {Nat.is_lt(effort_rank(l), 5n) == True{} : Bool}
  for none: {Ef.entry(l, map) == Ef.Missing{} : Ef.Ent}
  {Ef.has(Ef.offered(Ef.Mdl{True{}, map}), l) == True{} : Bool}

law effort_offered_null:
  for +map: Ef.LvMap
  for +l: Ef.Lv
  for null: {Ef.entry(l, map) == Ef.Null{} : Ef.Ent}
  {Ef.has(Ef.offered(Ef.Mdl{True{}, map}), l) == False{} : Bool}

law effort_offered_ext:
  for r: Bool
  for +map: Ef.LvMap
  for +l: Ef.Lv
  for top: {Nat.is_le(5n, effort_rank(l)) == True{} : Bool}
  for in: {Ef.has(Ef.offered(Ef.Mdl{r, map}), l) == True{} : Bool}
  {Ef.entry(l, map) == Ef.Wire{} : Ef.Ent}

law effort_offered_asc:
  for m: Ef.Mdl
  {Ef.asc(Ef.offered(m)) == True{} : Bool}

law effort_clamp_up_first:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for +k: Ef.Lv
  for lands: {effort_lands(Ef.offered(m), l, k) == True{} : Bool}
  {Ef.clamp(m, l) == k : Ef.Lv}

law effort_clamp_v0_10_67_example:
  {[effort_lands(Ef.offered(Ef.Mdl{True{}, Ef.LvMap{Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}}}), Ef.Xhigh{}, Ef.Max{}), effort_lands(Ef.offered(Ef.Mdl{True{}, Ef.LvMap{Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}}}), Ef.Medium{}, Ef.High{})] == [True{}, True{}] : List<&2, Bool>} & {[Ef.clamp(Ef.Mdl{True{}, Ef.LvMap{Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}}}, Ef.Xhigh{}), Ef.clamp(Ef.Mdl{True{}, Ef.LvMap{Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}}}, Ef.Medium{}), Ef.clamp(Ef.Mdl{True{}, Ef.LvMap{Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}, Ef.Null{}, Ef.Wire{}}}, Ef.Minimal{})] == [Ef.Max{}, Ef.High{}, Ef.Low{}] : List<&2, Ef.Lv>}

law effort_clamp_none:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for none: {Ef.offered(m) == [] : List<&2, Ef.Lv>}
  {Ef.clamp(m, l) == Ef.Off{} : Ef.Lv}

law effort_clamp_offered:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for ne: {Ef.empty(Ef.offered(m)) == False{} : Bool}
  {Ef.has(Ef.offered(m), Ef.clamp(m, l)) == True{} : Bool}

law effort_clamp_idem:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  {Ef.clamp(m, Ef.clamp(m, l)) == Ef.clamp(m, l) : Ef.Lv}

law effort_cycle_moves:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for +d: Ef.Dir
  {Maybe.is_some(&2, Ef.Lv, Ef.cycle(m, l, d)) == Nat.is_le(2n, List.length(&2, Ef.Lv, Ef.offered(m))) : Bool}

law effort_cycle_from_clamp:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for +d: Ef.Dir
  {Ef.cycle(m, l, d) == Ef.cycle(m, Ef.clamp(m, l), d) : Maybe<&2, Ef.Lv>}

law effort_cycle_next:
  for +m: Ef.Mdl
  for +pre: List<&2, Ef.Lv>
  for +a: Ef.Lv
  for +b: Ef.Lv
  for +post: List<&2, Ef.Lv>
  for +split: {Ef.offered(m) == List.append(&2, Ef.Lv, pre, a <> b <> post) : List<&2, Ef.Lv>}
  {Ef.cycle(m, a, Ef.Forward{}) == Some{b} : Maybe<&2, Ef.Lv>}

law effort_cycle_wrap:
  for +m: Ef.Mdl
  for +h: Ef.Lv
  for +pre: List<&2, Ef.Lv>
  for +z: Ef.Lv
  for +split: {Ef.offered(m) == List.append(&2, Ef.Lv, h <> pre, [z]) : List<&2, Ef.Lv>}
  {Ef.cycle(m, z, Ef.Forward{}) == Some{h} : Maybe<&2, Ef.Lv>}

law effort_cycle_prev:
  for +m: Ef.Mdl
  for +pre: List<&2, Ef.Lv>
  for +a: Ef.Lv
  for +b: Ef.Lv
  for +post: List<&2, Ef.Lv>
  for +split: {Ef.offered(m) == List.append(&2, Ef.Lv, pre, a <> b <> post) : List<&2, Ef.Lv>}
  {Ef.cycle(m, b, Ef.Backward{}) == Some{a} : Maybe<&2, Ef.Lv>}

law effort_cycle_wrap_back:
  for +m: Ef.Mdl
  for +h: Ef.Lv
  for +pre: List<&2, Ef.Lv>
  for +z: Ef.Lv
  for split: {Ef.offered(m) == List.append(&2, Ef.Lv, h <> pre, [z]) : List<&2, Ef.Lv>}
  {Ef.cycle(m, h, Ef.Backward{}) == Some{z} : Maybe<&2, Ef.Lv>}

law effort_cycle_inverse:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for in: {Ef.has(Ef.offered(m), l) == True{} : Bool}
  {Ef.turn(m, Ef.turn(m, l, Ef.Forward{}), Ef.Backward{}) == l : Ef.Lv}

law effort_cycle_inverse_back:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for in: {Ef.has(Ef.offered(m), l) == True{} : Bool}
  {Ef.turn(m, Ef.turn(m, l, Ef.Backward{}), Ef.Forward{}) == l : Ef.Lv}

law effort_open_fits:
  for +mo: Maybe<&2, Ef.Mdl>
  for +st: Maybe<&2, Ef.Lv>
  for +dflt: Ef.Lv
  for +k: Ef.Lv
  for fit: {effort_fits(mo, Maybe.default(&2, Ef.Lv, st, dflt), k) == True{} : Bool}
  {Ef.open(Ef.Sess{mo, st}, dflt) == Ef.Sess{mo, Some{k}} : Ef.Sess}

law effort_switch_fits:
  for +m: Ef.Mdl
  for +mo: Maybe<&2, Ef.Mdl>
  for +st: Maybe<&2, Ef.Lv>
  for +r: Maybe<&2, Ef.Lv>
  for fit: {effort_fits_m(Some{m}, st, r) == True{} : Bool}
  {Ef.act(Ef.Switch{m}, Ef.Sess{mo, st}) == Ef.Sess{Some{m}, r} : Ef.Sess}

law effort_set_fits:
  for +mo: Maybe<&2, Ef.Mdl>
  for st: Maybe<&2, Ef.Lv>
  for +k: Ef.Lv
  for +j: Ef.Lv
  for fit: {effort_fits(mo, k, j) == True{} : Bool}
  {Ef.act(Ef.SetLevel{k}, Ef.Sess{mo, st}) == Ef.Sess{mo, Some{j}} : Ef.Sess}

law effort_step_turns:
  for +m: Ef.Mdl
  for +l: Ef.Lv
  for +d: Ef.Dir
  {Ef.act(Ef.Step{d}, Ef.Sess{Some{m}, Some{l}}) == Ef.Sess{Some{m}, Some{Maybe.default(&2, Ef.Lv, Ef.cycle(m, l, d), l)}} : Ef.Sess}

law effort_step_still:
  for +mo: Maybe<&2, Ef.Mdl>
  for +st: Maybe<&2, Ef.Lv>
  for +d: Ef.Dir
  for idle: {Bool.or(Maybe.is_none(&2, Ef.Mdl, mo), Maybe.is_none(&2, Ef.Lv, st)) == True{} : Bool}
  {Ef.act(Ef.Step{d}, Ef.Sess{mo, st}) == Ef.Sess{mo, st} : Ef.Sess}

law effort_run_in_order:
  for +a: Ef.Act
  for +xs: List<&2, Ef.Act>
  for +ys: List<&2, Ef.Act>
  for +s: Ef.Sess
  {Ef.run([a], s) == Ef.act(a, s) : Ef.Sess} & {Ef.run(List.append(&2, Ef.Act, xs, ys), s) == Ef.run(ys, Ef.run(xs, s)) : Ef.Sess}

law effort_sent_fits:
  for +mo: Maybe<&2, Ef.Mdl>
  for +st: Maybe<&2, Ef.Lv>
  for +k: Ef.Lv
  for fit: {effort_fits(mo, Maybe.default(&2, Ef.Lv, st, Ef.Off{}), k) == True{} : Bool}
  {Ef.sent(Ef.Sess{mo, st}) == k : Ef.Lv}

law effort_shown_fits:
  for +mo: Maybe<&2, Ef.Mdl>
  for +l: Ef.Lv
  for +k: Ef.Lv
  for fit: {effort_fits(mo, l, k) == True{} : Bool}
  {Ef.shown(Ef.Sess{mo, Some{l}}) == Ef.Level{k} : Ef.Shown}

law effort_unset_stays:
  for +mo: Maybe<&2, Ef.Mdl>
  for +acts: List<&2, Ef.Act>
  for noset: {effort_no_set(acts) == True{} : Bool}
  {Ef.shown(Ef.run(acts, Ef.Sess{mo, None{}})) == Ef.Default{} : Ef.Shown}

law effort_settle_offered:
  for +m: Ef.Mdl
  for +st: Maybe<&2, Ef.Lv>
  for +dflt: Ef.Lv
  for +k: Ef.Lv
  for ne: {Ef.empty(Ef.offered(m)) == False{} : Bool}
  for settled: {Ef.Sess.stored(Ef.open(Ef.Sess{Some{m}, st}, dflt)) == Some{k} : Maybe<&2, Ef.Lv>}
  {Ef.has(Ef.offered(m), k) == True{} : Bool}

law effort_stored_is_sent:
  for +s: Ef.Sess
  for +dflt: Ef.Lv
  for +acts: List<&2, Ef.Act>
  {Ef.Sess.stored(Ef.run(acts, Ef.open(s, dflt))) == Some{Ef.sent(Ef.run(acts, Ef.open(s, dflt)))} : Maybe<&2, Ef.Lv>}

law effort_shown_is_sent:
  for +s: Ef.Sess
  for +dflt: Ef.Lv
  for +acts: List<&2, Ef.Act>
  {Ef.shown(Ef.run(acts, Ef.open(s, dflt))) == Ef.Level{Ef.sent(Ef.run(acts, Ef.open(s, dflt)))} : Ef.Shown}
