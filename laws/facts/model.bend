import Base
import ../../bend/facts.bend as Fx

def effort_spec.at(m: Fx.EMap, l: Fx.ELv) -> Maybe<&2, Maybe<&2, Nat>>:
  match m:
    case Fx.EMap{mi, lo, me, hi, xh, mx}:
      match l:
        case Fx.EMinimal{}:
          mi
        case Fx.ELow{}:
          lo
        case Fx.EMedium{}:
          me
        case Fx.EHigh{}:
          hi
        case Fx.EXhigh{}:
          xh
        case Fx.EMax{}:
          mx

def customs_spec(c: Fx.Customs, l: Fx.Lv) -> Maybe<&2, Nat>:
  match c:
    case Fx.Customs{mi, lo, me, hi}:
      match l:
        case Fx.Minimal{}:
          mi
        case Fx.Low{}:
          lo
        case Fx.Medium{}:
          me
        case Fx.High{}:
          hi

law facts_google_budget_at_most_high:
  for +b: Fx.Budgets
  for c: Fx.Customs
  for +l: Fx.Lv
  for +ordered: {Fx.Budgets.ordered(b) == True{} : Bool}
  {Nat.is_le(Fx.gtokens(b, c, l), Fx.Budgets.high(b)) == True{} : Bool}

law facts_google_budget_at_least_minimal:
  for +b: Fx.Budgets
  for c: Fx.Customs
  for +l: Fx.Lv
  for +ordered: {Fx.Budgets.ordered(b) == True{} : Bool}
  {Nat.is_le(Fx.Budgets.minimal(b), Fx.gtokens(b, c, l)) == True{} : Bool}

law facts_google_rule_is_the_table:
  for +b: Fx.Budgets
  for +l: Fx.Lv
  for +ordered: {Fx.Budgets.ordered(b) == True{} : Bool}
  {Fx.gtokens(b, Fx.Customs.none(), l) == Fx.Budgets.at(b, l) : Nat}

def rule_falls(+mi: Nat, +lo: Nat, +me: Nat, +hi: Nat) -> Bool:
  Bool.or(Nat.is_lt(lo, mi), Bool.or(Nat.is_lt(me, lo), Nat.is_lt(hi, me)))

def rule_at(+mi: Nat, +lo: Nat, +me: Nat, +hi: Nat, l: Fx.Lv) -> Nat:
  match l:
    case Fx.Minimal{}:
      mi
    case Fx.Low{}:
      lo
    case Fx.Medium{}:
      me
    case Fx.High{}:
      hi

law facts_google_unordered_refused:
  for +mi: Nat
  for +lo: Nat
  for +me: Nat
  for +hi: Nat
  for +c: Fx.Customs
  for +l: Fx.Lv
  for +falls: {rule_falls(mi, lo, me, hi) == True{} : Bool}
  {Fx.gbudget(Some{Fx.Budgets{mi, lo, me, hi}}, c, l) == Fx.Unordered{} : Fx.GB}

law facts_google_user_kept:
  for +mi: Nat
  for +lo: Nat
  for +me: Nat
  for +hi: Nat
  for +c: Fx.Customs
  for +l: Fx.Lv
  for +n: Nat
  for +ok: {rule_falls(mi, lo, me, hi) == False{} : Bool}
  for +u: {customs_spec(c, l) == Some{n} : Maybe<&2, Nat>}
  for +above: {Nat.is_le(mi, n) == True{} : Bool}
  for +below: {Nat.is_le(n, hi) == True{} : Bool}
  {Fx.gbudget(Some{Fx.Budgets{mi, lo, me, hi}}, c, l) == Fx.Tokens{n} : Fx.GB}

law facts_google_user_raised:
  for +mi: Nat
  for +lo: Nat
  for +me: Nat
  for +hi: Nat
  for +c: Fx.Customs
  for +l: Fx.Lv
  for +n: Nat
  for +ok: {rule_falls(mi, lo, me, hi) == False{} : Bool}
  for +u: {customs_spec(c, l) == Some{n} : Maybe<&2, Nat>}
  for +low: {Nat.is_lt(n, mi) == True{} : Bool}
  {Fx.gbudget(Some{Fx.Budgets{mi, lo, me, hi}}, c, l) == Fx.Tokens{mi} : Fx.GB}

