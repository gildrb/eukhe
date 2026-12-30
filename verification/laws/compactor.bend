import Base
import ../bend/compactor.bend as C
import ../bend/ffi_compactor.bend as FC
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../bend/optchat/info.bend as OInfo
import ../bend/optchat/node.bend as ONode
import ../bend/optchat/queue.bend as OQueue
import ../bend/optchat/state.bend as OState

def bytes(t: List<&2, C.W>) -> Nat:
  match t:
    case Nil{}:
      0n
    case c <> rest:
      match c:
        case C.W1{}:
          1n+bytes(rest)
        case C.W2{}:
          2n+bytes(rest)
        case C.W3{}:
          3n+bytes(rest)
        case C.W4{}:
          4n+bytes(rest)

def below(best: Maybe<&2, List<&2, C.W>>, n: Nat) -> Bool:
  match best:
    case None{}:
      True{}
    case Some{a}:
      Nat.is_lt(n, bytes(a))

def asks(ps: List<&2, C.Reply>, +node: Nat, best: Maybe<&2, List<&2, C.W>>) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case r <> rest:
      match r:
        case C.Erred{}:
          False{}
        case C.Says{+ws}:
          Bool.and(Bool.and(Nat.is_lt(node, bytes(ws)), below(best, bytes(ws))), asks(rest, node, Some{ws}))

def last_said(ps: List<&2, C.Reply>, best: Maybe<&2, List<&2, C.W>>) -> Maybe<&2, List<&2, C.W>>:
  match ps:
    case Nil{}:
      best
    case r <> rest:
      match r:
        case C.Erred{}:
          last_said(rest, best)
        case C.Says{ws}:
          last_said(rest, Some{ws})

def or_input(best: Maybe<&2, List<&2, C.W>>, input: List<&2, C.W>) -> List<&2, C.W>:
  match best:
    case None{}:
      input
    case Some{b}:
      b

