import Base
import ../bend/director.bend as Dr
import ../bend/ffi_director.bend as FDr
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law dir_stack_bounded:
  for +s: List<&2, Dr.Layer>
  for vs: List<&2, Dr.Verdict>
  for +cap: Nat
  for fits: {Nat.is_le(List.length(&2, Dr.Layer, s), cap) == True{} : Bool}
  {Nat.is_le(List.length(&2, Dr.Layer, Dr.Dec.stack(Dr.decide(s, vs, cap))), cap) == True{} : Bool}

law dir_loop_stack_bounded:
  for vss: List<&2, List<&2, Dr.Verdict>>
  for +cap: Nat
  for +l: Dr.Loop
  for fits: {Nat.is_le(List.length(&2, Dr.Layer, Dr.Loop.stack(l)), cap) == True{} : Bool}
  {Nat.is_le(List.length(&2, Dr.Layer, Dr.Loop.stack(Dr.run(vss, cap, l))), cap) == True{} : Bool}

def dir_stops(o: Dr.Out) -> Bool:
  match o:
    case Dr.Cont{}:
      False{}
    case Dr.Hand{}:
      True{}
    case Dr.Failed{}:
      True{}

def dir_stopped(l: Dr.Loop) -> Bool:
  match l:
    case Dr.Loop{n, s, e}:
      match e:
        case None{}:
          False{}
        case Some{o}:
          dir_stops(o)

def dir_running(l: Dr.Loop) -> Bool:
  match l:
    case Dr.Loop{n, s, e}:
      match e:
        case None{}:
          True{}
        case Some{o}:
          False{}

law dir_loop_ends:
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +vss: List<&2, List<&2, Dr.Verdict>>
  for +cap: Nat
  for long: {List.length(&2, List<&2, Dr.Verdict>, vss) == 1n+n : Nat}
  {dir_stopped(Dr.run(vss, cap, Dr.Loop{n, s, None{}})) == True{} : Bool}

law dir_ended_stays_any_outcome:
  for +cap: Nat
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +o: Dr.Out
  for vs: List<&2, Dr.Verdict>
  {Dr.tick(cap, Dr.Loop{n, s, Some{o}}, vs) == Dr.Loop{n, s, Some{o}} : Dr.Loop}

law dir_resume_restores:
  for +s: List<&2, Dr.Layer>
  {Dr.decode(Dr.encode(s)) == s : List<&2, Dr.Layer>}

def dir_passes(v: Dr.Verdict) -> Bool:
  match v:
    case Dr.Defer{}:
      True{}
    case Dr.Again{}:
      False{}
    case Dr.Yield{}:
      False{}
    case Dr.Stack{p}:
      False{}
    case Dr.Unstack{}:
      True{}
    case Dr.Abort{}:
      False{}
    case Dr.Lead{}:
      False{}

def dir_all_pass(vs: List<&2, Dr.Verdict>) -> Bool:
  match vs:
    case Nil{}:
      True{}
    case v <> rest:
      Bool.and(dir_passes(v), dir_all_pass(rest))

def dir_stayers(a: List<&2, Dr.Layer>, va: List<&2, Dr.Verdict>) -> List<&2, Dr.Layer>:
  match a:
    case Nil{}:
      Nil{}
    case l <> t:
      match va:
        case Nil{}:
          l <> t
        case v <> vt:
          match v:
            case Dr.Defer{}:
              l <> dir_stayers(t, vt)
            case Dr.Again{}:
              l <> dir_stayers(t, vt)
            case Dr.Yield{}:
              l <> dir_stayers(t, vt)
            case Dr.Stack{p}:
              l <> dir_stayers(t, vt)
            case Dr.Unstack{}:
              dir_stayers(t, vt)
            case Dr.Abort{}:
              l <> dir_stayers(t, vt)
            case Dr.Lead{}:
              l <> dir_stayers(t, vt)

