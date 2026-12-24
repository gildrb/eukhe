import Base
import ../bend/ffi_supervise.bend as FS
import ../bend/supervise.bend as Su
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law restart_gives_up:
  for +c: Su.Cfg
  for +pre: List<&2, Nat>
  for +g: Nat
  for +gs: List<&2, Nat>
  for many: {List.length(&2, Nat, gs) == Su.Cfg.k(c) : Nat}
  for fast: {Nat.is_lt(Su.span(gs), Su.Cfg.w(c)) == True{} : Bool}
  {Su.gives_up(Su.verdict(c, Su.failures(c, List.append(&2, Nat, pre, g <> gs)))) == True{} : Bool}

def restart_new_ages(+c: Su.Cfg, +a: List<&2, Nat>, +g: Nat) -> List<&2, Nat>:
  Su.St.ages(Su.Decision.st(Su.decide(c, Su.St{a, List.length(&2, Nat, a)}, g)))

law restart_window_empty:
  for +c: Su.Cfg
  for +g: Nat
  {restart_new_ages(c, Nil{}, g) == [0n] : List<&2, Nat>}

law restart_window_inside:
  for +c: Su.Cfg
  for +a: Nat
  for +g: Nat
  for inside: {Nat.is_lt(Nat.add(g, a), Su.Cfg.w(c)) == True{} : Bool}
  {restart_new_ages(c, [a], g) == [0n, Nat.add(g, a)] : List<&2, Nat>}

law restart_window_outside:
  for +c: Su.Cfg
  for +a: Nat
  for +g: Nat
  for outside: {Nat.is_lt(Nat.add(g, a), Su.Cfg.w(c)) == False{} : Bool}
  {restart_new_ages(c, [a], g) == [0n] : List<&2, Nat>}

law restart_window_append:
  for +c: Su.Cfg
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for +g: Nat
  for +p: List<&2, Nat>
  for +q: List<&2, Nat>
  for hp: {restart_new_ages(c, xs, g) == 0n <> p : List<&2, Nat>}
  for hq: {restart_new_ages(c, ys, g) == 0n <> q : List<&2, Nat>}
  {restart_new_ages(c, List.append(&2, Nat, xs, ys), g) == 0n <> List.append(&2, Nat, p, q) : List<&2, Nat>}

law restart_counts_ages:
  for +c: Su.Cfg
  for +s: Su.St
  for +g: Nat
  {Su.St.n(Su.Decision.st(Su.decide(c, s, g))) == List.length(&2, Nat, Su.St.ages(Su.Decision.st(Su.decide(c, s, g)))) : Nat}

law restart_decide_ignores_count:
  for +c: Su.Cfg
  for +a: List<&2, Nat>
  for +n: Nat
  for +m: Nat
  for +g: Nat
  {Su.decide(c, Su.St{a, n}, g) == Su.decide(c, Su.St{a, m}, g) : Su.Decision}

def restart_pow2(e: Nat) -> Nat:
  match e:
    case 0n:
      1n
    case 1n+p:
      Nat.mul(2n, restart_pow2(p))

def restart_verdict_put(over: Bool, +c: Su.Cfg, +n: Nat) -> Su.Verdict:
  match over:
    case True{}:
      Su.GiveUp{n}
    case False{}:
      match c:
        case Su.Cfg{k, w, b, m}:
          Su.Relaunch{n, Nat.min(Nat.mul(restart_pow2(Nat.min(Nat.sub(n, 1n), 7n)), b), m)}

law restart_decide_verdict:
  for +c: Su.Cfg
  for +s: Su.St
  for +g: Nat
  {Su.Decision.verdict(Su.decide(c, s, g)) == restart_verdict_put(Nat.is_lt(Su.Cfg.k(c), Su.St.n(Su.Decision.st(Su.decide(c, s, g)))), c, Su.St.n(Su.Decision.st(Su.decide(c, s, g)))) : Su.Verdict}

def restart_sum(gs: List<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case g <> rest:
      Nat.add(g, restart_sum(rest))

def restart_inside.put(b: Bool, r: Nat) -> Nat:
  match b:
    case True{}:
      1n+r
    case False{}:
      r

def restart_inside(+w: Nat, gs: List<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case +g <> +rest:
      restart_inside.put(Nat.is_lt(restart_sum(g <> rest), w), restart_inside(w, rest))

def restart_recent(+w: Nat, gs: List<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case g <> rest:
      1n+restart_inside(w, rest)

law restart_failures_recent:
  for +c: Su.Cfg
  for +gs: List<&2, Nat>
  {Su.failures(c, gs) == restart_recent(Su.Cfg.w(c), gs) : Nat}

law restart_span_exact:
  for +gs: List<&2, Nat>
  {Su.span(gs) == restart_sum(gs) : Nat}

law restart_wire_req:
  for +k: Nat
  for hk: {LawsBase.wire_fits(k) == True{} : Bool}
  for +w: Nat
  for hw: {LawsBase.wire_fits(w) == True{} : Bool}
  for +b: Nat
  for hb: {LawsBase.wire_fits(b) == True{} : Bool}
  for +m: Nat
  for hm: {LawsBase.wire_fits(m) == True{} : Bool}
  for +ages: List<&2, Nat>
  for hs: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ages)), LawsBase.wire_nats_fit(ages)) == True{} : Bool}
  for +g: Nat
  for hg: {LawsBase.wire_fits(g) == True{} : Bool}
  for rest: String
  {FS.get_req(FS.put_req(FS.Req{Su.Cfg{k, w, b, m}, ages, g}, rest)) == Wr.Got{FS.Req{Su.Cfg{k, w, b, m}, ages, g}, rest} : Wr.Dec<FS.Req>}

