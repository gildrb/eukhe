import Base
import ../../../bend/auth_flight.bend as F
import ../../../laws/auth_flight/entry.bend as S

def af_set.pick(hit: Bool, x: F.Cl, +a: F.At, t: List<&2, F.Cl>, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      match x:
        case F.Cl{j, p, o}:
          F.Cl{j, p, a} <> t
    case False{}:
      x <> r

def af_set(+k: Nat, +a: F.At, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case x <> +t:
      match x:
        case F.Cl{+j, +p, +o}:
          af_set.pick(Nat.is_eq(j, k), F.Cl{j, p, o}, a, t, af_set(k, a, t))

def af_cut.pick(hit: Bool, x: F.Cl, t: List<&2, F.Cl>, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      t
    case False{}:
      x <> r

def af_cut(+k: Nat, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case x <> +t:
      match x:
        case F.Cl{+j, +p, +o}:
          af_cut.pick(Nat.is_eq(j, k), F.Cl{j, p, o}, t, af_cut(k, t))

def af_unwait.pick(hit: Bool, x: F.Cl, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      r
    case False{}:
      x <> r

def af_unwait(+p: String, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_unwait.pick(S.af_waits(p, x), x, af_unwait(p, t))

def af_wake.pick(hit: Bool, x: F.Cl, +a: F.Act, r: List<&2, F.To>) -> List<&2, F.To>:
  match hit:
    case True{}:
      match x:
        case F.Cl{j, q, o}:
          F.To{j, a} <> r
    case False{}:
      r

def af_wake(+p: String, +a: F.Act, cs: List<&2, F.Cl>) -> List<&2, F.To>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_wake.pick(S.af_waits(p, x), x, a, af_wake(p, a, t))

def af_joined(+p: String, cs: List<&2, F.Cl>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case +x <> t:
      Nat.add(S.af_bit(S.af_waits(p, x)), af_joined(p, t))

def af_land(+k: Nat, +p: String, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  +rest = af_cut(k, cs)
  F.DRes{F.Desk{af_unwait(p, rest), n}, F.Acts{F.To{k, F.DoDone{}} <> af_wake(p, F.DoDone{}, rest)}}

def af_board(fl: Bool, +k: Nat, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  match fl:
    case True{}:
      F.DRes{F.Desk{af_set(k, F.Waits{}, cs), n}, F.Acts{[F.To{k, F.DoWait{}}]}}
    case False{}:
      F.DRes{F.Desk{af_set(k, F.Checks{}, cs), n}, F.Acts{[F.To{k, F.DoCheck{}}]}}

def af_found(fd: F.Fd, +k: Nat, +p: String, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match fd:
    case F.LoadFresh{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{[F.To{k, F.DoDone{}}]}}
    case F.LoadExpired{}:
      af_board(S.af_inflight(p, cs), k, cs, n)
    case F.LoadFailed{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{[F.To{k, F.DoDone{}}]}}
    case F.CheckFresh{}:
      af_land(k, p, cs, n)
    case F.CheckExpired{}:
      F.DRes{F.Desk{af_set(k, F.Fetches{}, cs), n}, F.Acts{[F.To{k, F.DoFetch{}}]}}
    case F.FetchOk{}:
      F.DRes{F.Desk{af_set(k, F.Stores{}, cs), n}, F.Acts{[F.To{k, F.DoStore{}}]}}
    case F.FetchFailed{}:
      af_land(k, p, cs, n)
    case F.Stored{}:
      af_land(k, p, cs, n)

def af_found_fit(fit: Bool, fd: F.Fd, +k: Nat, +p: String, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match fit:
    case True{}:
      af_found(fd, k, p, cs, n)
    case False{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}

def af_found_at(m: Maybe<&2, F.Cl>, +fd: F.Fd, +k: Nat, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match m:
    case None{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}
    case Some{x}:
      match x:
        case F.Cl{j, p, a}:
          af_found_fit(S.af_takes(a, fd), fd, k, p, cs, n)

def af_unwind_lead(lead: Bool, +k: Nat, +p: String, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  match lead:
    case True{}:
      +rest = af_cut(k, cs)
      F.DRes{F.Desk{af_unwait(p, rest), n}, F.Acts{af_wake(p, F.DoFail{S.af_gone(p)}, rest)}}
    case False{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{Nil{}}}

def af_unwind_at(m: Maybe<&2, F.Cl>, +k: Nat, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match m:
    case None{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}
    case Some{x}:
      match x:
        case F.Cl{j, p, a}:
          af_unwind_lead(S.af_leads(a), k, p, cs, n)

def af_joiners(fl: Bool, +p: String, cs: List<&2, F.Cl>) -> Maybe<&2, Nat>:
  match fl:
    case True{}:
      Some{af_joined(p, cs)}
    case False{}:
      None{}

def af_desk(d: F.Desk, e: F.DEv) -> F.DRes:
  match d:
    case F.Desk{+cs, +n}:
      match e:
        case F.Comes{p}:
          F.DRes{F.Desk{F.Cl{n, p, F.Loads{}} <> cs, 1n+n}, F.Acts{[F.To{n, F.DoLoad{}}]}}
        case F.Found{+k, fd}:
          af_found_at(S.af_find(k, cs), fd, k, cs, n)
        case F.Unwinds{+k}:
          af_unwind_at(S.af_find(k, cs), k, cs, n)
        case F.Joiners{+p}:
          F.DRes{F.Desk{cs, n}, F.Joined{af_joiners(S.af_inflight(p, cs), p, cs)}}
