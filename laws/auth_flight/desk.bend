import Base
import ../../bend/auth_flight.bend as F
import ./entry.bend as AuthFlightEntry
import ./safety.bend as AuthFlightSafety

def af_keep(b: Bool, x: F.Cl, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match b:
    case True{}:
      x <> r
    case False{}:
      r

def af_waiters(+p: String, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_keep(AuthFlightEntry.af_waits(p, x), x, af_waiters(p, t))

def af_others(+p: String, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_keep(Bool.not(AuthFlightEntry.af_waits(p, x)), x, af_others(p, t))

def af_tell(+a: F.Act, ws: List<&2, F.Cl>) -> List<&2, F.To>:
  match ws:
    case Nil{}:
      Nil{}
    case x <> t:
      match x:
        case F.Cl{j, q, o}:
          F.To{j, a} <> af_tell(a, t)

def af_place_act(a: F.At) -> F.Act:
  match a:
    case F.Loads{}:
      F.DoLoad{}
    case F.Checks{}:
      F.DoCheck{}
    case F.Fetches{}:
      F.DoFetch{}
    case F.Stores{}:
      F.DoStore{}
    case F.Waits{}:
      F.DoWait{}

def af_answers_load(fd: F.Fd) -> Bool:
  match fd:
    case F.LoadFresh{}:
      True{}
    case F.LoadExpired{}:
      True{}
    case F.LoadFailed{}:
      True{}
    case F.CheckFresh{}:
      False{}
    case F.CheckExpired{}:
      False{}
    case F.FetchOk{}:
      False{}
    case F.FetchFailed{}:
      False{}
    case F.Stored{}:
      False{}

def af_answers_check(fd: F.Fd) -> Bool:
  match fd:
    case F.LoadFresh{}:
      False{}
    case F.LoadExpired{}:
      False{}
    case F.LoadFailed{}:
      False{}
    case F.CheckFresh{}:
      True{}
    case F.CheckExpired{}:
      True{}
    case F.FetchOk{}:
      False{}
    case F.FetchFailed{}:
      False{}
    case F.Stored{}:
      False{}

def af_answers_fetch(fd: F.Fd) -> Bool:
  match fd:
    case F.LoadFresh{}:
      False{}
    case F.LoadExpired{}:
      False{}
    case F.LoadFailed{}:
      False{}
    case F.CheckFresh{}:
      False{}
    case F.CheckExpired{}:
      False{}
    case F.FetchOk{}:
      True{}
    case F.FetchFailed{}:
      True{}
    case F.Stored{}:
      False{}

def af_answers_store(fd: F.Fd) -> Bool:
  match fd:
    case F.LoadFresh{}:
      False{}
    case F.LoadExpired{}:
      False{}
    case F.LoadFailed{}:
      False{}
    case F.CheckFresh{}:
      False{}
    case F.CheckExpired{}:
      False{}
    case F.FetchOk{}:
      False{}
    case F.FetchFailed{}:
      False{}
    case F.Stored{}:
      True{}

def af_answers(act: F.Act, fd: F.Fd) -> Bool:
  match act:
    case F.DoLoad{}:
      af_answers_load(fd)
    case F.DoCheck{}:
      af_answers_check(fd)
    case F.DoFetch{}:
      af_answers_fetch(fd)
    case F.DoStore{}:
      af_answers_store(fd)
    case F.DoWait{}:
      False{}
    case F.DoDone{}:
      False{}
    case F.DoFail{e}:
      False{}

def af_moved(+k: Nat, +p: String, act: F.Act, pre: List<&2, F.Cl>, +post: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match act:
    case F.DoLoad{}:
      List.append(&2, F.Cl, pre, F.Cl{k, p, F.Loads{}} <> post)
    case F.DoCheck{}:
      List.append(&2, F.Cl, pre, F.Cl{k, p, F.Checks{}} <> post)
    case F.DoFetch{}:
      List.append(&2, F.Cl, pre, F.Cl{k, p, F.Fetches{}} <> post)
    case F.DoStore{}:
      List.append(&2, F.Cl, pre, F.Cl{k, p, F.Stores{}} <> post)
    case F.DoWait{}:
      List.append(&2, F.Cl, pre, F.Cl{k, p, F.Waits{}} <> post)
    case F.DoDone{}:
      List.append(&2, F.Cl, pre, post)
    case F.DoFail{e}:
      List.append(&2, F.Cl, pre, post)

def af_count(fl: Bool, +p: String, cs: List<&2, F.Cl>) -> Maybe<&2, Nat>:
  match fl:
    case True{}:
      Some{List.length(&2, F.Cl, af_waiters(p, cs))}
    case False{}:
      None{}

law flight_land_serves_joiners:
  for +pre: List<&2, F.Cl>
  for +post: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for +p: String
  for +a: F.At
  for first: {AuthFlightSafety.af_live(k, pre) == False{} : Bool}
  for +fd: F.Fd
  for lands: {AuthFlightEntry.af_lands(a, fd) == True{} : Bool}
  {F.desk.step(F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Found{k, fd}) == F.DRes{F.Desk{af_others(p, List.append(&2, F.Cl, pre, post)), n}, F.Acts{F.To{k, F.DoDone{}} <> af_tell(F.DoDone{}, af_waiters(p, List.append(&2, F.Cl, pre, post)))}} : F.DRes}

law flight_unwind_leader_fails_joiners:
  for +pre: List<&2, F.Cl>
  for +post: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for +p: String
  for +a: F.At
  for first: {AuthFlightSafety.af_live(k, pre) == False{} : Bool}
  for leads: {AuthFlightEntry.af_leads(a) == True{} : Bool}
  {F.desk.step(F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Unwinds{k}) == F.DRes{F.Desk{af_others(p, List.append(&2, F.Cl, pre, post)), n}, F.Acts{af_tell(F.DoFail{AuthFlightEntry.af_gone(p)}, af_waiters(p, List.append(&2, F.Cl, pre, post)))}} : F.DRes}

law flight_unwind_other_leaves:
  for +pre: List<&2, F.Cl>
  for +post: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for +p: String
  for +a: F.At
  for first: {AuthFlightSafety.af_live(k, pre) == False{} : Bool}
  for leads: {AuthFlightEntry.af_leads(a) == False{} : Bool}
  {F.desk.step(F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Unwinds{k}) == F.DRes{F.Desk{List.append(&2, F.Cl, pre, post), n}, F.Acts{Nil{}}} : F.DRes}

law flight_unknown_caller_out_of_turn:
  for +cs: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for gone: {AuthFlightSafety.af_live(k, cs) == False{} : Bool}
  for +fd: F.Fd
  {F.desk.step(F.Desk{cs, n}, F.Found{k, fd}) == F.DRes{F.Desk{cs, n}, F.Off{}} : F.DRes} & {F.desk.step(F.Desk{cs, n}, F.Unwinds{k}) == F.DRes{F.Desk{cs, n}, F.Off{}} : F.DRes}

law flight_found_out_of_turn:
  for +pre: List<&2, F.Cl>
  for +post: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for +p: String
  for +a: F.At
  for first: {AuthFlightSafety.af_live(k, pre) == False{} : Bool}
  for +fd: F.Fd
  for off: {af_answers(af_place_act(a), fd) == False{} : Bool}
  {F.desk.step(F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Found{k, fd}) == F.DRes{F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Off{}} : F.DRes}

law flight_found_moves:
  for +pre: List<&2, F.Cl>
  for +post: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for +p: String
  for +a: F.At
  for first: {AuthFlightSafety.af_live(k, pre) == False{} : Bool}
  for +fd: F.Fd
  for answers: {af_answers(af_place_act(a), fd) == True{} : Bool}
  for stays: {AuthFlightEntry.af_lands(a, fd) == False{} : Bool}
  exs act: F.Act
  {F.desk.step(F.Desk{List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n}, F.Found{k, fd}) == F.DRes{F.Desk{af_moved(k, p, act, pre, post), n}, F.Acts{[F.To{k, act}]}} : F.DRes}

law flight_joiners_counts:
  for +cs: List<&2, F.Cl>
  for +n: Nat
  for +p: String
  {F.desk.step(F.Desk{cs, n}, F.Joiners{p}) == F.DRes{F.Desk{cs, n}, F.Joined{af_count(AuthFlightEntry.af_inflight(p, cs), p, cs)}} : F.DRes}
