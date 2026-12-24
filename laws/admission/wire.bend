import Base
import ../../bend/admission.bend as Ad
import ../../bend/ffi_admission.bend as FAd
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def adw_lim_fits(l: Ad.Lim) -> Bool:
  match l:
    case Ad.Unl{}:
      True{}
    case Ad.Cap{p}:
      LawsBase.wire_fits(p)

def adw_lv_fits(t: Ad.Lv) -> Bool:
  match t:
    case Ad.Lv{k, c, s}:
      LawsBase.wire_fits(k)

def adw_lvs_fit(ts: List<&2, Ad.Lv>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case Con{t, u}:
      Bool.and(adw_lv_fits(t), adw_lvs_fit(u))

def adw_live_fits(x: Ad.Live) -> Bool:
  match x:
    case Ad.Live{l, q, +ts, n}:
      Bool.and(adw_lim_fits(l), Bool.and(LawsBase.wire_fits(q), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Ad.Lv, ts)), adw_lvs_fit(ts)), LawsBase.wire_fits(n))))

def adw_op_fits(o: Ad.Op) -> Bool:
  match o:
    case Ad.Admit{c}:
      True{}
    case Ad.Collect{k}:
      LawsBase.wire_fits(k)
    case Ad.Release{k}:
      LawsBase.wire_fits(k)
    case Ad.Depart{k}:
      LawsBase.wire_fits(k)
    case Ad.Limit{l, q}:
      Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q))

law adw_cls_round_trip:
  for c: Ad.Cls
  for rest: String
  {FAd.get_cls(FAd.put_cls(c, rest)) == Wr.Got{c, rest} : Wr.Dec<Ad.Cls>}

law adw_sts_round_trip:
  for s: Ad.Sts
  for rest: String
  {FAd.get_sts(FAd.put_sts(s, rest)) == Wr.Got{s, rest} : Wr.Dec<Ad.Sts>}

law adw_lim_round_trip:
  for +l: Ad.Lim
  for rest: String
  for h: {adw_lim_fits(l) == True{} : Bool}
  {FAd.get_lim(FAd.put_lim(l, rest)) == Wr.Got{l, rest} : Wr.Dec<Ad.Lim>}

law adw_lv_round_trip:
  for +t: Ad.Lv
  for rest: String
  for h: {adw_lv_fits(t) == True{} : Bool}
  {FAd.get_lv(FAd.put_lv(t, rest)) == Wr.Got{t, rest} : Wr.Dec<Ad.Lv>}

law adw_lvs_round_trip:
  for +ts: List<&2, Ad.Lv>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Ad.Lv, ts)), adw_lvs_fit(ts)) == True{} : Bool}
  {Wr.get_list(~Ad.Lv, ~FAd.get_lv, Wr.put_list(~Ad.Lv, ~FAd.put_lv, ts, rest)) == Wr.Got{ts, rest} : Wr.Dec<List<&2, Ad.Lv>>}

law adw_live_round_trip:
  for +x: Ad.Live
  for rest: String
  for h: {adw_live_fits(x) == True{} : Bool}
  {FAd.get_live(FAd.put_live(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Ad.Live>}

law adw_op_round_trip:
  for +o: Ad.Op
  for rest: String
  for h: {adw_op_fits(o) == True{} : Bool}
  {FAd.get_op(FAd.put_op(o, rest)) == Wr.Got{o, rest} : Wr.Dec<Ad.Op>}

law adw_open_round_trip:
  for +l: Ad.Lim
  for +q: Nat
  for rest: String
  for h: {Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q)) == True{} : Bool}
  {FAd.get_open(FAd.put_lim(l, Wr.put_nat(q, rest))) == Wr.Got{(l, q), rest} : Wr.Dec<+Sigma<Ad.Lim, x => Nat>>}

law adw_open_malformed:
  for +s: String
  for h: {FAd.get_open(s) == Wr.Bad{} : Wr.Dec<+Sigma<Ad.Lim, x => Nat>>}
  {FAd.open(s) == (FAd.Shut{}, Wr.err("admission: malformed open")) : FAd.St & String}

