import Base
import ../../bend/facts.bend as Fx
import ../../bend/ffi_facts.bend as FFx
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def core_customs_fit(c: Fx.Customs) -> Bool:
  match c:
    case Fx.Customs{mi, lo, me, hi}:
      Bool.and(LawsBase.core_mfits(mi), Bool.and(LawsBase.core_mfits(lo), Bool.and(LawsBase.core_mfits(me), LawsBase.core_mfits(hi))))

def core_budgets_fit(b: Fx.Budgets) -> Bool:
  match b:
    case Fx.Budgets{mi, lo, me, hi}:
      Bool.and(LawsBase.wire_fits(mi), Bool.and(LawsBase.wire_fits(lo), Bool.and(LawsBase.wire_fits(me), LawsBase.wire_fits(hi))))

def core_mbudgets_fit(m: Maybe<&2, Fx.Budgets>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{b}:
      core_budgets_fit(b)

def core_win_fit(w: Fx.Win) -> Bool:
  match w:
    case Fx.Win{n, p, s, f, st}:
      Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(p), Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(f))))

def core_facts_req_fits(q: FFx.Req) -> Bool:
  match q:
    case FFx.Level{l, c, d}:
      Bool.and(core_customs_fit(c), core_budgets_fit(d))
    case FFx.Room{b, m, a}:
      Bool.and(LawsBase.wire_fits(b), Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(a)))
    case FFx.Adjust{base, mm, l, c, d, a, w}:
      Bool.and(LawsBase.core_mfits(base), Bool.and(LawsBase.wire_fits(mm), Bool.and(core_customs_fit(c), Bool.and(core_budgets_fit(d), Bool.and(LawsBase.wire_fits(a), core_win_fit(w))))))
    case FFx.Google{rule, c, l}:
      Bool.and(core_mbudgets_fit(rule), core_customs_fit(c))
    case FFx.Aux{c, d, a, top}:
      Bool.and(core_customs_fit(c), Bool.and(core_budgets_fit(d), Bool.and(LawsBase.wire_fits(a), LawsBase.wire_fits(top))))
    case FFx.Cap{x, mm, n, w}:
      Bool.and(LawsBase.core_mfits(x), Bool.and(LawsBase.wire_fits(mm), core_win_fit(w)))

law core_facts_cap:
  for +x: Maybe<&2, Nat>
  for +mm: Nat
  for +n: Bool
  for +w: Fx.Win
  for h: {core_facts_req_fits(FFx.Cap{x, mm, n, w}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Cap{x, mm, n, w}, "")) == FFx.put_mnat(Fx.cap(x, mm, n, w), "") : String}

law core_facts_left_over:
  for +q: FFx.Req
  for c: Char
  for rest: String
  for h: {core_facts_req_fits(q) == True{} : Bool}
  {FFx.ffi(FFx.put_req(q, SCon{c, rest})) == Wr.err("budget request: input left over") : String}

law core_facts_req_example:
  {core_facts_req_fits(FFx.Adjust{Some{100n}, 64n, Fx.EXhigh{}, Fx.Customs{None{}, Some{5n}, None{}, None{}}, Fx.Budgets{1n, 2n, 3n, 4n}, 8n, Fx.Win{9n, 5n, 4n, 1n, False{}}}) == True{} : Bool} & {FFx.put_req(FFx.Adjust{Some{100n}, 64n, Fx.EXhigh{}, Fx.Customs{None{}, Some{5n}, None{}, None{}}, Fx.Budgets{1n, 2n, 3n, 4n}, 8n, Fx.Win{9n, 5n, 4n, 1n, False{}}}, "") == "2,1,100,64,4,0,1,5,0,0,1,2,3,4,8,9,5,4,1,F" : String}

law core_facts_cap_example:
  {FFx.put_req(FFx.Cap{None{}, 64n, False{}, Fx.Win{64n, 30n, 4n, 1n, False{}}}, "") == "5,0,64,F64,30,4,1,F" : String} & {FFx.ffi("5,0,64,F64,30,4,1,F") == "0," : String} & {FFx.ffi("5,0,20,T100,10,4,1,F") == "1,20," : String}

law core_facts_reply_example:
  {FFx.put_gb(Fx.Dynamic{}, FFx.put_gb(Fx.Tokens{5n}, FFx.put_gb(Fx.Unordered{}, ""))) == "0,1,5,2," : String} & {FFx.put_fit(Fx.Fit{9n, 4n}, "") == "9,4," : String}

law core_facts_malformed_example:
  {FFx.get_req("6,") == Wr.Bad{} : Wr.Dec<FFx.Req>} & {FFx.ffi("6,") == Wr.err("budget request: malformed") : String}

def facts_spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def facts_spell_elv(l: Fx.ELv, rest: String) -> String:
  match l:
    case Fx.EMinimal{}:
      Wr.put_nat(0n, rest)
    case Fx.ELow{}:
      Wr.put_nat(1n, rest)
    case Fx.EMedium{}:
      Wr.put_nat(2n, rest)
    case Fx.EHigh{}:
      Wr.put_nat(3n, rest)
    case Fx.EXhigh{}:
      Wr.put_nat(4n, rest)
    case Fx.EMax{}:
      Wr.put_nat(5n, rest)