def fails_next(rs: List<&2, C.Reply>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> rest:
      match r:
        case C.Erred{}:
          True{}
        case C.Says{ws}:
          False{}

def not_shorter(best: Maybe<&2, List<&2, C.W>>, n: Nat) -> Bool:
  match best:
    case None{}:
      False{}
    case Some{a}:
      Nat.is_le(bytes(a), n)

def within(+node: Nat, m: Maybe<&2, List<&2, C.W>>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{t}:
      +n = bytes(t)
      Bool.and(Nat.is_lt(0n, n), Nat.is_le(n, node))

def first_fit.pick(ok: Bool, t: List<&2, C.W>, rec: Maybe<&2, List<&2, C.W>>) -> Maybe<&2, List<&2, C.W>>:
  match ok:
    case True{}:
      Some{t}
    case False{}:
      rec

def first_fit(+node: Nat, rs: List<&2, C.Reply>) -> Maybe<&2, List<&2, C.W>>:
  match rs:
    case Nil{}:
      None{}
    case r <> rest:
      match r:
        case C.Erred{}:
          first_fit(node, rest)
        case C.Says{t}:
          +ws = t
          first_fit.pick(Bool.and(Nat.is_lt(0n, bytes(ws)), Nat.is_le(bytes(ws), node)), ws, first_fit(node, rest))

def FirstIs(want: Maybe<&2, List<&2, C.W>>, got: Maybe<&2, List<&2, C.W>>) -> Type:
  match want:
    case None{}:
      Unit
    case Some{f}:
      {got == Some{f} : Maybe<&2, List<&2, C.W>>}

def said_text(r: C.Reply) -> Maybe<&2, List<&2, C.W>>:
  match r:
    case C.Erred{}:
      None{}
    case C.Says{ws}:
      Some{ws}

def Names(e: C.Fin, said: Maybe<&2, List<&2, C.W>>, best: Maybe<&2, List<&2, C.W>>, input: List<&2, C.W>) -> Type:
  match e:
    case C.Whole{t}:
      {said == Some{t} : Maybe<&2, List<&2, C.W>>}
    case C.CutReply{t}:
      {said == Some{t} : Maybe<&2, List<&2, C.W>>}
    case C.CutBest{t}:
      {best == Some{t} : Maybe<&2, List<&2, C.W>>}
    case C.CutInput{t}:
      {input == t : List<&2, C.W>}
    case C.Errored{}:
      Unit

def NextNames(x: C.Next, said: Maybe<&2, List<&2, C.W>>, best: Maybe<&2, List<&2, C.W>>, input: List<&2, C.W>) -> Type:
  match x:
    case C.Ends{c, e}:
      Names(e, said, best, input)
    case C.Asks{st}:
      Unit

def reply_bytes(r: C.Reply) -> Nat:
  match r:
    case C.Erred{}:
      0n
    case C.Says{ws}:
      bytes(ws)

def failures(os: List<&2, C.Outcome>) -> Nat:
  match os:
    case Nil{}:
      0n
    case o <> rest:
      match o:
        case C.Failed{}:
          1n+failures(rest)
        case C.Built{}:
          failures(rest)
        case C.Disk{}:
          failures(rest)
        case C.Stopped{}:
          failures(rest)

def saved(os: List<&2, C.Outcome>) -> Bool:
  match os:
    case Nil{}:
      False{}
    case o <> rest:
      match o:
        case C.Built{}:
          True{}
        case C.Failed{}:
          saved(rest)
        case C.Disk{}:
          saved(rest)
        case C.Stopped{}:
          saved(rest)

def owed_after(built: Bool, n: Nat, f: Nat) -> C.Pend:
  match built:
    case True{}:
      C.Made{}
    case False{}:
      C.Owed{Nat.sub(n, f)}

def after_all(os: List<&2, C.Outcome>, p: C.Pend) -> C.Pend:
  match p:
    case C.Made{}:
      C.Made{}
    case C.Owed{+n}:
      +os2 = os
      owed_after(Bool.or(saved(os2), Nat.is_lt(n, failures(os2))), n, failures(os2))

def keep_if(b: Bool, o: C.Outcome, rest: List<&2, C.Outcome>) -> List<&2, C.Outcome>:
  match b:
    case True{}:
      o <> rest
    case False{}:
      rest

def outcomes_of(es: List<&2, C.End>, +k: Nat) -> List<&2, C.Outcome>:
  match es:
    case Nil{}:
      Nil{}
    case C.End{j, o} <> rest:
      keep_if(Nat.is_eq(j, k), o, outcomes_of(rest, k))

def line_after(os: List<&2, C.Outcome>, m: Maybe<&2, C.Pend>) -> Maybe<&2, C.Pend>:
  match m:
    case None{}:
      None{}
    case Some{p}:
      Some{after_all(os, p)}

def counts(m: Maybe<&2, C.Pend>, o: C.Outcome) -> Nat:
  match m:
    case None{}:
      0n
    case Some{p}:
      match p:
        case C.Made{}:
          0n
        case C.Owed{n}:
          match o:
            case C.Built{}:
              1n
            case C.Failed{}:
              1n
            case C.Disk{}:
              0n
            case C.Stopped{}:
              0n

law line_calls_at_most_tries:
  for +tries: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for rs: List<&2, C.Reply>
  {Nat.is_le(C.Line.calls(C.line(tries, node, input, rs)), tries) == True{} : Bool}

law line_error_fails:
  for +t: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +ps: List<&2, C.Reply>
  for +rest: List<&2, C.Reply>
  for go: {asks(ps, node, None{}) == True{} : Bool}
  for none: {fails_next(rest) == True{} : Bool}
  {C.line(Nat.add(List.length(&2, C.Reply, ps), 1n+t), node, input, List.append(&2, C.Reply, ps, rest)) == C.Line{1n+List.length(&2, C.Reply, ps), None{}} : C.Line}

law line_empty_is_a_try:
  for +t: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +ps: List<&2, C.Reply>
  for +rest: List<&2, C.Reply>
  for go: {asks(ps, node, None{}) == True{} : Bool}
  {C.line(Nat.add(List.length(&2, C.Reply, ps), 1n+t), node, input, List.append(&2, C.Reply, ps, C.Says{Nil{}} <> rest)) == C.Line{1n+List.length(&2, C.Reply, ps), Some{C.cut(or_input(last_said(ps, None{}), input), node)}} : C.Line}

law line_takes_fit:
  for +t: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +ps: List<&2, C.Reply>
  for +f: List<&2, C.W>
  for +rest: List<&2, C.Reply>
  for go: {asks(ps, node, None{}) == True{} : Bool}
  for fit: {Bool.and(Nat.is_lt(0n, bytes(f)), Nat.is_le(bytes(f), node)) == True{} : Bool}
  {C.line(Nat.add(List.length(&2, C.Reply, ps), 1n+t), node, input, List.append(&2, C.Reply, ps, C.Says{f} <> rest)) == C.Line{1n+List.length(&2, C.Reply, ps), Some{f}} : C.Line}

law line_takes_first_fit:
  for +tries: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +rs: List<&2, C.Reply>
  FirstIs(first_fit(node, List.take(&2, C.Reply, rs, C.Line.calls(C.line(tries, node, input, rs)))), C.Line.line(C.line(tries, node, input, rs)))

law line_stops_when_not_shorter:
  for +t: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +ps: List<&2, C.Reply>
  for +b: List<&2, C.W>
  for +rest: List<&2, C.Reply>
  for go: {asks(ps, node, None{}) == True{} : Bool}
  for longer: {not_shorter(last_said(ps, None{}), bytes(b)) == True{} : Bool}
  {C.line(Nat.add(List.length(&2, C.Reply, ps), 1n+t), node, input, List.append(&2, C.Reply, ps, C.Says{b} <> rest)) == C.Line{1n+List.length(&2, C.Reply, ps), Some{C.cut(or_input(last_said(ps, None{}), input), node)}} : C.Line}

law line_out_of_tries:
  for +node: Nat
  for +input: List<&2, C.W>
  for +ps: List<&2, C.Reply>
  for +rest: List<&2, C.Reply>
  for go: {asks(ps, node, None{}) == True{} : Bool}
  {C.line(List.length(&2, C.Reply, ps), node, input, List.append(&2, C.Reply, ps, rest)) == C.Line{List.length(&2, C.Reply, ps), Some{C.cut(or_input(last_said(ps, None{}), input), node)}} : C.Line}

law cut_is_a_start_within:
  for +t: List<&2, C.W>
  for +room: Nat
  exs rest: List<&2, C.W>
  {(List.append(&2, C.W, C.cut(t, room), rest), Nat.is_le(bytes(C.cut(t, room)), room)) == (t, True{}) : List<&2, C.W> & Bool}

law cut_longest:
  for +p: List<&2, C.W>
  for +q: List<&2, C.W>
  for +room: Nat
  for fit: {Nat.is_le(bytes(p), room) == True{} : Bool}
  {Nat.is_le(List.length(&2, C.W, p), List.length(&2, C.W, C.cut(List.append(&2, C.W, p, q), room))) == True{} : Bool}

law line_fits:
  for +tries: Nat
  for +k: Nat
  for +c: C.W
  for +rest: List<&2, C.W>
  for +rs: List<&2, C.Reply>
  {within(4n+k, C.Line.line(C.line(tries, 4n+k, c <> rest, rs))) == True{} : Bool}

law pend_run_counts:
  for +os: List<&2, C.Outcome>
  for +p: C.Pend
  {C.Pend.run(os, p) == after_all(os, p) : C.Pend}

law fail_cap_builds:
  for n: Nat
  for os: List<&2, C.Outcome>
  for many: {Nat.is_le(1n+n, failures(os)) == True{} : Bool}
  {C.Pend.run(os, C.Owed{n}) == C.Made{} : C.Pend}

law settle_run_lines:
  for +es: List<&2, C.End>
  for +ps: List<&2, C.Pend>
  for +k: Nat
  {List.get(&2, C.Pend, C.run(es, ps), k) == line_after(outcomes_of(es, k), List.get(&2, C.Pend, ps, k)) : Maybe<&2, C.Pend>}

law settle_hits_one:
  for +ps: List<&2, C.Pend>
  for +k: Nat
  for +o: C.Outcome
  {C.hits([C.End{k, o}], ps) == counts(List.get(&2, C.Pend, ps, k), o) : Nat}

law settle_hits_split:
  for +a: List<&2, C.End>
  for +b: List<&2, C.End>
  for +ps: List<&2, C.Pend>
  {C.hits(List.append(&2, C.End, a, b), ps) == Nat.add(C.hits(a, ps), C.hits(b, C.run(a, ps))) : Nat}

law settle_falls:
  for +ps: List<&2, C.Pend>
  for +k: Nat
  for +o: C.Outcome
  for due: {C.pending_at(ps, k) == True{} : Bool}
  for lands: {C.Outcome.lands(o) == True{} : Bool}
  {Nat.is_lt(C.measure(C.hit(ps, k, o)), C.measure(ps)) == True{} : Bool}

law settle_bounded:
  for +es: List<&2, C.End>
  for +ps: List<&2, C.Pend>
  {Nat.is_le(Nat.add(C.hits(es, ps), C.measure(C.run(es, ps))), C.measure(ps)) == True{} : Bool}

law settle_reached:
  for +es: List<&2, C.End>
  for +ps: List<&2, C.Pend>
  for enough: {Nat.is_le(C.measure(ps), C.hits(es, ps)) == True{} : Bool}
  {C.settled(C.run(es, ps)) == True{} : Bool}

law settle_start:
  for +p: Nat
  for +info: OInfo.Info
  for +v: List<&2, ONode.Node>
  {C.measure(C.settle.start(p, info, v)) == Nat.mul(C.unbuilt(info, v), 1n+p) : Nat}

law need_first:
  for +cfg: OState.Cfg
  for +s: OState.St
  {C.needed(OState.St.info(s), OState.St.view(s), OQueue.cands.need(cfg, s)) == True{} : Bool}

law need_first_due:
  for +cfg: OState.Cfg
  for +s: OState.St
  for +due: Nat
  {C.needed(OState.St.info(s), OState.St.view(s), OQueue.cands.need.due(cfg, s, due)) == True{} : Bool}

law need_first_running:
  for +cfg: OState.Cfg
  for +s: OState.St
  {C.needed(OState.St.info(s), OState.St.view(s), List.append(&2, ONode.Node, OState.St.busy(OQueue.St.wait(s)), OQueue.cands.need(cfg, OQueue.St.wait(s)))) == True{} : Bool}

law wait_keeps_needed:
  for +s: OState.St
  {C.kept(OState.St.info(s), OState.St.view(s), OState.St.busy(s), OState.St.busy(OQueue.St.wait(s))) == True{} : Bool}

law line_steps:
  for +tries: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  for +rs: List<&2, C.Reply>
  {C.line.drive(rs, C.line.open(tries, node, input), node) == C.line(tries, node, input, rs) : C.Line}

law open_end_names_its_text:
  for +t: Nat
  for +node: Nat
  for +input: List<&2, C.W>
  NextNames(C.line.open(t, node, input), None{}, None{}, input)

law step_end_names_its_text:
  for +left: Nat
  for +made: Nat
  for +node: Nat
  for +best: Maybe<&2, List<&2, C.W>>
  for +bl: Nat
  for +input: List<&2, C.W>
  for +r: C.Reply
  NextNames(C.line.step(C.Lst{left, made, node, best, bl, input}, r), said_text(r), best, input)

def spell_best(b: Maybe<&2, List<&2, C.W>>, bl: Nat, rest: String) -> String:
  match b:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{t}:
      Wr.put_nat(1n, Wr.put_nat(bl, rest))

def spell_reply(r: C.Reply) -> String:
  match r:
    case C.Erred{}:
      Wr.put_nat(0n, "")
    case C.Says{ws}:
      Wr.put_nat(1n, Wr.put_nat(bytes(ws), ""))

def spell_open(t: Nat) -> String:
  Wr.put_nat(0n, Wr.put_nat(t, ""))

def spell_step(st: C.Lst, r: C.Reply) -> String:
  match st:
    case C.Lst{l, m, n, b, bl, i}:
      Wr.put_nat(1n, Wr.put_nat(l, Wr.put_nat(m, Wr.put_nat(n, spell_best(b, bl, spell_reply(r))))))

def spell_pend(p: C.Pend, rest: String) -> String:
  match p:
    case C.Made{}:
      Wr.put_nat(0n, rest)
    case C.Owed{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def spell_outcome(o: C.Outcome) -> String:
  match o:
    case C.Built{}:
      Wr.put_nat(0n, "")
    case C.Failed{}:
      Wr.put_nat(1n, "")
    case C.Disk{}:
      Wr.put_nat(2n, "")
    case C.Stopped{}:
      Wr.put_nat(3n, "")

def spell_after(p: C.Pend, o: C.Outcome) -> String:
  Wr.put_nat(2n, spell_pend(p, spell_outcome(o)))

def spell_fin(e: C.Fin) -> String:
  match e:
    case C.Whole{t}:
      Wr.put_nat(0n, "")
    case C.CutReply{t}:
      Wr.put_nat(1n, "")
    case C.CutBest{t}:
      Wr.put_nat(2n, "")
    case C.CutInput{t}:
      Wr.put_nat(3n, "")
    case C.Errored{}:
      Wr.put_nat(4n, "")

def spell_next(x: C.Next) -> String:
  match x:
    case C.Ends{c, e}:
      Wr.put_nat(0n, Wr.put_nat(c, spell_fin(e)))
    case C.Asks{st}:
      match st:
        case C.Lst{l, m, n, b, bl, i}:
          Wr.put_nat(1n, Wr.put_nat(l, Wr.put_nat(m, spell_best(b, bl, ""))))

def best_fits(b: Maybe<&2, List<&2, C.W>>, bl: Nat) -> Bool:
  match b:
    case None{}:
      True{}
    case Some{t}:
      LawsBase.wire_fits(bl)

def reply_fits(r: C.Reply) -> Bool:
  match r:
    case C.Erred{}:
      True{}
    case C.Says{ws}:
      LawsBase.wire_fits(bytes(ws))

def step_fits(st: C.Lst, r: C.Reply) -> Bool:
  match st:
    case C.Lst{l, m, n, b, bl, i}:
      Bool.and(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(m), Bool.and(LawsBase.wire_fits(n), Bool.and(best_fits(b, bl), reply_fits(r)))))

def pend_fits(p: C.Pend) -> Bool:
  match p:
    case C.Made{}:
      True{}
    case C.Owed{n}:
      LawsBase.wire_fits(n)

type Ask is Data:
  AOpen{t: Nat}
  AStep{st: C.Lst, r: C.Reply}
  AAfter{p: C.Pend, o: C.Outcome}

def spell_ask(a: Ask) -> String:
  match a:
    case AOpen{t}:
      spell_open(t)
    case AStep{st, r}:
      spell_step(st, r)
    case AAfter{p, o}:
      spell_after(p, o)

def ask_fits(a: Ask) -> Bool:
  match a:
    case AOpen{t}:
      LawsBase.wire_fits(t)
    case AStep{st, r}:
      step_fits(st, r)
    case AAfter{p, o}:
      pend_fits(p)

law compactor_ffi_open:
  for +t: Nat
  for node: Nat
  for input: List<&2, C.W>
  for fits: {LawsBase.wire_fits(t) == True{} : Bool}
  {FC.ffi(spell_open(t)) == spell_next(C.line.open(t, node, input)) : String}

law compactor_ffi_step:
  for +st: C.Lst
  for +r: C.Reply
  for fits: {step_fits(st, r) == True{} : Bool}
  {FC.ffi(spell_step(st, r)) == spell_next(C.line.step(st, r)) : String}

law line_step_node_beyond_reply:
  for +left: Nat
  for +made: Nat
  for +n1: Nat
  for +n2: Nat
  for +best: Maybe<&2, List<&2, C.W>>
  for +bl: Nat
  for +input: List<&2, C.W>
  for +r: C.Reply
  for le1: {Nat.is_le(reply_bytes(r), n1) == True{} : Bool}
  for le2: {Nat.is_le(reply_bytes(r), n2) == True{} : Bool}
  {spell_next(C.line.step(C.Lst{left, made, n1, best, bl, input}, r)) == spell_next(C.line.step(C.Lst{left, made, n2, best, bl, input}, r)) : String}

law compactor_ffi_after:
  for +p: C.Pend
  for +o: C.Outcome
  for fits: {pend_fits(p) == True{} : Bool}
  {FC.ffi(spell_after(p, o)) == spell_pend(C.Pend.after(p, o), "") : String}

law compactor_ffi_reads_only_requests:
  for +s: String
  for other: {String.eq(FC.ffi(s), Wr.err("compactor: malformed request")) == False{} : Bool}
  exs a: Ask
  {(s, ask_fits(a)) == (spell_ask(a), True{}) : String & Bool}

law compactor_ffi_example:
  {FC.ffi("0,5,") == "1,5,0,0," : String} &
  {FC.ffi("1,5,0,512,0,1,700,") == "1,4,1,1,700," : String} &
  {FC.ffi("1,1,4,512,1,700,1,600,") == "0,5,1," : String} &
  {FC.ffi("1,4,1,512,1,700,1,700,") == "0,2,2," : String} &
  {FC.ffi("1,5,0,512,0,1,0,") == "0,1,3," : String} &
  {FC.ffi("1,5,0,512,0,0,") == "0,1,4," : String} &
  {FC.ffi("1,4,1,512,1,700,1,512,") == "0,2,0," : String} &
  {FC.ffi("2,1,0,1,") == "0," : String} &
  {FC.ffi("2,1,2,1,") == "1,1," : String} &
  {FC.ffi("2,1,2,2,") == "1,2," : String} &
  {FC.ffi("3,") == SCon{'E', SCon{' ', "compactor: malformed request"}} : String} &
  {FC.ffi("0,5,x") == SCon{'E', SCon{' ', "compactor: malformed request"}} : String}

def open_spec(t: Nat, n: Nat, i: List<&2, C.W>) -> C.Next:
  match t:
    case 0n:
      C.Ends{0n, C.CutInput{i}}
    case 1n+q:
      C.Asks{C.Lst{1n+q, 0n, n, None{}, 0n, i}}

law line_open_exact:
  for t: Nat
  for n: Nat
  for i: List<&2, C.W>
  {C.line.open(t, n, i) == open_spec(t, n, i) : C.Next}

def end_spec(b: Maybe<&2, List<&2, C.W>>, i: List<&2, C.W>) -> C.Fin:
  match b:
    case None{}:
      C.CutInput{i}
    case Some{t}:
      C.CutBest{t}

def shorter_spec(b: Maybe<&2, List<&2, C.W>>, bl: Nat, len: Nat) -> Bool:
  match b:
    case None{}:
      True{}
    case Some{t}:
      Nat.is_lt(len, bl)

def step_spec.long(shorter: Bool, q: Nat, m: Nat, n: Nat, b: Maybe<&2, List<&2, C.W>>, i: List<&2, C.W>, ws: List<&2, C.W>, len: Nat) -> C.Next:
  match shorter:
    case False{}:
      C.Ends{1n+m, end_spec(b, i)}
    case True{}:
      match q:
        case 0n:
          C.Ends{1n+m, C.CutReply{ws}}
        case 1n+k:
          C.Asks{C.Lst{1n+k, 1n+m, n, Some{ws}, len, i}}

def step_spec.text(fits: Bool, shorter: Bool, q: Nat, m: Nat, n: Nat, b: Maybe<&2, List<&2, C.W>>, i: List<&2, C.W>, ws: List<&2, C.W>, len: Nat) -> C.Next:
  match fits:
    case True{}:
      C.Ends{1n+m, C.Whole{ws}}
    case False{}:
      step_spec.long(shorter, q, m, n, b, i, ws, len)

def step_spec(st: C.Lst, r: C.Reply) -> C.Next:
  match st:
    case C.Lst{l, m, +n, +b, +bl, +i}:
      match l:
        case 0n:
          C.Ends{m, end_spec(b, i)}
        case 1n+q:
          match r:
            case C.Erred{}:
              C.Ends{1n+m, C.Errored{}}
            case C.Says{ws}:
              match ws:
                case Nil{}:
                  C.Ends{1n+m, end_spec(b, i)}
                case +c <> +t:
                  +len = bytes(c <> t)
                  step_spec.text(Nat.is_le(len, n), shorter_spec(b, bl, len), q, m, n, b, i, c <> t, len)

law line_step_exact:
  for st: C.Lst
  for r: C.Reply
  {C.line.step(st, r) == step_spec(st, r) : C.Next}

type Ask_orig is Data:
  AOpen_orig{t: Nat}
  AStep_orig{l: Nat, m: Nat, n: Nat, b: Maybe<&2, Nat>, r: Maybe<&2, Nat>}
  AAfter_orig{p: C.Pend, o: Nat}

def read_after.how.tag(p: C.Pend, t: Nat, s: String) -> Wr.Dec<Ask_orig>:
  match t:
    case 0n:
      Wr.Got{AAfter_orig{p, 0n}, s}
    case 1n:
      Wr.Got{AAfter_orig{p, 1n}, s}
    case 2n:
      Wr.Got{AAfter_orig{p, 2n}, s}
    case 3n:
      Wr.Got{AAfter_orig{p, 3n}, s}
    case 4n+q:
      Wr.Bad{}

def read_after.how(p: C.Pend, r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{t, s}:
      read_after.how.tag(p, t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_after.owed(r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{n, s}:
      read_after.how(C.Owed{n}, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_after.tag(t: Nat, s: String) -> Wr.Dec<Ask_orig>:
  match t:
    case 0n:
      read_after.how(C.Made{}, Wr.get_nat(s))
    case 1n:
      read_after.owed(Wr.get_nat(s))
    case 2n+p:
      Wr.Bad{}

def read_after(r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{t, s}:
      read_after.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_open(r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{t, s}:
      Wr.Got{AOpen_orig{t}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_m.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Some{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_m.tag(t: Nat, s: String) -> Wr.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      Wr.Got{None{}, s}
    case 1n:
      read_m.some(Wr.get_nat(s))
    case 2n+p:
      Wr.Bad{}

def read_m(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      read_m.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_step.reply(l: Nat, m: Nat, n: Nat, b: Maybe<&2, Nat>, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{x, s}:
      Wr.Got{AStep_orig{l, m, n, b, x}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_step.best(l: Nat, m: Nat, n: Nat, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{b, s}:
      read_step.reply(l, m, n, b, read_m(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_step.node(l: Nat, m: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{n, s}:
      read_step.best(l, m, n, read_m(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_step.made(l: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{m, s}:
      read_step.node(l, m, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_step(r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{l, s}:
      read_step.made(l, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_ask.tag(t: Nat, s: String) -> Wr.Dec<Ask_orig>:
  match t:
    case 0n:
      read_open(Wr.get_nat(s))
    case 1n:
      read_step(Wr.get_nat(s))
    case 2n:
      read_after(Wr.get_nat(s))
    case 3n+p:
      Wr.Bad{}

def read_ask.go(r: Wr.Dec<Nat>) -> Wr.Dec<Ask_orig>:
  match r:
    case Wr.Got{t, s}:
      read_ask.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_ask.end(whole: Bool, a: Ask_orig) -> Maybe<&2, Ask_orig>:
  match whole:
    case True{}:
      Some{a}
    case False{}:
      None{}

def read_ask.whole(r: Wr.Dec<Ask_orig>) -> Maybe<&2, Ask_orig>:
  match r:
    case Wr.Got{a, s}:
      read_ask.end(Wr.end(s), a)
    case Wr.Bad{}:
      None{}

def read_ask(s: String) -> Maybe<&2, Ask_orig>:
  read_ask.whole(read_ask.go(Wr.get_nat(s)))

def after_spec.failed(k: Nat) -> C.Pend:
  match k:
    case 0n:
      C.Made{}
    case 1n+j:
      C.Owed{j}

def after_spec(p: C.Pend, o: C.Outcome) -> C.Pend:
  match p:
    case C.Made{}:
      C.Made{}
    case C.Owed{k}:
      match o:
        case C.Built{}:
          C.Made{}
        case C.Failed{}:
          after_spec.failed(k)
        case C.Disk{}:
          C.Owed{k}
        case C.Stopped{}:
          C.Owed{k}

def ones(n: Nat) -> List<&2, C.W>:
  match n:
    case 0n:
      Nil{}
    case 1n+k:
      C.W1{} <> ones(k)

def ask_best(b: Maybe<&2, Nat>) -> Maybe<&2, List<&2, C.W>>:
  match b:
    case None{}:
      None{}
    case Some{k}:
      Some{ones(k)}

def ask_bl(b: Maybe<&2, Nat>) -> Nat:
  match b:
    case None{}:
      0n
    case Some{k}:
      k

def ask_outcome(o: Nat) -> C.Outcome:
  match o:
    case 0n:
      C.Built{}
    case 1n:
      C.Failed{}
    case 2n:
      C.Disk{}
    case 3n+q:
      C.Stopped{}

def ask_reply(x: Maybe<&2, Nat>) -> C.Reply:
  match x:
    case None{}:
      C.Erred{}
    case Some{k}:
      C.Says{ones(k)}

def spec_answer(a: Ask_orig) -> String:
  match a:
    case AOpen_orig{t}:
      spell_next(open_spec(t, 0n, Nil{}))
    case AStep_orig{l, m, n, +b, x}:
      spell_next(step_spec(C.Lst{l, m, n, ask_best(b), ask_bl(b), Nil{}}, ask_reply(x)))
    case AAfter_orig{p, o}:
      spell_pend(after_spec(p, ask_outcome(o)), "")

def spec_entry(m: Maybe<&2, Ask_orig>) -> String:
  match m:
    case None{}:
      SCon{'E', SCon{' ', "compactor: malformed request"}}
    case Some{a}:
      spec_answer(a)

law compactor_ffi_spec:
  for +s: String
  {FC.ffi(s) == spec_entry(read_ask(s)) : String}

law compactor_ffi_malformed_exact:
  for +s: String
  for no: {read_ask(s) == None{} : Maybe<&2, Ask_orig>}
  {FC.ffi(s) == SCon{'E', SCon{' ', "compactor: malformed request"}} : String}