law adw_step_malformed:
  for x: Ad.Live
  for +s: String
  for h: {FAd.get_op(s) == Wr.Bad{} : Wr.Dec<Ad.Op>}
  {FAd.step(FAd.Running{x}, s) == (FAd.Running{x}, Wr.err("admission: malformed op")) : FAd.St & String}

law adw_shut_refuses:
  for s: String
  {FAd.step(FAd.Shut{}, s) == (FAd.Shut{}, Wr.err("admission: the open was refused")) : FAd.St & String}

law adw_tags_example:
  {FAd.put_cls(Ad.Ia{}, FAd.put_cls(Ad.Bg{}, "")) == "0,1," : String} & {FAd.put_sts(Ad.Queued{}, FAd.put_sts(Ad.Granted{}, FAd.put_sts(Ad.Held{}, FAd.put_sts(Ad.Preempted{}, FAd.put_sts(Ad.Ended{}, ""))))) == "0,1,2,3,4," : String}

law adw_lim_example:
  {adw_lim_fits(Ad.Cap{2n}) == True{} : Bool} & {FAd.put_lim(Ad.Cap{2n}, FAd.put_lim(Ad.Unl{}, "")) == "1,2,0," : String}

law adw_lv_example:
  {adw_lv_fits(Ad.Lv{3n, Ad.Bg{}, Ad.Preempted{}}) == True{} : Bool} & {FAd.put_lv(Ad.Lv{3n, Ad.Bg{}, Ad.Preempted{}}, "") == "3,1,3," : String}

law adw_lvs_example:
  {Bool.and(LawsBase.wire_fits(List.length(&2, Ad.Lv, [Ad.Lv{0n, Ad.Ia{}, Ad.Queued{}}, Ad.Lv{1n, Ad.Bg{}, Ad.Ended{}}])), adw_lvs_fit([Ad.Lv{0n, Ad.Ia{}, Ad.Queued{}}, Ad.Lv{1n, Ad.Bg{}, Ad.Ended{}}])) == True{} : Bool} & {Wr.put_list(~Ad.Lv, ~FAd.put_lv, [Ad.Lv{0n, Ad.Ia{}, Ad.Queued{}}, Ad.Lv{1n, Ad.Bg{}, Ad.Ended{}}], "") == "2,0,0,0,1,1,4," : String}

law adw_live_example:
  {adw_live_fits(Ad.Live{Ad.Cap{0n}, 1n, [Ad.Lv{1n, Ad.Ia{}, Ad.Granted{}}], 2n}) == True{} : Bool} & {FAd.put_live(Ad.Live{Ad.Cap{0n}, 1n, [Ad.Lv{1n, Ad.Ia{}, Ad.Granted{}}], 2n}, "") == "1,0,1,1,1,0,1,2," : String}

law adw_op_example:
  {adw_op_fits(Ad.Limit{Ad.Cap{2n}, 3n}) == True{} : Bool} & {FAd.put_op(Ad.Admit{Ad.Bg{}}, FAd.put_op(Ad.Collect{5n}, FAd.put_op(Ad.Release{6n}, FAd.put_op(Ad.Depart{7n}, FAd.put_op(Ad.Limit{Ad.Cap{2n}, 3n}, ""))))) == "0,1,1,5,2,6,3,7,4,1,2,3," : String}

law adw_open_example:
  {Bool.and(adw_lim_fits(Ad.Unl{}), LawsBase.wire_fits(3n)) == True{} : Bool} & {FAd.open("0,3,") == (FAd.Running{Ad.Live{Ad.Unl{}, 3n, Nil{}, 0n}}, "0,3,0,0,") : FAd.St & String}

law adw_malformed_example:
  {FAd.get_open("2,0,") == Wr.Bad{} : Wr.Dec<+Sigma<Ad.Lim, x => Nat>>} & {FAd.get_op("5,") == Wr.Bad{} : Wr.Dec<Ad.Op>}

def adw_spell_cls(c: Ad.Cls, rest: String) -> String:
  match c:
    case Ad.Ia{}:
      Wr.put_nat(0n, rest)
    case Ad.Bg{}:
      Wr.put_nat(1n, rest)

