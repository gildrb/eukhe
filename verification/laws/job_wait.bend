import Base
import ../bend/ffi_job_wait.bend as FJw
import ../bend/job.bend as Jb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def jw_spell_ev(e: Maybe<&2, Jb.End>) -> String:
  match e:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      Wr.put_nat(1n, "")

def jw_jev(e: Maybe<&2, Jb.End>) -> Jb.JEv:
  match e:
    case None{}:
      Jb.Tick{}
    case Some{x}:
      match x:
        case Jb.Exited{c}:
          Jb.Quit{c}
        case Jb.Killed{}:
          Jb.Kill{}

def jw_jevs(es: List<&2, Maybe<&2, Jb.End>>) -> List<&2, Jb.JEv>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      jw_jev(e) <> jw_jevs(rest)

def jw_spell_wait(w: Maybe<&2, Jb.Wait>) -> String:
  match w:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{a}:
      match a:
        case Jb.Settled{e}:
          Wr.put_nat(1n, "")
        case Jb.Detached{}:
          Wr.put_nat(2n, "")

def jw_last(es: List<&2, Maybe<&2, Jb.End>>, r: FJw.St & String) -> String:
  match es:
    case Nil{}:
      (st, out) = r
      out
    case e <> rest:
      (st, out) = r
      jw_last(rest, FJw.step(st, jw_spell_ev(e)))

def jw_run(+b: Nat, es: List<&2, Maybe<&2, Jb.End>>) -> String:
  jw_last(es, FJw.open(Wr.put_nat(b, "")))

def jw_feed(es: List<&2, Maybe<&2, Jb.End>>, r: FJw.St & String) -> List<&2, String>:
  match es:
    case Nil{}:
      (st, out) = r
      [out]
    case e <> rest:
      (st, out) = r
      out <> jw_feed(rest, FJw.step(st, jw_spell_ev(e)))