def dir_asks_a_step(v: Dr.Verdict) -> Bool:
  match v:
    case Dr.Defer{}:
      False{}
    case Dr.Again{}:
      True{}
    case Dr.Yield{}:
      False{}
    case Dr.Stack{p}:
      True{}
    case Dr.Unstack{}:
      False{}
    case Dr.Abort{}:
      False{}
    case Dr.Lead{}:
      False{}

law dir_step_undecided:
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, s), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{n, s, None{}}, List.append(&2, Dr.Verdict, va, vr)) == Dr.Loop{n, dir_stayers(s, va), Some{Dr.Hand{}}} : Dr.Loop}

law dir_step_no_verdict_defers:
  for +cap: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  {Dr.tick(cap, l, vs) == Dr.tick(cap, l, List.append(&2, Dr.Verdict, vs, [Dr.Defer{}])) : Dr.Loop}

law dir_step_yield:
  for +n: Nat
  for +a: List<&2, Dr.Layer>
  for +d: Dr.Layer
  for +b: List<&2, Dr.Layer>
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{n, List.append(&2, Dr.Layer, a, d <> b), None{}}, List.append(&2, Dr.Verdict, va, Dr.Yield{} <> vr)) == Dr.Loop{n, List.append(&2, Dr.Layer, dir_stayers(a, va), d <> b), Some{Dr.Hand{}}} : Dr.Loop}

law dir_step_abort:
  for +n: Nat
  for +a: List<&2, Dr.Layer>
  for +d: Dr.Layer
  for +b: List<&2, Dr.Layer>
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{n, List.append(&2, Dr.Layer, a, d <> b), None{}}, List.append(&2, Dr.Verdict, va, Dr.Abort{} <> vr)) == Dr.Loop{n, List.append(&2, Dr.Layer, dir_stayers(a, va), d <> b), Some{Dr.Failed{}}} : Dr.Loop}

law dir_step_spent:
  for +n: Nat
  for +a: List<&2, Dr.Layer>
  for +k: Nat
  for +b: List<&2, Dr.Layer>
  for +va: List<&2, Dr.Verdict>
  for +v: Dr.Verdict
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  for asks: {dir_asks_a_step(v) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{n, List.append(&2, Dr.Layer, a, Dr.Layer{k, 0n} <> b), None{}}, List.append(&2, Dr.Verdict, va, v <> vr)) == Dr.Loop{n, List.append(&2, Dr.Layer, dir_stayers(a, va), Dr.Layer{k, 0n} <> b), Some{Dr.Hand{}}} : Dr.Loop}

law dir_step_again:
  for +m: Nat
  for +a: List<&2, Dr.Layer>
  for +k: Nat
  for +c: Nat
  for +b: List<&2, Dr.Layer>
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{1n+m, List.append(&2, Dr.Layer, a, Dr.Layer{k, 1n+c} <> b), None{}}, List.append(&2, Dr.Verdict, va, Dr.Again{} <> vr)) == Dr.Loop{m, List.append(&2, Dr.Layer, dir_stayers(a, va), Dr.Layer{k, c} <> b), None{}} : Dr.Loop}

law dir_step_push:
  for +m: Nat
  for +a: List<&2, Dr.Layer>
  for +k: Nat
  for +c: Nat
  for +b: List<&2, Dr.Layer>
  for +p: Dr.Layer
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  for room: {Nat.is_lt(List.length(&2, Dr.Layer, List.append(&2, Dr.Layer, a, Dr.Layer{k, 1n+c} <> b)), cap) == True{} : Bool}
  {Dr.tick(cap, Dr.Loop{1n+m, List.append(&2, Dr.Layer, a, Dr.Layer{k, 1n+c} <> b), None{}}, List.append(&2, Dr.Verdict, va, Dr.Stack{p} <> vr)) == Dr.Loop{m, List.append(&2, Dr.Layer, dir_stayers(a, va), p <> Dr.Layer{k, c} <> b), None{}} : Dr.Loop}