def adw_spell_sts(s: Ad.Sts, rest: String) -> String:
  match s:
    case Ad.Queued{}:
      Wr.put_nat(0n, rest)
    case Ad.Granted{}:
      Wr.put_nat(1n, rest)
    case Ad.Held{}:
      Wr.put_nat(2n, rest)
    case Ad.Preempted{}:
      Wr.put_nat(3n, rest)
    case Ad.Ended{}:
      Wr.put_nat(4n, rest)

def adw_spell_lim(l: Ad.Lim, rest: String) -> String:
  match l:
    case Ad.Unl{}:
      Wr.put_nat(0n, rest)
    case Ad.Cap{p}:
      Wr.put_nat(1n, Wr.put_nat(p, rest))

def adw_spell_lv(t: Ad.Lv, rest: String) -> String:
  match t:
    case Ad.Lv{k, c, s}:
      Wr.put_nat(k, adw_spell_cls(c, adw_spell_sts(s, rest)))

def adw_spell_lvs.items(ts: List<&2, Ad.Lv>, rest: String) -> String:
  match ts:
    case Nil{}:
      rest
    case Con{t, u}:
      adw_spell_lv(t, adw_spell_lvs.items(u, rest))

def adw_spell_lvs(+ts: List<&2, Ad.Lv>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Ad.Lv, ts), adw_spell_lvs.items(ts, rest))

def adw_spell_live(x: Ad.Live, rest: String) -> String:
  match x:
    case Ad.Live{l, q, ts, n}:
      adw_spell_lim(l, Wr.put_nat(q, adw_spell_lvs(ts, Wr.put_nat(n, rest))))

def adw_spell_op(o: Ad.Op, rest: String) -> String:
  match o:
    case Ad.Admit{c}:
      Wr.put_nat(0n, adw_spell_cls(c, rest))
    case Ad.Collect{k}:
      Wr.put_nat(1n, Wr.put_nat(k, rest))
    case Ad.Release{k}:
      Wr.put_nat(2n, Wr.put_nat(k, rest))
    case Ad.Depart{k}:
      Wr.put_nat(3n, Wr.put_nat(k, rest))
    case Ad.Limit{l, q}:
      Wr.put_nat(4n, adw_spell_lim(l, Wr.put_nat(q, rest)))

def adw_spell_open(l: Ad.Lim, q: Nat, rest: String) -> String:
  adw_spell_lim(l, Wr.put_nat(q, rest))

def adw_reply(a: FAd.St & String) -> String:
  match a:
    case (st, r):
      r

def adw_state(a: FAd.St & String) -> FAd.St:
  match a:
    case (st, r):
      st

def adw_feed(ins: List<&2, String>, +st: FAd.St) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case Con{+i, rest}:
      adw_reply(FAd.step(st, i)) <> adw_feed(rest, adw_state(FAd.step(st, i)))

law adw_open_answers_spelled:
  for +l: Ad.Lim
  for +q: Nat
  for fits: {Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q)) == True{} : Bool}
  {FAd.open(adw_spell_open(l, q, "")) == (FAd.Running{Ad.Live{l, q, Nil{}, 0n}}, adw_spell_live(Ad.Live{l, q, Nil{}, 0n}, "")) : FAd.St & String}

law adw_open_left_over_spelled:
  for +l: Ad.Lim
  for +q: Nat
  for fits: {Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q)) == True{} : Bool}
  for +c: Char
  for +t: String
  {FAd.open(adw_spell_open(l, q, SCon{c, t})) == (FAd.Shut{}, Wr.err("admission: input left over")) : FAd.St & String}

law adw_open_unknown_lim:
  for +n: Nat
  for +rest: String
  {FAd.open(Wr.put_nat(2n+n, rest)) == (FAd.Shut{}, Wr.err("admission: malformed open")) : FAd.St & String}

law adw_open_malformed_unless_request:
  for +s: String
  for other: {String.eq(adw_reply(FAd.open(s)), Wr.err("admission: malformed open")) == False{} : Bool}
  exs l: Ad.Lim
  exs q: Nat
  exs rest: String
  {(s, Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q))) == (adw_spell_open(l, q, rest), True{}) : String & Bool}

law adw_open_refused_shut:
  for +s: String
  for err: {LawsBase.wire_opens_err(adw_reply(FAd.open(s))) == True{} : Bool}
  {adw_state(FAd.open(s)) == FAd.Shut{} : FAd.St}

