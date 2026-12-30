import Base
import ../bend/restart_turn.bend as Rt
import ../bend/ffi_restart_turn.bend as FRt
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def rt_w_req(f: Rt.Fact, rest: String) -> String:
  match f:
    case Rt.Reopened{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case Rt.GaveUp{p}:
      match p:
        case Rt.Clear{}:
          Wr.put_nat(1n, rest)
        case Rt.Unsettled{}:
          Wr.put_nat(2n, rest)
        case Rt.Ended{}:
          Wr.put_nat(3n, rest)

def rt_fit(f: Rt.Fact) -> Bool:
  match f:
    case Rt.Reopened{n}:
      LawsBase.wire_fits(n)
    case Rt.GaveUp{p}:
      True{}

def rt_w_reply(x: Rt.Next) -> String:
  match x:
    case Rt.Continue{n}:
      Wr.put_nat(0n, Wr.put_nat(n, ""))
    case Rt.End{n}:
      Wr.put_nat(1n, Wr.put_nat(n, ""))
    case Rt.Relaunch{}:
      Wr.put_nat(2n, "")
    case Rt.Retire{}:
      Wr.put_nat(3n, "")

def rt_clear(p: Rt.Prior) -> Bool:
  match p:
    case Rt.Clear{}:
      True{}
    case Rt.Unsettled{}:
      False{}
    case Rt.Ended{}:
      False{}

law restart_turn_continues:
  for +made: Nat
  for below: {Nat.is_lt(made, 3n) == True{} : Bool}
  {Rt.next(Rt.Reopened{made}) == Rt.Continue{1n+made} : Rt.Next}

law restart_turn_ends:
  for +made: Nat
  for spent: {Nat.is_lt(made, 3n) == False{} : Bool}
  {Rt.next(Rt.Reopened{made}) == Rt.End{made} : Rt.Next}

law restart_turn_give_up_relaunches:
  {Rt.next(Rt.GaveUp{Rt.Clear{}}) == Rt.Relaunch{} : Rt.Next}

law restart_turn_give_up_retires:
  for p: Rt.Prior
  for h: {rt_clear(p) == False{} : Bool}
  {Rt.next(Rt.GaveUp{p}) == Rt.Retire{} : Rt.Next}

law restart_turn_example:
  {[Rt.next(Rt.Reopened{0n}), Rt.next(Rt.Reopened{2n}), Rt.next(Rt.Reopened{3n}), Rt.next(Rt.Reopened{9n}), Rt.next(Rt.GaveUp{Rt.Clear{}}), Rt.next(Rt.GaveUp{Rt.Unsettled{}}), Rt.next(Rt.GaveUp{Rt.Ended{}})] == [Rt.Continue{1n}, Rt.Continue{3n}, Rt.End{3n}, Rt.End{9n}, Rt.Relaunch{}, Rt.Retire{}, Rt.Retire{}] : List<&2, Rt.Next>}

law restart_turn_entry_answers:
  for +f: Rt.Fact
  for h: {rt_fit(f) == True{} : Bool}
  {FRt.ffi(rt_w_req(f, "")) == rt_w_reply(Rt.next(f)) : String}

law restart_turn_entry_reads:
  for +f: Rt.Fact
  for +rest: String
  for h: {rt_fit(f) == True{} : Bool}
  {FRt.get_req(rt_w_req(f, rest)) == Wr.Got{f, rest} : Wr.Dec<Rt.Fact>}

law restart_turn_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRt.ffi(s)) == False{} : Bool}
  exs f: Rt.Fact
  {s == rt_w_req(f, "") : String} & {rt_fit(f) == True{} : Bool}

law restart_turn_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FRt.ffi(s)) == True{} : Bool}
  {FRt.ffi(s) == Wr.err("restart_turn: malformed request") : String}

law restart_turn_entry_example:
  {[FRt.ffi("0,0,"), FRt.ffi("0,3,"), FRt.ffi("1,"), FRt.ffi("2,"), FRt.ffi("3,"), FRt.ffi("4,"), FRt.ffi("1,0,")] == ["0,1,", "1,3,", "2,", "3,", "3,", Wr.err("restart_turn: malformed request"), Wr.err("restart_turn: malformed request")] : List<&2, String>}