law facts_google_user_lowered:
  for +mi: Nat
  for +lo: Nat
  for +me: Nat
  for +hi: Nat
  for +c: Fx.Customs
  for +l: Fx.Lv
  for +n: Nat
  for +ok: {rule_falls(mi, lo, me, hi) == False{} : Bool}
  for +u: {customs_spec(c, l) == Some{n} : Maybe<&2, Nat>}
  for +high: {Nat.is_lt(hi, n) == True{} : Bool}
  {Fx.gbudget(Some{Fx.Budgets{mi, lo, me, hi}}, c, l) == Fx.Tokens{hi} : Fx.GB}

law facts_google_rule_default:
  for +mi: Nat
  for +lo: Nat
  for +me: Nat
  for +hi: Nat
  for +c: Fx.Customs
  for +l: Fx.Lv
  for +ok: {rule_falls(mi, lo, me, hi) == False{} : Bool}
  for +u: {customs_spec(c, l) == None{} : Maybe<&2, Nat>}
  {Fx.gbudget(Some{Fx.Budgets{mi, lo, me, hi}}, c, l) == Fx.Tokens{rule_at(mi, lo, me, hi, l)} : Fx.GB}

law facts_fit_budget_under_ceiling:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  {Nat.is_le(Fx.Fit.budget(Fx.fit(base, mm, b, a, win)), Fx.Fit.max(Fx.fit(base, mm, b, a, win))) == True{} : Bool}

law facts_fit_ceiling_under_model:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +w: Nat
  for +p: Nat
  for +s: Nat
  for +f: Nat
  for +st: Bool
  for hf: {Nat.is_le(f, mm) == True{} : Bool}
  {Nat.is_le(Fx.Fit.max(Fx.fit(base, mm, b, a, Fx.Win{w, p, s, f, st})), mm) == True{} : Bool}

law facts_room_leaves_the_answer:
  for +b: Nat
  for +m: Nat
  for +a: Nat
  for fits: {Nat.is_le(a, m) == True{} : Bool}
  {Nat.is_le(Nat.add(Fx.room(b, m, a), a), m) == True{} : Bool}

law facts_room_at_most_budget:
  for +b: Nat
  for +m: Nat
  for +a: Nat
  {Nat.is_le(Fx.room(b, m, a), b) == True{} : Bool}

law facts_room_cut_only_for_answer:
  for +b: Nat
  for +m: Nat
  for +a: Nat
  for +fits: {Nat.is_le(a, m) == True{} : Bool}
  {Bool.or(Nat.is_eq(Fx.room(b, m, a), b), Nat.is_eq(Nat.add(a, Fx.room(b, m, a)), m)) == True{} : Bool}

law facts_room_no_room:
  for +b: Nat
  for +m: Nat
  for +a: Nat
  for +h: {Nat.is_lt(m, a) == True{} : Bool}
  {Fx.room(b, m, a) == 0n : Nat}

law facts_aux_keeps_answer_room:
  for +c: Fx.Customs
  for +d: Fx.Budgets
  for +a: Nat
  for +top: Nat
  for +fits: {Nat.is_le(Nat.add(Fx.budget(c, d, Fx.High{}), a), top) == True{} : Bool}
  {Fx.aux(c, d, a, top) == Nat.add(Fx.budget(c, d, Fx.High{}), a) : Nat}

law facts_aux_saturates_at_top:
  for +c: Fx.Customs
  for +d: Fx.Budgets
  for +a: Nat
  for +top: Nat
  for +past: {Nat.is_lt(top, Nat.add(Fx.budget(c, d, Fx.High{}), a)) == True{} : Bool}
  {Fx.aux(c, d, a, top) == top : Nat}

def budgets.held(x: Nat, +lo: Nat, +hi: Nat) -> Nat:
  Nat.max(lo, Nat.min(x, hi))