law adw_open_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(adw_reply(FAd.open(s))) == False{} : Bool}
  exs l: Ad.Lim
  exs q: Nat
  {(s, (Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q)), FAd.open(s))) == (adw_spell_open(l, q, ""), (True{}, (FAd.Running{Ad.Live{l, q, Nil{}, 0n}}, adw_spell_live(Ad.Live{l, q, Nil{}, 0n}, "")))) : String & (Bool & (FAd.St & String))}

law adw_step_answers_spelled:
  for +x: Ad.Live
  for +o: Ad.Op
  for fits: {adw_op_fits(o) == True{} : Bool}
  {FAd.step(FAd.Running{x}, adw_spell_op(o, "")) == (FAd.Running{Ad.Live.step(x, o)}, adw_spell_live(Ad.Live.step(x, o), "")) : FAd.St & String}

law adw_step_left_over_spelled:
  for +x: Ad.Live
  for +o: Ad.Op
  for fits: {adw_op_fits(o) == True{} : Bool}
  for +c: Char
  for +t: String
  {FAd.step(FAd.Running{x}, adw_spell_op(o, SCon{c, t})) == (FAd.Running{x}, Wr.err("admission: input left over")) : FAd.St & String}

law adw_step_unknown_op:
  for +x: Ad.Live
  for +n: Nat
  for +rest: String
  {FAd.step(FAd.Running{x}, Wr.put_nat(5n+n, rest)) == (FAd.Running{x}, Wr.err("admission: malformed op")) : FAd.St & String}

law adw_step_malformed_unless_op:
  for +x: Ad.Live
  for +s: String
  for other: {String.eq(adw_reply(FAd.step(FAd.Running{x}, s)), Wr.err("admission: malformed op")) == False{} : Bool}
  exs o: Ad.Op
  exs rest: String
  {(s, adw_op_fits(o)) == (adw_spell_op(o, rest), True{}) : String & Bool}

law adw_step_refused_keeps:
  for +x: Ad.Live
  for +s: String
  for err: {LawsBase.wire_opens_err(adw_reply(FAd.step(FAd.Running{x}, s))) == True{} : Bool}
  {adw_state(FAd.step(FAd.Running{x}, s)) == FAd.Running{x} : FAd.St}

law adw_step_reads_only_ops:
  for +x: Ad.Live
  for +s: String
  for ok: {LawsBase.wire_opens_err(adw_reply(FAd.step(FAd.Running{x}, s))) == False{} : Bool}
  exs o: Ad.Op
  {(s, (adw_op_fits(o), FAd.step(FAd.Running{x}, s))) == (adw_spell_op(o, ""), (True{}, (FAd.Running{Ad.Live.step(x, o)}, adw_spell_live(Ad.Live.step(x, o), "")))) : String & (Bool & (FAd.St & String))}

law adw_stepper_example:
  {(adw_reply(FAd.open("1,0,1,")), adw_feed(["0,1,", "0,0,", "0,0,", "5,", "1,2,x", "4,2,0,", "0,2,", "2,1,", "1,2,", "4,0,0,"], adw_state(FAd.open("1,0,1,")))) == ("1,0,1,0,0,", ["1,0,1,1,0,1,2,1,", "1,0,1,2,0,1,3,1,0,2,2,", "1,0,1,3,0,1,3,1,0,2,2,0,0,3,", Wr.err("admission: malformed op"), Wr.err("admission: input left over"), Wr.err("admission: malformed op"), Wr.err("admission: malformed op"), "1,0,1,2,0,1,3,2,0,1,3,", "1,0,1,2,0,1,3,2,0,2,3,", "0,0,2,0,1,3,2,0,2,3,"]) : String & List<&2, String>} & {[adw_reply(FAd.open("2,0,")), adw_reply(FAd.open("0,3,x")), adw_reply(FAd.open("1,")), adw_reply(FAd.step(adw_state(FAd.open("0,3,x")), "0,0,"))] == [Wr.err("admission: malformed open"), Wr.err("admission: input left over"), Wr.err("admission: malformed open"), Wr.err("admission: the open was refused")] : List<&2, String>}