law restart_wire_reply_relaunch:
  for +ages: List<&2, Nat>
  for hs: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ages)), LawsBase.wire_nats_fit(ages)) == True{} : Bool}
  for +f: Nat
  for hf: {LawsBase.wire_fits(f) == True{} : Bool}
  for +p: Nat
  for hp: {LawsBase.wire_fits(p) == True{} : Bool}
  for rest: String
  {FS.get_reply(FS.put_reply(FS.Reply{ages, Su.Relaunch{f, p}}, rest)) == Wr.Got{FS.Reply{ages, Su.Relaunch{f, p}}, rest} : Wr.Dec<FS.Reply>}

law restart_wire_reply_give_up:
  for +ages: List<&2, Nat>
  for hs: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ages)), LawsBase.wire_nats_fit(ages)) == True{} : Bool}
  for +f: Nat
  for hf: {LawsBase.wire_fits(f) == True{} : Bool}
  for rest: String
  {FS.get_reply(FS.put_reply(FS.Reply{ages, Su.GiveUp{f}}, rest)) == Wr.Got{FS.Reply{ages, Su.GiveUp{f}}, rest} : Wr.Dec<FS.Reply>}

def rs_spell_cfg(c: Su.Cfg, rest: String) -> String:
  match c:
    case Su.Cfg{k, w, b, m}:
      Wr.put_nat(k, Wr.put_nat(w, Wr.put_nat(b, Wr.put_nat(m, rest))))

def rs_spell_req(q: FS.Req, rest: String) -> String:
  match q:
    case FS.Req{c, a, g}:
      rs_spell_cfg(c, LawsBase.wire_spell_nats(a, Wr.put_nat(g, rest)))

def rs_cfg_fits(c: Su.Cfg) -> Bool:
  match c:
    case Su.Cfg{k, w, b, m}:
      Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(w), Bool.and(LawsBase.wire_fits(b), LawsBase.wire_fits(m))))

def rs_req_fits(q: FS.Req) -> Bool:
  match q:
    case FS.Req{c, +a, g}:
      Bool.and(rs_cfg_fits(c), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, a)), LawsBase.wire_nats_fit(a)), LawsBase.wire_fits(g)))

def rs_spell_verdict(v: Su.Verdict, rest: String) -> String:
  match v:
    case Su.Relaunch{f, b}:
      Wr.put_nat(0n, Wr.put_nat(f, Wr.put_nat(b, rest)))
    case Su.GiveUp{f}:
      Wr.put_nat(1n, Wr.put_nat(f, rest))

def rs_spell_decision(d: Su.Decision) -> String:
  match d:
    case Su.Decision{s, v}:
      LawsBase.wire_spell_nats(Su.St.ages(s), rs_spell_verdict(v, ""))

def rs_spell_answer(q: FS.Req) -> String:
  match q:
    case FS.Req{c, +a, g}:
      rs_spell_decision(Su.decide(c, Su.St{a, List.length(&2, Nat, a)}, g))

def rs_malformed() -> String:
  Wr.err("supervise: malformed request")

def rs_left_over() -> String:
  Wr.err("supervise: input left over")

law restart_ffi_answers_spelled:
  for +q: FS.Req
  for fits: {rs_req_fits(q) == True{} : Bool}
  {FS.ffi(rs_spell_req(q, "")) == rs_spell_answer(q) : String}

law restart_ffi_left_over_spelled:
  for +q: FS.Req
  for +more: String
  for fits: {rs_req_fits(q) == True{} : Bool}
  for some: {String.is_empty(more) == False{} : Bool}
  {FS.ffi(rs_spell_req(q, more)) == rs_left_over() : String}

law restart_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FS.ffi(s), rs_malformed()) == False{} : Bool}
  exs q: FS.Req
  exs rest: String
  {(s, rs_req_fits(q)) == (rs_spell_req(q, rest), True{}) : String & Bool}

law restart_ffi_tags_example:
  {[FS.ffi("2,100,10,50,2,5,98,3,"), FS.ffi("1,100,10,50,2,5,98,3,"), FS.ffi("9,100,10,15,2,5,6,1,"), FS.ffi(""), FS.ffi("2,100,10,50,0,"), FS.ffi("2,100,10,50,2,5,3,"), FS.ffi("2,100,10,50,0,3,x")] == ["2,0,8,0,2,20,", "2,0,8,1,2,", "3,0,6,7,0,3,15,", "E supervise: malformed request", "E supervise: malformed request", "E supervise: malformed request", "E supervise: input left over"] : List<&2, String>}

law restart_ffi_pause_example:
  {[FS.ffi("3,10,2,9,1,4,6,"), FS.ffi("3,10,2,9,2,1,2,1,"), FS.ffi("2,10,2,9,2,1,2,1,"), FS.ffi("5,10,4,9,2,1,2,1,"), FS.ffi("3,10,2,9,1,"), FS.ffi("3,10,2,9,0,6,x")] == ["1,0,0,1,2,", "3,0,2,3,0,3,8,", "3,0,2,3,1,3,", "3,0,2,3,0,3,9,", Wr.err("supervise: malformed request"), Wr.err("supervise: input left over")] : List<&2, String>}