law facts_budget_levels:
  {[Fx.Lv.of(Fx.EMinimal{}), Fx.Lv.of(Fx.ELow{}), Fx.Lv.of(Fx.EMedium{}), Fx.Lv.of(Fx.EHigh{}), Fx.Lv.of(Fx.EXhigh{}), Fx.Lv.of(Fx.EMax{})] == [Fx.Minimal{}, Fx.Low{}, Fx.Medium{}, Fx.High{}, Fx.High{}, Fx.High{}] : List<&2, Fx.Lv>}

def budgets.fit(+m: Nat, +b: Nat, +a: Nat) -> Fx.Fit:
  Fx.Fit{m, Nat.min(b, Nat.sub(m, a))}

def fit_caller(base: Maybe<&2, Nat>, +mm: Nat, +b: Nat) -> Maybe<&2, Nat>:
  match base:
    case None{}:
      None{}
    case Some{x}:
      Some{Nat.min(Nat.add(x, b), mm)}

law facts_fit_ceiling_is_the_cap:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  {Some{Fx.Fit.max(Fx.fit(base, mm, b, a, win))} == Fx.cap(fit_caller(base, mm, b), mm, True{}, win) : Maybe<&2, Nat>}

law facts_fit_budget_at_most_level:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  {Nat.is_le(Fx.Fit.budget(Fx.fit(base, mm, b, a, win)), b) == True{} : Bool}

law facts_fit_budget_cut_only_for_answer:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  for +h: {Nat.is_le(a, Fx.Fit.max(Fx.fit(base, mm, b, a, win))) == True{} : Bool}
  {Bool.or(Nat.is_eq(Fx.Fit.budget(Fx.fit(base, mm, b, a, win)), b), Nat.is_eq(Nat.add(a, Fx.Fit.budget(Fx.fit(base, mm, b, a, win))), Fx.Fit.max(Fx.fit(base, mm, b, a, win)))) == True{} : Bool}

law facts_fit_saturated_caller:
  for +x: Nat
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  for +above: {Nat.is_le(mm, x) == True{} : Bool}
  {Fx.fit(Some{x}, mm, b, a, win) == Fx.fit(None{}, mm, b, a, win) : Fx.Fit}

law facts_fit_saturated_budget:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b1: Nat
  for +b2: Nat
  for +a: Nat
  for +w: Nat
  for +p: Nat
  for +s: Nat
  for +f: Nat
  for +st: Bool
  for +h1: {Nat.is_le(mm, b1) == True{} : Bool}
  for +h2: {Nat.is_le(mm, b2) == True{} : Bool}
  for +hf: {Nat.is_le(f, mm) == True{} : Bool}
  {Fx.fit(base, mm, b1, a, Fx.Win{w, p, s, f, st}) == Fx.fit(base, mm, b2, a, Fx.Win{w, p, s, f, st}) : Fx.Fit}

law facts_fit_answer_room:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  for h: {Nat.is_le(a, Fx.Fit.max(Fx.fit(base, mm, b, a, win))) == True{} : Bool}
  {Nat.is_le(Nat.add(Fx.Fit.budget(Fx.fit(base, mm, b, a, win)), a), Fx.Fit.max(Fx.fit(base, mm, b, a, win))) == True{} : Bool}

law facts_fit_no_room_no_thinking:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +b: Nat
  for +a: Nat
  for +win: Fx.Win
  for h: {Nat.is_lt(Fx.Fit.max(Fx.fit(base, mm, b, a, win)), a) == True{} : Bool}
  {Fx.Fit.budget(Fx.fit(base, mm, b, a, win)) == 0n : Nat}

def cap_want(caller: Maybe<&2, Nat>, mm: Nat) -> Nat:
  Maybe.default(&2, Nat, caller, mm)

def cap_conflict(x: Nat, win: Fx.Win) -> Bool:
  match win:
    case Fx.Win{+w, p, s, f, st}:
      Bool.and(Bool.not(st), Bool.and(Nat.is_lt(0n, w), Nat.is_lt(w, Nat.add(Nat.add(p, s), x))))