law dir_step_push_full:
  for +n: Nat
  for +a: List<&2, Dr.Layer>
  for +k: Nat
  for +c: Nat
  for +b: List<&2, Dr.Layer>
  for +p: Dr.Layer
  for +va: List<&2, Dr.Verdict>
  for +vr: List<&2, Dr.Verdict>
  for +cap: Nat
  for one: {Nat.is_eq(List.length(&2, Dr.Layer, a), List.length(&2, Dr.Verdict, va)) == True{} : Bool}
  for pass: {dir_all_pass(va) == True{} : Bool}
  for full: {Nat.is_lt(List.length(&2, Dr.Layer, List.append(&2, Dr.Layer, a, Dr.Layer{k, 1n+c} <> b)), cap) == False{} : Bool}
  {Dr.tick(cap, Dr.Loop{n, List.append(&2, Dr.Layer, a, Dr.Layer{k, 1n+c} <> b), None{}}, List.append(&2, Dr.Verdict, va, Dr.Stack{p} <> vr)) == Dr.Loop{n, List.append(&2, Dr.Layer, dir_stayers(a, va), Dr.Layer{k, c} <> b), Some{Dr.Failed{}}} : Dr.Loop}

def dir_lead_as(v: Dr.Verdict, +w: Dr.Verdict) -> Dr.Verdict:
  match v:
    case Dr.Defer{}:
      Dr.Defer{}
    case Dr.Again{}:
      Dr.Again{}
    case Dr.Yield{}:
      Dr.Yield{}
    case Dr.Stack{l}:
      Dr.Stack{l}
    case Dr.Unstack{}:
      Dr.Unstack{}
    case Dr.Abort{}:
      Dr.Abort{}
    case Dr.Lead{}:
      w

def dir_leads(vs: List<&2, Dr.Verdict>, +w: Dr.Verdict) -> List<&2, Dr.Verdict>:
  match vs:
    case Nil{}:
      Nil{}
    case v <> rest:
      dir_lead_as(v, w) <> dir_leads(rest, w)

law dir_lead_leaves_with_the_continuation:
  for +cap: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for on: {dir_running(Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{}))) == True{} : Bool}
  {Dr.tick(cap, l, vs) == Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{})) : Dr.Loop}

law dir_lead_stays_when_the_loop_ends:
  for +cap: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for ends: {dir_running(Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{}))) == False{} : Bool}
  {Dr.tick(cap, l, vs) == Dr.tick(cap, l, dir_leads(vs, Dr.Defer{})) : Dr.Loop}

law dir_lead_goes_example:
  {Dr.tick(4n, Dr.Loop{3n, [Dr.Layer{2n, 0n}, Dr.Layer{0n, 5n}], None{}}, [Dr.Lead{}, Dr.Again{}]) == Dr.Loop{2n, [Dr.Layer{0n, 4n}], None{}} : Dr.Loop}

law dir_lead_stays_example:
  {Dr.tick(4n, Dr.Loop{3n, [Dr.Layer{2n, 0n}, Dr.Layer{0n, 5n}], None{}}, [Dr.Lead{}, Dr.Yield{}]) == Dr.Loop{3n, [Dr.Layer{2n, 0n}, Dr.Layer{0n, 5n}], Some{Dr.Hand{}}} : Dr.Loop}

law dir_step_out_of_steps:
  for +cap: Nat
  for +s: List<&2, Dr.Layer>
  for +vs: List<&2, Dr.Verdict>
  for +t: List<&2, Dr.Layer>
  for on: {Dr.tick(cap, Dr.Loop{1n, s, None{}}, dir_leads(vs, Dr.Defer{})) == Dr.Loop{0n, t, None{}} : Dr.Loop}
  {Dr.tick(cap, Dr.Loop{0n, s, None{}}, vs) == Dr.Loop{0n, t, Some{Dr.Hand{}}} : Dr.Loop}

