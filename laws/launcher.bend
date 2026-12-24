import Base
import ../bend/launcher.bend as La
import ../bend/ffi_launcher.bend as FLa
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def la_ws(s: La.St) -> List<&2, La.Wk>:
  match s:
    case La.St{ws, a, d}:
      ws

def la_stopped(s: La.St) -> Bool:
  match s:
    case La.St{ws, a, d}:
      d

def la_aborted(s: La.St) -> Nat:
  match s:
    case La.St{ws, a, d}:
      a

law idle_shutdown_never_aborts:
  for +bs: List<&2, Bool>
  for +ops: List<&2, La.Op>
  {la_aborted(La.run(bs, ops)) == 0n : Nat}

def la_open_at(m: Maybe<&2, Bool>) -> Maybe<&2, La.Wk>:
  match m:
    case None{}:
      None{}
    case Some{b}:
      Some{La.Wk{b, False{}}}

law launcher_run_starts_serving:
  for +bs: List<&2, Bool>
  for i: Nat
  {la_stopped(La.run(bs, [])) == False{} : Bool} & {la_aborted(La.run(bs, [])) == 0n : Nat} & {List.get(&2, La.Wk, la_ws(La.run(bs, [])), i) == la_open_at(List.get(&2, Bool, bs, i)) : Maybe<&2, La.Wk>}

law launcher_run_steps:
  for +bs: List<&2, Bool>
  for +ops: List<&2, La.Op>
  for +op: La.Op
  {La.run(bs, List.append(&2, La.Op, ops, [op])) == La.step(La.run(bs, ops), op) : La.St}

law launcher_stopped_is_final:
  for +bs: List<&2, Bool>
  for +ops: List<&2, La.Op>
  for more: List<&2, La.Op>
  for stopped: {la_stopped(La.run(bs, ops)) == True{} : Bool}
  {La.run(bs, List.append(&2, La.Op, ops, more)) == La.run(bs, ops) : La.St}

law launcher_prompt_starts_at_open_gate:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for b: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{b, False{}}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Prompt{i})), i) == Some{La.Wk{True{}, False{}}} : Maybe<&2, La.Wk>}

law launcher_prompt_waits_at_closed_gate:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for b: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{b, True{}}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Prompt{i})), i) == Some{La.Wk{b, True{}}} : Maybe<&2, La.Wk>}

law launcher_quiesce_closes_idle:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for c: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{False{}, c}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Quiesce{i})), i) == Some{La.Wk{False{}, True{}}} : Maybe<&2, La.Wk>}

law launcher_quiesce_keeps_busy:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for c: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{True{}, c}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Quiesce{i})), i) == Some{La.Wk{True{}, c}} : Maybe<&2, La.Wk>}

law launcher_finish_ends_run:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for b: Bool
  for c: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{b, c}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Finish{i})), i) == Some{La.Wk{False{}, c}} : Maybe<&2, La.Wk>}

law launcher_release_opens_gate:
  for ws: List<&2, La.Wk>
  for a: Nat
  for i: Nat
  for b: Bool
  for c: Bool
  for at: {List.get(&2, La.Wk, ws, i) == Some{La.Wk{b, c}} : Maybe<&2, La.Wk>}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, La.Release{i})), i) == Some{La.Wk{b, False{}}} : Maybe<&2, La.Wk>}

def la_target(op: La.Op) -> Maybe<&2, Nat>:
  match op:
    case La.Prompt{i}:
      Some{i}
    case La.Finish{i}:
      Some{i}
    case La.Quiesce{i}:
      Some{i}
    case La.Release{i}:
      Some{i}
    case La.Commit{}:
      None{}

law launcher_op_leaves_others:
  for ws: List<&2, La.Wk>
  for a: Nat
  for op: La.Op
  for +i: Nat
  for +j: Nat
  for on: {la_target(op) == Some{i} : Maybe<&2, Nat>}
  for other: {Nat.is_eq(i, j) == False{} : Bool}
  {List.get(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, op)), j) == List.get(&2, La.Wk, ws, j) : Maybe<&2, La.Wk>}

law launcher_op_keeps_workers:
  for +ws: List<&2, La.Wk>
  for a: Nat
  for op: La.Op
  {List.length(&2, La.Wk, la_ws(La.step(La.St{ws, a, False{}}, op))) == List.length(&2, La.Wk, ws) : Nat}

law launcher_op_keeps_serving:
  for ws: List<&2, La.Wk>
  for a: Nat
  for op: La.Op
  for +i: Nat
  for on: {la_target(op) == Some{i} : Maybe<&2, Nat>}
  {la_stopped(La.step(La.St{ws, a, False{}}, op)) == False{} : Bool} & {la_aborted(La.step(La.St{ws, a, False{}}, op)) == a : Nat}