def cap_room(win: Fx.Win) -> Nat:
  match win:
    case Fx.Win{w, p, s, f, st}:
      Nat.max(f, Nat.sub(w, Nat.add(p, s)))

def cap_left_out(caller: Maybe<&2, Nat>, needs: Bool) -> Bool:
  match caller:
    case Some{x}:
      False{}
    case None{}:
      Bool.not(needs)

def cap_present(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case Some{x}:
      True{}
    case None{}:
      False{}

law facts_cap_keeps_the_want:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +needs: Bool
  for +win: Fx.Win
  for h1: {cap_left_out(caller, needs) == False{} : Bool}
  for h2: {cap_conflict(cap_want(caller, mm), win) == False{} : Bool}
  {Fx.cap(caller, mm, needs, win) == Some{cap_want(caller, mm)} : Maybe<&2, Nat>}

law facts_cap_shrinks_on_conflict:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +needs: Bool
  for +win: Fx.Win
  for h1: {cap_left_out(caller, needs) == False{} : Bool}
  for h2: {cap_conflict(cap_want(caller, mm), win) == True{} : Bool}
  {Fx.cap(caller, mm, needs, win) == Some{cap_room(win)} : Maybe<&2, Nat>}

law facts_cap_never_below_floor:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +needs: Bool
  for +w: Nat
  for +p: Nat
  for +s: Nat
  for +f: Nat
  for +st: Bool
  for h1: {cap_left_out(caller, needs) == False{} : Bool}
  for h2: {cap_conflict(cap_want(caller, mm), Fx.Win{w, p, s, f, st}) == True{} : Bool}
  {Nat.is_le(f, Maybe.default(&2, Nat, Fx.cap(caller, mm, needs, Fx.Win{w, p, s, f, st}), 0n)) == True{} : Bool}

law facts_cap_stops_never_shrinks:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +needs: Bool
  for +w: Nat
  for +p: Nat
  for +s: Nat
  for +f: Nat
  for h1: {cap_left_out(caller, needs) == False{} : Bool}
  {Fx.cap(caller, mm, needs, Fx.Win{w, p, s, f, True{}}) == Some{cap_want(caller, mm)} : Maybe<&2, Nat>}

law facts_cap_omits_only_the_default:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +win: Fx.Win
  {cap_present(Fx.cap(caller, mm, False{}, win)) == cap_present(caller) : Bool}

law facts_cap_omission_ignores_window_and_max:
  for +caller: Maybe<&2, Nat>
  for +needs: Bool
  for +mm1: Nat
  for +win1: Fx.Win
  for +mm2: Nat
  for +win2: Fx.Win
  {cap_present(Fx.cap(caller, mm1, needs, win1)) == cap_present(Fx.cap(caller, mm2, needs, win2)) : Bool}

law facts_cap_needs_never_omits:
  for +caller: Maybe<&2, Nat>
  for +mm: Nat
  for +win: Fx.Win
  {cap_present(Fx.cap(caller, mm, True{}, win)) == True{} : Bool}

law facts_cap_example:
  {Fx.cap(None{}, 64n, False{}, Fx.Win{64n, 30n, 4n, 1n, False{}}) == None{} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 20n, False{}, Fx.Win{100n, 10n, 4n, 1n, False{}}) == None{} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 20n, True{}, Fx.Win{100n, 10n, 4n, 1n, False{}}) == Some{20n} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 20n, True{}, Fx.Win{100n, 90n, 4n, 1n, False{}}) == Some{6n} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 20n, True{}, Fx.Win{100n, 90n, 4n, 1n, True{}}) == Some{20n} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 64n, True{}, Fx.Win{64n, 30n, 4n, 1n, False{}}) == Some{30n} : Maybe<&2, Nat>} &
  {Fx.cap(None{}, 64n, True{}, Fx.Win{64n, 3n, 4n, 1n, False{}}) == Some{57n} : Maybe<&2, Nat>} &
  {Fx.cap(Some{8n}, 64n, False{}, Fx.Win{64n, 99n, 4n, 1n, False{}}) == Some{1n} : Maybe<&2, Nat>}