def facts_spell_lv(l: Fx.Lv, rest: String) -> String:
  match l:
    case Fx.Minimal{}:
      Wr.put_nat(0n, rest)
    case Fx.Low{}:
      Wr.put_nat(1n, rest)
    case Fx.Medium{}:
      Wr.put_nat(2n, rest)
    case Fx.High{}:
      Wr.put_nat(3n, rest)

def facts_spell_customs(c: Fx.Customs, rest: String) -> String:
  match c:
    case Fx.Customs{mi, lo, me, hi}:
      facts_spell_mnat(mi, facts_spell_mnat(lo, facts_spell_mnat(me, facts_spell_mnat(hi, rest))))

def facts_spell_budgets(b: Fx.Budgets, rest: String) -> String:
  match b:
    case Fx.Budgets{mi, lo, me, hi}:
      Wr.put_nat(mi, Wr.put_nat(lo, Wr.put_nat(me, Wr.put_nat(hi, rest))))

def facts_spell_mbudgets(m: Maybe<&2, Fx.Budgets>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{b}:
      Wr.put_nat(1n, facts_spell_budgets(b, rest))

def facts_spell_win(w: Fx.Win, rest: String) -> String:
  match w:
    case Fx.Win{n, p, s, f, st}:
      Wr.put_nat(n, Wr.put_nat(p, Wr.put_nat(s, Wr.put_nat(f, Wr.put_bool(st, rest)))))

def facts_spell_req(q: FFx.Req, rest: String) -> String:
  match q:
    case FFx.Level{l, c, d}:
      Wr.put_nat(0n, facts_spell_elv(l, facts_spell_customs(c, facts_spell_budgets(d, rest))))
    case FFx.Room{b, m, a}:
      Wr.put_nat(1n, Wr.put_nat(b, Wr.put_nat(m, Wr.put_nat(a, rest))))
    case FFx.Adjust{base, mm, l, c, d, a, w}:
      Wr.put_nat(2n, facts_spell_mnat(base, Wr.put_nat(mm, facts_spell_elv(l, facts_spell_customs(c, facts_spell_budgets(d, Wr.put_nat(a, facts_spell_win(w, rest))))))))
    case FFx.Google{rule, c, l}:
      Wr.put_nat(3n, facts_spell_mbudgets(rule, facts_spell_customs(c, facts_spell_lv(l, rest))))
    case FFx.Aux{c, d, a, top}:
      Wr.put_nat(4n, facts_spell_customs(c, facts_spell_budgets(d, Wr.put_nat(a, Wr.put_nat(top, rest)))))
    case FFx.Cap{x, mm, n, w}:
      Wr.put_nat(5n, facts_spell_mnat(x, Wr.put_nat(mm, Wr.put_bool(n, facts_spell_win(w, rest)))))

def facts_spell_fit(f: Fx.Fit, rest: String) -> String:
  match f:
    case Fx.Fit{m, b}:
      Wr.put_nat(m, Wr.put_nat(b, rest))

def facts_spell_gb(g: Fx.GB, rest: String) -> String:
  match g:
    case Fx.Dynamic{}:
      Wr.put_nat(0n, rest)
    case Fx.Tokens{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))
    case Fx.Unordered{}:
      Wr.put_nat(2n, rest)

law core_facts_round_trip:
  for +q: FFx.Req
  for +rest: String
  for +h: {core_facts_req_fits(q) == True{} : Bool}
  {FFx.get_req(facts_spell_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FFx.Req>}

def facts_spell_answer(q: FFx.Req) -> String:
  match q:
    case FFx.Level{l, c, d}:
      Wr.put_nat(Fx.budget(c, d, Fx.Lv.of(l)), "")
    case FFx.Room{b, m, a}:
      Wr.put_nat(Fx.room(b, m, a), "")
    case FFx.Adjust{base, mm, l, c, d, a, w}:
      facts_spell_fit(Fx.adjust(base, mm, l, c, d, a, w), "")
    case FFx.Google{rule, c, l}:
      facts_spell_gb(Fx.gbudget(rule, c, l), "")
    case FFx.Aux{c, d, a, top}:
      Wr.put_nat(Fx.aux(c, d, a, top), "")
    case FFx.Cap{x, mm, n, w}:
      facts_spell_mnat(Fx.cap(x, mm, n, w), "")

law core_facts_answers_spelled:
  for +q: FFx.Req
  for fits: {core_facts_req_fits(q) == True{} : Bool}
  {FFx.ffi(facts_spell_req(q, "")) == facts_spell_answer(q) : String}

law core_facts_left_over_spelled:
  for +q: FFx.Req
  for fits: {core_facts_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FFx.ffi(facts_spell_req(q, SCon{c, t})) == Wr.err("budget request: input left over") : String}

law core_facts_unknown_request:
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(6n+n, rest)) == Wr.err("budget request: malformed") : String}

law core_facts_unknown_level:
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(0n, Wr.put_nat(6n+n, rest))) == Wr.err("budget request: malformed") : String}

