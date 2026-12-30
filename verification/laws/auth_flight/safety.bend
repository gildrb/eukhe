import Base
import ../../bend/auth_flight.bend as F
import ./entry.bend as AuthFlightEntry

def af_after(r: F.DRes) -> F.Desk:
  match r:
    case F.DRes{d, o}:
      d

def af_out(r: F.DRes) -> F.DOut:
  match r:
    case F.DRes{d, o}:
      o

def af_go(evs: List<&2, F.DEv>, d: F.Desk) -> F.Desk:
  match evs:
    case Nil{}:
      d
    case e <> rest:
      af_go(rest, af_after(F.desk.step(d, e)))

def af_run(evs: List<&2, F.DEv>) -> F.Desk:
  af_go(evs, F.Desk{Nil{}, 0n})

def af_leaders(+p: String, cs: List<&2, F.Cl>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case +x <> t:
      Nat.add(AuthFlightEntry.af_bit(AuthFlightEntry.af_lead(p, x)), af_leaders(p, t))

def af_fetches(+p: String, x: F.Cl) -> Bool:
  match x:
    case F.Cl{j, q, a}:
      match a:
        case F.Loads{}:
          False{}
        case F.Checks{}:
          False{}
        case F.Fetches{}:
          String.eq(q, p)
        case F.Stores{}:
          False{}
        case F.Waits{}:
          False{}

def af_fetchers(+p: String, cs: List<&2, F.Cl>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case +x <> t:
      Nat.add(AuthFlightEntry.af_bit(af_fetches(p, x)), af_fetchers(p, t))

def af_led(x: F.Cl, +cs: List<&2, F.Cl>) -> Bool:
  match x:
    case F.Cl{j, q, a}:
      match a:
        case F.Loads{}:
          True{}
        case F.Checks{}:
          True{}
        case F.Fetches{}:
          True{}
        case F.Stores{}:
          True{}
        case F.Waits{}:
          AuthFlightEntry.af_inflight(q, cs)

def af_led_all(xs: List<&2, F.Cl>, +cs: List<&2, F.Cl>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(af_led(x, cs), af_led_all(t, cs))

def af_live(+k: Nat, cs: List<&2, F.Cl>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case F.Cl{j, p, a}:
          Bool.or(Nat.is_eq(j, k), af_live(k, t))

def af_ending(a: F.Act) -> Bool:
  match a:
    case F.DoLoad{}:
      False{}
    case F.DoCheck{}:
      False{}
    case F.DoFetch{}:
      False{}
    case F.DoStore{}:
      False{}
    case F.DoWait{}:
      False{}
    case F.DoDone{}:
      True{}
    case F.DoFail{e}:
      True{}

def af_ends_in(+k: Nat, xs: List<&2, F.To>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      match x:
        case F.To{j, a}:
          Nat.add(AuthFlightEntry.af_bit(Bool.and(Nat.is_eq(j, k), af_ending(a))), af_ends_in(k, t))

def af_names_in(+k: Nat, xs: List<&2, F.To>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      match x:
        case F.To{j, a}:
          Nat.add(AuthFlightEntry.af_bit(Nat.is_eq(j, k)), af_names_in(k, t))

def af_ends(+k: Nat, o: F.DOut) -> Bool:
  match o:
    case F.Acts{xs}:
      Nat.is_lt(0n, af_ends_in(k, xs))
    case F.Joined{j}:
      False{}
    case F.Off{}:
      False{}

def af_names(+k: Nat, o: F.DOut) -> Nat:
  match o:
    case F.Acts{xs}:
      af_names_in(k, xs)
    case F.Joined{j}:
      0n
    case F.Off{}:
      0n

def af_named(+k: Nat, evs: List<&2, F.DEv>, +d: F.Desk) -> Bool:
  match evs:
    case Nil{}:
      False{}
    case +e <> rest:
      Bool.or(Nat.is_lt(0n, af_names(k, af_out(F.desk.step(d, e)))), af_named(k, rest, af_after(F.desk.step(d, e))))

def af_unwinds(e: F.DEv, +j: Nat) -> Bool:
  match e:
    case F.Comes{p}:
      False{}
    case F.Found{k, fd}:
      False{}
    case F.Unwinds{k}:
      Nat.is_eq(k, j)
    case F.Joiners{p}:
      False{}

law flight_no_caller_dropped:
  for +d: F.Desk
  for +e: F.DEv
  for +j: Nat
  for live: {af_live(j, AuthFlightEntry.af_cs(d)) == True{} : Bool}
  for stays: {af_unwinds(e, j) == False{} : Bool}
  {Bool.or(af_live(j, AuthFlightEntry.af_cs(af_after(F.desk.step(d, e)))), af_ends(j, af_out(F.desk.step(d, e)))) == True{} : Bool}

law flight_one_leader:
  for +evs: List<&2, F.DEv>
  for +p: String
  {Nat.is_le(af_leaders(p, AuthFlightEntry.af_cs(af_run(evs))), 1n) == True{} : Bool}

law flight_one_fetch_each:
  for +evs: List<&2, F.DEv>
  for +p: String
  {Nat.is_le(af_fetchers(p, AuthFlightEntry.af_cs(af_run(evs))), 1n) == True{} : Bool}

law flight_no_lost_wakeup:
  for +evs: List<&2, F.DEv>
  {af_led_all(AuthFlightEntry.af_cs(af_run(evs)), AuthFlightEntry.af_cs(af_run(evs))) == True{} : Bool}

law flight_done_once:
  for +pre: List<&2, F.DEv>
  for +e: F.DEv
  for +post: List<&2, F.DEv>
  for +k: Nat
  for ends: {af_ends(k, af_out(F.desk.step(af_run(pre), e))) == True{} : Bool}
  {af_names(k, af_out(F.desk.step(af_run(pre), e))) == 1n : Nat} & {af_named(k, post, af_after(F.desk.step(af_run(pre), e))) == False{} : Bool} & {af_live(k, AuthFlightEntry.af_cs(af_go(post, af_after(F.desk.step(af_run(pre), e))))) == False{} : Bool}

law flight_safety_witness:
  {AuthFlightEntry.af_cs(af_run([F.Comes{"x"}, F.Found{0n, F.LoadExpired{}}, F.Comes{"x"}, F.Found{1n, F.LoadExpired{}}])) == [F.Cl{1n, "x", F.Waits{}}, F.Cl{0n, "x", F.Checks{}}] : List<&2, F.Cl>} &
  {af_live(1n, AuthFlightEntry.af_cs(af_run([F.Comes{"x"}, F.Found{0n, F.LoadExpired{}}, F.Comes{"x"}, F.Found{1n, F.LoadExpired{}}]))) == True{} : Bool} &
  {af_unwinds(F.Found{0n, F.CheckFresh{}}, 1n) == False{} : Bool} &
  {af_ends(1n, af_out(F.desk.step(af_run([F.Comes{"x"}, F.Found{0n, F.LoadExpired{}}, F.Comes{"x"}, F.Found{1n, F.LoadExpired{}}]), F.Found{0n, F.CheckFresh{}}))) == True{} : Bool}