law dir_run_step_by_step:
  for +xs: List<&2, List<&2, Dr.Verdict>>
  for +vs: List<&2, Dr.Verdict>
  for +cap: Nat
  for +l: Dr.Loop
  {(Dr.run(Nil{}, cap, l), Dr.run(List.append(&2, List<&2, Dr.Verdict>, xs, [vs]), cap, l)) == (l, Dr.tick(cap, Dr.run(xs, cap, l), vs)) : Dr.Loop & Dr.Loop}

def dir_layer_fits(l: Dr.Layer) -> Bool:
  match l:
    case Dr.Layer{k, b}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(b))

def dir_layers_fit(xs: List<&2, Dr.Layer>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(dir_layer_fits(x), dir_layers_fit(t))

def dir_verdict_fits(v: Dr.Verdict) -> Bool:
  match v:
    case Dr.Defer{}:
      True{}
    case Dr.Again{}:
      True{}
    case Dr.Yield{}:
      True{}
    case Dr.Stack{l}:
      dir_layer_fits(l)
    case Dr.Unstack{}:
      True{}
    case Dr.Abort{}:
      True{}
    case Dr.Lead{}:
      True{}

def dir_verdicts_fit(xs: List<&2, Dr.Verdict>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(dir_verdict_fits(x), dir_verdicts_fit(t))

def dir_loop_fits(l: Dr.Loop) -> Bool:
  match l:
    case Dr.Loop{n, +s, e}:
      Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(List.length(&2, Dr.Layer, s)), dir_layers_fit(s)))

def dir_req_fits(q: FDr.Req) -> Bool:
  match q:
    case FDr.Req{c, l, +vs}:
      Bool.and(LawsBase.wire_fits(c), Bool.and(dir_loop_fits(l), Bool.and(LawsBase.wire_fits(List.length(&2, Dr.Verdict, vs)), dir_verdicts_fit(vs))))