law facts_aux_cap_within:
  for +b: Nat
  for +a: Nat
  for +top: Nat
  {Fx.aux_cap.within(b, a, top) == Nat.min(Fx.aux_cap(b, a), top) : Nat}

def effort_old.mapped(e: Maybe<&2, Maybe<&2, Nat>>, d: Nat) -> Nat:
  match e:
    case Some{w}:
      match w:
        case Some{v}:
          v
        case None{}:
          d
    case None{}:
      d

def effort_old.xhigh(native: Bool, e: Maybe<&2, Maybe<&2, Nat>>) -> Nat:
  match native:
    case True{}:
      5n
    case False{}:
      effort_old.mapped(e, 4n)

def effort_old(native: Bool, e: Maybe<&2, Maybe<&2, Nat>>, l: Fx.ELv) -> Nat:
  match l:
    case Fx.EMinimal{}:
      effort_old.mapped(e, 2n)
    case Fx.ELow{}:
      effort_old.mapped(e, 2n)
    case Fx.EMedium{}:
      effort_old.mapped(e, 3n)
    case Fx.EHigh{}:
      effort_old.mapped(e, 4n)
    case Fx.EXhigh{}:
      effort_old.xhigh(native, e)
    case Fx.EMax{}:
      effort_old.mapped(e, 4n)

def effort_old.five(e: Maybe<&2, Maybe<&2, Nat>>) -> Bool:
  match e:
    case Some{w}:
      match w:
        case Some{v}:
          Nat.is_eq(v, 5n)
        case None{}:
          False{}
    case None{}:
      False{}

def effort_old.kept(native: Bool, m: Fx.EMap) -> Bool:
  match native:
    case True{}:
      effort_old.five(effort_spec.at(m, Fx.EXhigh{}))
    case False{}:
      True{}

law facts_bedrock_effort_oracle:
  for +native: Bool
  for +m: Fx.EMap
  for +l: Fx.ELv
  for +ok: {effort_old.kept(native, m) == True{} : Bool}
  {Fx.effort(m, l) == effort_old(native, effort_spec.at(m, l), l) : Nat}

law facts_bedrock_budget_oracle:
  for c: Fx.Customs
  for +l: Fx.Lv
  {Fx.budget(c, Fx.budgets.shipped(), l) == Fx.budget.old(c, l) : Nat}

def row_of_model(r: Fx.PRow, +m: Nat, +t: Nat) -> Bool:
  match r:
    case Fx.PRow{rm, rt, k}:
      match rm:
        case None{}:
          False{}
        case Some{x}:
          Bool.and(Nat.is_eq(x, m), Nat.is_eq(rt, t))

def row_of_all(r: Fx.PRow, +t: Nat) -> Bool:
  match r:
    case Fx.PRow{rm, rt, k}:
      match rm:
        case None{}:
          Nat.is_eq(rt, t)
        case Some{x}:
          False{}

def rows_of_model(rows: List<&2, Fx.PRow>, +m: Nat, +t: Nat) -> Bool:
  match rows:
    case Nil{}:
      False{}
    case r <> more:
      Bool.or(row_of_model(r, m, t), rows_of_model(more, m, t))

def rows_of_all(rows: List<&2, Fx.PRow>, +t: Nat) -> Bool:
  match rows:
    case Nil{}:
      False{}
    case r <> more:
      Bool.or(row_of_all(r, t), rows_of_all(more, t))

law facts_tier_price_model_row_first:
  for +pre: List<&2, Fx.PRow>
  for +post: List<&2, Fx.PRow>
  for +m: Nat
  for +t: Nat
  for +k: Nat
  for +first: {rows_of_model(pre, m, t) == False{} : Bool}
  {Fx.price(List.append(&2, Fx.PRow, pre, Fx.PRow{Some{m}, t, k} <> post), m, t) == Some{k} : Maybe<&2, Nat>}