def jw_feed_raw(ins: List<&2, String>, r: FJw.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> jw_feed_raw(t, FJw.step(st, i))

def jw_has(xs: List<&2, String>, +s: String) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(String.eq(x, s), jw_has(rest, s))

def jw_ticks(es: List<&2, Maybe<&2, Jb.End>>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case None{}:
          1n+jw_ticks(rest)
        case Some{x}:
          jw_ticks(rest)

def jw_has_end(es: List<&2, Maybe<&2, Jb.End>>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case None{}:
          jw_has_end(rest)
        case Some{x}:
          True{}

def jw_reply(r: FJw.St & String) -> String:
  (st, out) = r
  out

def jw_refusals(ins: List<&2, String>) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case i <> t:
      SCon{'E', SCon{' ', "job_wait: the open was refused"}} <> jw_refusals(t)

law job_wait_step_is_model:
  for +b: Nat
  for fits: {LawsBase.wire_fits(b) == True{} : Bool}
  for es: List<&2, Maybe<&2, Jb.End>>
  {jw_run(b, es) == jw_spell_wait(Jb.wait(jw_jevs(es), b)) : String}

law job_wait_final_is_final:
  for +b: Nat
  for fits: {LawsBase.wire_fits(b) == True{} : Bool}
  for +es: List<&2, Maybe<&2, Jb.End>>
  for more: List<&2, Maybe<&2, Jb.End>>
  for done: {String.eq(jw_run(b, es), Wr.put_nat(0n, "")) == False{} : Bool}
  {jw_run(b, List.append(&2, Maybe<&2, Jb.End>, es, more)) == jw_run(b, es) : String}

law job_wait_never_settles_and_detaches:
  for +b: Nat
  for fits: {LawsBase.wire_fits(b) == True{} : Bool}
  for +es: List<&2, Maybe<&2, Jb.End>>
  {Bool.and(jw_has(jw_feed(es, FJw.open(Wr.put_nat(b, ""))), Wr.put_nat(1n, "")), jw_has(jw_feed(es, FJw.open(Wr.put_nat(b, ""))), Wr.put_nat(2n, ""))) == False{} : Bool}

law job_wait_end_in_time_settles:
  for +b: Nat
  for fits: {LawsBase.wire_fits(b) == True{} : Bool}
  for +es: List<&2, Maybe<&2, Jb.End>>
  for +x: Jb.End
  for early: {Nat.is_lt(jw_ticks(es), b) == True{} : Bool}
  {jw_run(b, List.append(&2, Maybe<&2, Jb.End>, es, [Some{x}])) == Wr.put_nat(1n, "") : String}

law job_wait_budget_spent_detaches:
  for +b: Nat
  for fits: {LawsBase.wire_fits(b) == True{} : Bool}
  for +es: List<&2, Maybe<&2, Jb.End>>
  for none: {jw_has_end(es) == False{} : Bool}
  for spent: {Nat.is_le(b, jw_ticks(es)) == True{} : Bool}
  {jw_run(b, es) == Wr.put_nat(2n, "") : String}

law job_wait_open_exact:
  for +i: String
  for ok: {LawsBase.wire_opens_err(jw_reply(FJw.open(i))) == False{} : Bool}
  exs b: Nat
  {i == Wr.put_nat(b, "") : String} & {LawsBase.wire_fits(b) == True{} : Bool}

law job_wait_refused_open:
  for +i: String
  for bad: {LawsBase.wire_opens_err(jw_reply(FJw.open(i))) == True{} : Bool}
  for ins: List<&2, String>
  {jw_feed_raw(ins, FJw.open(i)) == SCon{'E', SCon{' ', "job_wait: malformed open"}} <> jw_refusals(ins) : List<&2, String>}

law job_wait_step_exact:
  for +w: FJw.Wt
  for +i: String
  for ok: {LawsBase.wire_opens_err(jw_reply(FJw.step(FJw.Open{w}, i))) == False{} : Bool}
  exs t: Nat
  {i == Wr.put_nat(t, "") : String} & {Nat.is_lt(t, 2n) == True{} : Bool}

law job_wait_step_refuses:
  for +w: FJw.Wt
  for +i: String
  for bad: {LawsBase.wire_opens_err(jw_reply(FJw.step(FJw.Open{w}, i))) == True{} : Bool}
  {FJw.step(FJw.Open{w}, i) == (FJw.Open{w}, SCon{'E', SCon{' ', "job_wait: malformed event"}}) : FJw.St & String}

law job_wait_entry_unknown_tag:
  for +w: FJw.Wt
  for +n: Nat
  for +rest: String
  {FJw.step(FJw.Open{w}, Wr.put_nat(2n+n, rest)) == (FJw.Open{w}, SCon{'E', SCon{' ', "job_wait: malformed event"}}) : FJw.St & String}

law job_wait_entry_example:
  {jw_feed_raw(["0,", "1,"], FJw.open("1,")) == ["0,", "2,", "2,"] : List<&2, String>} &
  {jw_feed_raw(["1,", "0,"], FJw.open("1,")) == ["0,", "1,", "1,"] : List<&2, String>} &
  {jw_feed_raw(["1,"], FJw.open("0,")) == ["2,", "2,"] : List<&2, String>} &
  {jw_feed_raw(["2,", "0,x", "", "0,"], FJw.open("2,")) == ["0,", "E job_wait: malformed event", "E job_wait: malformed event", "E job_wait: malformed event", "0,"] : List<&2, String>} &
  {jw_feed_raw(["0,"], FJw.open("1")) == ["E job_wait: malformed open", "E job_wait: the open was refused"] : List<&2, String>} &
  {[LawsBase.wire_opens_err(jw_reply(FJw.open("01,"))), LawsBase.wire_opens_err(jw_reply(FJw.open("1,x"))), LawsBase.wire_opens_err(jw_reply(FJw.open("1,")))] == [True{}, True{}, False{}] : List<&2, Bool>} &
  {[LawsBase.wire_opens_err(jw_reply(FJw.step(FJw.Open{FJw.Waiting{1n}}, "2,"))), LawsBase.wire_opens_err(jw_reply(FJw.step(FJw.Open{FJw.Waiting{1n}}, "1,1,"))), LawsBase.wire_opens_err(jw_reply(FJw.step(FJw.Open{FJw.Waiting{1n}}, "0,")))] == [True{}, True{}, False{}] : List<&2, Bool>} &
  {[LawsBase.wire_fits(1n), Nat.is_lt(jw_ticks([None{}]), 2n), jw_has_end([None{}]), Nat.is_le(1n, jw_ticks([None{}])), String.eq(jw_run(1n, [None{}]), "0,")] == [True{}, True{}, False{}, True{}, False{}] : List<&2, Bool>}