law dir_ffi_round_trip:
  for +q: FDr.Req
  for +rest: String
  for h: {dir_req_fits(q) == True{} : Bool}
  {FDr.get_req(FDr.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FDr.Req>}

law dir_ffi_is_tick:
  for +c: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for h: {dir_req_fits(FDr.Req{c, l, vs}) == True{} : Bool}
  {FDr.ffi(FDr.put_req(FDr.Req{c, l, vs}, "")) == FDr.put_loop(Dr.tick(c, l, vs), "") : String}

law dir_req_fits_example:
  {dir_req_fits(FDr.Req{4n, Dr.Loop{3n, [Dr.Layer{0n, 5n}], Some{Dr.Hand{}}}, [Dr.Stack{Dr.Layer{1n, 1n}}, Dr.Lead{}]}) == True{} : Bool}

def dir_spell_layer(l: Dr.Layer, rest: String) -> String:
  match l:
    case Dr.Layer{k, b}:
      Wr.put_nat(k, Wr.put_nat(b, rest))

def dir_spell_layers.items(xs: List<&2, Dr.Layer>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      dir_spell_layer(x, dir_spell_layers.items(t, rest))

def dir_spell_layers(+xs: List<&2, Dr.Layer>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Dr.Layer, xs), dir_spell_layers.items(xs, rest))

def dir_spell_verdict(v: Dr.Verdict, rest: String) -> String:
  match v:
    case Dr.Defer{}:
      Wr.put_nat(0n, rest)
    case Dr.Again{}:
      Wr.put_nat(1n, rest)
    case Dr.Yield{}:
      Wr.put_nat(2n, rest)
    case Dr.Stack{l}:
      Wr.put_nat(3n, dir_spell_layer(l, rest))
    case Dr.Unstack{}:
      Wr.put_nat(4n, rest)
    case Dr.Abort{}:
      Wr.put_nat(5n, rest)
    case Dr.Lead{}:
      Wr.put_nat(6n, rest)

def dir_spell_verdicts.items(xs: List<&2, Dr.Verdict>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      dir_spell_verdict(x, dir_spell_verdicts.items(t, rest))

def dir_spell_verdicts(+xs: List<&2, Dr.Verdict>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Dr.Verdict, xs), dir_spell_verdicts.items(xs, rest))

def dir_spell_out(o: Dr.Out, rest: String) -> String:
  match o:
    case Dr.Cont{}:
      Wr.put_nat(0n, rest)
    case Dr.Hand{}:
      Wr.put_nat(1n, rest)
    case Dr.Failed{}:
      Wr.put_nat(2n, rest)

def dir_spell_end(m: Maybe<&2, Dr.Out>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{o}:
      Wr.put_nat(1n, dir_spell_out(o, rest))

def dir_spell_loop(l: Dr.Loop, rest: String) -> String:
  match l:
    case Dr.Loop{n, s, e}:
      Wr.put_nat(n, dir_spell_layers(s, dir_spell_end(e, rest)))

def dir_spell_req(q: FDr.Req, rest: String) -> String:
  match q:
    case FDr.Req{c, l, vs}:
      Wr.put_nat(c, dir_spell_loop(l, dir_spell_verdicts(vs, rest)))

def dir_spell_answer(q: FDr.Req) -> String:
  match q:
    case FDr.Req{c, l, vs}:
      dir_spell_loop(Dr.tick(c, l, vs), "")

law dir_ffi_answers_spelled:
  for +q: FDr.Req
  for fits: {dir_req_fits(q) == True{} : Bool}
  {FDr.ffi(dir_spell_req(q, "")) == dir_spell_answer(q) : String}

law dir_ffi_ended_stays_any_outcome:
  for +c: Nat
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +o: Dr.Out
  for +vs: List<&2, Dr.Verdict>
  for fits: {dir_req_fits(FDr.Req{c, Dr.Loop{n, s, Some{o}}, vs}) == True{} : Bool}
  {FDr.ffi(dir_spell_req(FDr.Req{c, Dr.Loop{n, s, Some{o}}, vs}, "")) == dir_spell_loop(Dr.Loop{n, s, Some{o}}, "") : String}

law dir_ffi_left_over_spelled:
  for +q: FDr.Req
  for fits: {dir_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FDr.ffi(dir_spell_req(q, SCon{c, t})) == Wr.err("director: input left over") : String}

law dir_ffi_unknown_verdict:
  for +c: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for +m: Nat
  for fits: {Bool.and(Bool.and(LawsBase.wire_fits(c), dir_loop_fits(l)), Bool.and(LawsBase.wire_fits(Nat.add(List.length(&2, Dr.Verdict, vs), 1n+m)), dir_verdicts_fit(vs))) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FDr.ffi(Wr.put_nat(c, dir_spell_loop(l, Wr.put_nat(Nat.add(List.length(&2, Dr.Verdict, vs), 1n+m), dir_spell_verdicts.items(vs, Wr.put_nat(7n+n, rest)))))) == Wr.err("director: malformed request") : String}

law dir_ffi_unknown_end:
  for +c: Nat
  for +left: Nat
  for +s: List<&2, Dr.Layer>
  for fits: {Bool.and(LawsBase.wire_fits(c), dir_loop_fits(Dr.Loop{left, s, None{}})) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FDr.ffi(Wr.put_nat(c, Wr.put_nat(left, dir_spell_layers(s, Wr.put_nat(2n+n, rest))))) == Wr.err("director: malformed request") : String}

law dir_ffi_unknown_out:
  for +c: Nat
  for +left: Nat
  for +s: List<&2, Dr.Layer>
  for fits: {Bool.and(LawsBase.wire_fits(c), dir_loop_fits(Dr.Loop{left, s, None{}})) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FDr.ffi(Wr.put_nat(c, Wr.put_nat(left, dir_spell_layers(s, Wr.put_nat(1n, Wr.put_nat(3n+n, rest)))))) == Wr.err("director: malformed request") : String}

law dir_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FDr.ffi(s)) == False{} : Bool}
  exs q: FDr.Req
  {(s, (dir_req_fits(q), FDr.ffi(s))) == (dir_spell_req(q, ""), (True{}, dir_spell_answer(q))) : String & (Bool & String)}