law facts_price_wide_row_next:
  for +pre: List<&2, Fx.PRow>
  for +post: List<&2, Fx.PRow>
  for +m: Nat
  for +t: Nat
  for +k: Nat
  for +none: {rows_of_model(List.append(&2, Fx.PRow, pre, Fx.PRow{None{}, t, k} <> post), m, t) == False{} : Bool}
  for +first: {rows_of_all(pre, t) == False{} : Bool}
  {Fx.price(List.append(&2, Fx.PRow, pre, Fx.PRow{None{}, t, k} <> post), m, t) == Some{k} : Maybe<&2, Nat>}

law facts_price_no_row_none:
  for +rows: List<&2, Fx.PRow>
  for +m: Nat
  for +t: Nat
  for +none: {rows_of_model(rows, m, t) == False{} : Bool}
  for +wide: {rows_of_all(rows, t) == False{} : Bool}
  {Fx.price(rows, m, t) == None{} : Maybe<&2, Nat>}

law facts_tier_price_openai_oracle:
  for m: Nat
  for t: Nat
  {Maybe.default(&2, Nat, Fx.price(Fx.prices.openai(), m, t), 100n) == Fx.price.old.openai(m, t) : Nat}

law facts_tier_price_codex_oracle:
  for m: Nat
  for t: Nat
  {Maybe.default(&2, Nat, Fx.price(Fx.prices.codex(), m, t), 100n) == Fx.price.old.codex(m, t) : Nat}

def reasoning_spec.rank(l: Fx.ELv) -> Nat:
  match l:
    case Fx.EMinimal{}:
      0n
    case Fx.ELow{}:
      1n
    case Fx.EMedium{}:
      2n
    case Fx.EHigh{}:
      3n
    case Fx.EXhigh{}:
      4n
    case Fx.EMax{}:
      5n

def reasoning_spec.gpt(l: Fx.ELv) -> Nat:
  Nat.max(2n, Nat.add(reasoning_spec.rank(l), 1n))

def reasoning_spec.wire(e: Maybe<&2, Maybe<&2, Nat>>, d: Nat) -> Nat:
  match e:
    case None{}:
      d
    case Some{w}:
      Maybe.default(&2, Nat, w, d)

def reasoning_spec.shaped(x: Fx.Shape, e: Maybe<&2, Maybe<&2, Nat>>, +l: Fx.ELv) -> Fx.RFields:
  match x:
    case Fx.SGpt{}:
      Fx.RNested{reasoning_spec.wire(e, reasoning_spec.gpt(l))}
    case Fx.SClaude{}:
      Fx.RThinking{}

def reasoning_spec(s: Maybe<&2, Fx.Shape>, e: Maybe<&2, Maybe<&2, Nat>>, +l: Fx.ELv) -> Fx.RFields:
  match s:
    case Some{x}:
      reasoning_spec.shaped(x, e, l)
    case None{}:
      Fx.RThinking{}

law facts_reasoning_exact:
  for s: Maybe<&2, Fx.Shape>
  for e: Maybe<&2, Maybe<&2, Nat>>
  for +l: Fx.ELv
  {Fx.reasoning(s, e, l) == reasoning_spec(s, e, l) : Fx.RFields}

law facts_reasoning_example:
  {Fx.reasoning(Some{Fx.SClaude{}}, None{}, Fx.EHigh{}) == Fx.RThinking{} : Fx.RFields} &
  {Fx.reasoning(Some{Fx.SGpt{}}, None{}, Fx.EXhigh{}) == Fx.RNested{5n} : Fx.RFields} &
  {Fx.reasoning(Some{Fx.SGpt{}}, None{}, Fx.EMax{}) == Fx.RNested{6n} : Fx.RFields} &
  {Fx.reasoning(Some{Fx.SGpt{}}, Some{Some{0n}}, Fx.EHigh{}) == Fx.RNested{0n} : Fx.RFields} &
  {Fx.reasoning(Some{Fx.SGpt{}}, Some{None{}}, Fx.EMinimal{}) == Fx.RNested{2n} : Fx.RFields} &
  {Fx.reasoning(None{}, Some{Some{0n}}, Fx.EMinimal{}) == Fx.RThinking{} : Fx.RFields}