law core_facts_unknown_cap:
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(2n, Wr.put_nat(2n+n, rest))) == Wr.err("budget request: malformed") : String}

law core_facts_unknown_rule:
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(3n, Wr.put_nat(2n+n, rest))) == Wr.err("budget request: malformed") : String}

law core_facts_unknown_budget_level:
  for +rule: Maybe<&2, Fx.Budgets>
  for +c: Fx.Customs
  for fits: {Bool.and(core_mbudgets_fit(rule), core_customs_fit(c)) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(3n, facts_spell_mbudgets(rule, facts_spell_customs(c, Wr.put_nat(4n+n, rest))))) == Wr.err("budget request: malformed") : String}

law core_facts_unknown_custom:
  for +n: Nat
  for +rest: String
  {FFx.ffi(Wr.put_nat(4n, Wr.put_nat(2n+n, rest))) == Wr.err("budget request: malformed") : String}

law core_facts_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FFx.ffi(s)) == False{} : Bool}
  exs q: FFx.Req
  {(s, (core_facts_req_fits(q), FFx.ffi(s))) == (facts_spell_req(q, ""), (True{}, facts_spell_answer(q))) : String & (Bool & String)}

law core_facts_malformed_unless_request:
  for +s: String
  for other: {String.eq(FFx.ffi(s), Wr.err("budget request: malformed")) == False{} : Bool}
  exs q: FFx.Req
  exs rest: String
  {(s, core_facts_req_fits(q)) == (facts_spell_req(q, rest), True{}) : String & Bool}

law core_facts_tags_example:
  {[FFx.ffi("0,4,0,0,0,0,1,2,3,4,"), FFx.ffi("0,2,0,0,1,7,0,1,2,3,4,"), FFx.ffi("1,9,8,3,"), FFx.ffi("2,1,3,9,1,0,0,0,0,1,2,3,4,2,0,0,0,0,F"), FFx.ffi("2,0,6,3,0,0,0,1,7,1,2,3,4,2,0,0,0,0,F"), FFx.ffi("3,0,0,0,0,0,2,"), FFx.ffi("3,1,1,2,3,4,0,1,9,0,0,1,"), FFx.ffi("3,1,4,3,2,1,0,0,0,0,0,"), FFx.ffi("4,0,0,0,0,1,2,3,4,2,9,"), FFx.ffi("4,0,0,0,0,1,2,3,4,2,5,"), FFx.ffi("6,"), FFx.ffi("0,6,"), FFx.ffi("3,2,"), FFx.ffi("3,0,0,0,0,0,4,"), FFx.ffi(""), FFx.ffi("1,9,8,3,x")] == ["4,", "7,", "5,", "5,2,", "6,4,", "0,", "1,4,", "2,", "6,", "5,", Wr.err("budget request: malformed"), Wr.err("budget request: malformed"), Wr.err("budget request: malformed"), Wr.err("budget request: malformed"), Wr.err("budget request: malformed"), Wr.err("budget request: input left over")] : List<&2, String>}

law core_facts_level:
  for +l: Fx.ELv
  for +c: Fx.Customs
  for +d: Fx.Budgets
  for h: {core_facts_req_fits(FFx.Level{l, c, d}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Level{l, c, d}, "")) == Wr.put_nat(Fx.budget(c, d, Fx.Lv.of(l)), "") : String}

law core_facts_room:
  for +b: Nat
  for +m: Nat
  for +a: Nat
  for h: {core_facts_req_fits(FFx.Room{b, m, a}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Room{b, m, a}, "")) == Wr.put_nat(Fx.room(b, m, a), "") : String}

law core_facts_adjust:
  for +base: Maybe<&2, Nat>
  for +mm: Nat
  for +l: Fx.ELv
  for +c: Fx.Customs
  for +d: Fx.Budgets
  for +a: Nat
  for +w: Fx.Win
  for h: {core_facts_req_fits(FFx.Adjust{base, mm, l, c, d, a, w}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Adjust{base, mm, l, c, d, a, w}, "")) == FFx.put_fit(Fx.adjust(base, mm, l, c, d, a, w), "") : String}

law core_facts_google:
  for +rule: Maybe<&2, Fx.Budgets>
  for +c: Fx.Customs
  for +l: Fx.Lv
  for h: {core_facts_req_fits(FFx.Google{rule, c, l}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Google{rule, c, l}, "")) == FFx.put_gb(Fx.gbudget(rule, c, l), "") : String}

law core_facts_aux:
  for +c: Fx.Customs
  for +d: Fx.Budgets
  for +a: Nat
  for +top: Nat
  for h: {core_facts_req_fits(FFx.Aux{c, d, a, top}) == True{} : Bool}
  {FFx.ffi(FFx.put_req(FFx.Aux{c, d, a, top}, "")) == Wr.put_nat(Fx.aux(c, d, a, top), "") : String}

law core_facts_round_trip_orig:
  for +q: FFx.Req
  for rest: String
  for h: {core_facts_req_fits(q) == True{} : Bool}
  {FFx.get_req(FFx.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FFx.Req>}