law dir_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FDr.ffi(s), Wr.err("director: malformed request")) == False{} : Bool}
  exs q: FDr.Req
  exs rest: String
  {(s, dir_req_fits(q)) == (dir_spell_req(q, rest), True{}) : String & Bool}

law dir_ffi_tags_example:
  {[FDr.ffi("4,3,2,1,0,0,5,0,2,6,1,"), FDr.ffi("4,3,2,1,0,0,5,0,2,6,2,"), FDr.ffi("1,3,1,0,5,0,1,3,1,1,"), FDr.ffi("4,3,0,1,2,1,1,"), FDr.ffi("4,3,0,0,1,7,"), FDr.ffi("4,3,0,2,0,"), FDr.ffi("4,3,0,1,3,0,"), FDr.ffi("4,3,0,0,0,x")] == ["2,1,0,4,0,", "3,2,1,0,0,5,1,1,", "3,1,0,4,1,2,", "3,0,1,2,", Wr.err("director: malformed request"), Wr.err("director: malformed request"), Wr.err("director: malformed request"), Wr.err("director: input left over")] : List<&2, String>}

law dir_end_is_final:
  for +cap: Nat
  for +l: Dr.Loop
  for done: {Dr.ended(l) == True{} : Bool}
  for vs: List<&2, Dr.Verdict>
  {Dr.tick(cap, l, vs) == l : Dr.Loop}

law dir_tick_out_of_steps:
  for +cap: Nat
  for +s: List<&2, Dr.Layer>
  for +vs: List<&2, Dr.Verdict>
  for go: {Dr.Dec.out(Dr.decide(s, vs, cap)) == Dr.Cont{} : Dr.Out}
  {Dr.tick(cap, Dr.Loop{0n, s, None{}}, vs) == Dr.Loop{0n, Dr.Dec.stack(Dr.decide.as(s, vs, cap, True{})), Some{Dr.Hand{}}} : Dr.Loop}

law dir_tick_hands_back:
  for +cap: Nat
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +vs: List<&2, Dr.Verdict>
  for h: {Dr.Dec.out(Dr.decide(s, vs, cap)) == Dr.Hand{} : Dr.Out}
  {Dr.tick(cap, Dr.Loop{n, s, None{}}, vs) == Dr.Loop{n, Dr.Dec.stack(Dr.decide.as(s, vs, cap, True{})), Some{Dr.Hand{}}} : Dr.Loop}

law dir_tick_fails:
  for +cap: Nat
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +vs: List<&2, Dr.Verdict>
  for f: {Dr.Dec.out(Dr.decide(s, vs, cap)) == Dr.Failed{} : Dr.Out}
  {Dr.tick(cap, Dr.Loop{n, s, None{}}, vs) == Dr.Loop{n, Dr.Dec.stack(Dr.decide.as(s, vs, cap, True{})), Some{Dr.Failed{}}} : Dr.Loop}

law dir_loop_ends_orig:
  for +n: Nat
  for +s: List<&2, Dr.Layer>
  for +vss: List<&2, List<&2, Dr.Verdict>>
  for +cap: Nat
  for long: {List.length(&2, List<&2, Dr.Verdict>, vss) == 1n+n : Nat}
  {Dr.ended(Dr.run(vss, cap, Dr.Loop{n, s, None{}})) == True{} : Bool}

law dir_lead_leaves_with_the_continuation_orig:
  for +cap: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for on: {Dr.ended(Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{}))) == False{} : Bool}
  {Dr.tick(cap, l, vs) == Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{})) : Dr.Loop}

law dir_lead_stays_when_the_loop_ends_orig:
  for +cap: Nat
  for +l: Dr.Loop
  for +vs: List<&2, Dr.Verdict>
  for ends: {Dr.ended(Dr.tick(cap, l, dir_leads(vs, Dr.Unstack{}))) == True{} : Bool}
  {Dr.tick(cap, l, vs) == Dr.tick(cap, l, dir_leads(vs, Dr.Defer{})) : Dr.Loop}