law launcher_commit_waits_open_gate:
  for ws: List<&2, La.Wk>
  for a: Nat
  for j: Nat
  for b: Bool
  for at: {List.get(&2, La.Wk, ws, j) == Some{La.Wk{b, False{}}} : Maybe<&2, La.Wk>}
  {La.step(La.St{ws, a, False{}}, La.Commit{}) == La.St{ws, a, False{}} : La.St}

def la_closed(bs: List<&2, Bool>) -> List<&2, La.Wk>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> t:
      La.Wk{b, True{}} <> la_closed(t)

def la_id(b: Bool) -> Bool:
  b

law launcher_commit_stops_closed:
  for +bs: List<&2, Bool>
  for a: Nat
  {La.step(La.St{la_closed(bs), a, False{}}, La.Commit{}) == La.St{la_closed(bs), Nat.add(List.length(&2, Bool, List.filter(~Bool, ~la_id, bs)), a), True{}} : La.St}

law adopt_same_build:
  for +sup: Nat
  for +w: Maybe<&2, Nat>
  for adopted: {La.adoption(sup, w) == La.Adopt{} : La.Adoption}
  {w == Some{sup} : Maybe<&2, Nat>}

law launcher_adopt_own_build:
  for +sup: Nat
  {La.adoption(sup, Some{sup}) == La.Adopt{} : La.Adoption}

def closed_after(busy: Bool, closed: Bool) -> Bool:
  match busy:
    case True{}:
      closed
    case False{}:
      True{}

def all_quiesced(xs: List<&2, Bool>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case a <> t:
      Bool.and(a, all_quiesced(t))

def adopt_spec(w: Maybe<&2, Nat>) -> Nat:
  match w:
    case None{}:
      1n
    case Some{b}:
      match b:
        case 0n:
          0n
        case 1n+p:
          1n

def spell_bools(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case a <> t:
      Wr.put_bool(a, spell_bools(t, rest))

def spell_ask(a: La.Ask) -> String:
  match a:
    case La.AskPrompt{c}:
      Wr.put_nat(0n, Wr.put_bool(c, ""))
    case La.AskQuiesce{b, c}:
      Wr.put_nat(1n, Wr.put_bool(b, Wr.put_bool(c, "")))
    case La.AskCommit{+xs}:
      Wr.put_nat(2n, Wr.put_nat(List.length(&2, Bool, xs), spell_bools(xs, "")))
    case La.AskAdopt{w}:
      match w:
        case None{}:
          Wr.put_nat(3n, Wr.put_nat(0n, ""))
        case Some{n}:
          Wr.put_nat(3n, Wr.put_nat(1n, Wr.put_nat(n, "")))

def ask_fits(a: La.Ask) -> Bool:
  match a:
    case La.AskPrompt{c}:
      True{}
    case La.AskQuiesce{b, c}:
      True{}
    case La.AskCommit{xs}:
      LawsBase.wire_fits(List.length(&2, Bool, xs))
    case La.AskAdopt{w}:
      match w:
        case None{}:
          True{}
        case Some{n}:
          LawsBase.wire_fits(n)

def spell_answer(a: La.Ask) -> String:
  match a:
    case La.AskPrompt{c}:
      Wr.put_bool(Bool.not(c), "")
    case La.AskQuiesce{+b, c}:
      Wr.put_bool(closed_after(b, c), Wr.put_bool(Bool.not(b), ""))
    case La.AskCommit{xs}:
      Wr.put_bool(all_quiesced(xs), "")
    case La.AskAdopt{w}:
      Wr.put_nat(adopt_spec(w), "")

law launcher_ffi_answers:
  for +a: La.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FLa.ffi(spell_ask(a)) == spell_answer(a) : String}

law launcher_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FLa.ffi(s)) == False{} : Bool}
  exs a: La.Ask
  {s == spell_ask(a) : String} & {ask_fits(a) == True{} : Bool}

law launcher_ffi_refuses_one_error:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FLa.ffi(s)) == True{} : Bool}
  {FLa.ffi(s) == Wr.err("launcher: malformed request") : String}

law launcher_ffi_example:
  {FLa.ffi("0,T") == "F" : String} &
  {FLa.ffi("1,TF") == "FF" : String} &
  {FLa.ffi("2,3,TFT") == "F" : String} &
  {FLa.ffi("3,1,1,") == "1," : String} &
  {FLa.ffi("3,1,0,") == "0," : String} &
  {LawsBase.wire_opens_err(FLa.ffi("0,TT")) == True{} : Bool}

law launcher_closed_gate_waits_example:
  {La.run([False{}], [La.Quiesce{0n}, La.Prompt{0n}]) == La.St{[La.Wk{False{}, True{}}], 0n, False{}} : La.St}

law idle_shutdown_never_aborts_orig:
  for +bs: List<&2, Bool>
  for +ops: List<&2, La.Op>
  {La.St.aborted(La.run(bs, ops)) == 0n : Nat}
