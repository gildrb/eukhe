import Base
import ../base/logic/logic.bend as Logic
import ../../bend/auth_flight.bend as F
import ../../laws/auth_flight/entry.bend as S
import ../../laws/auth_flight/desk.bend as AuthFlightDesk
import ../../laws/auth_flight/safety.bend as SS
import ./base/entry.bend as LAE
import ./base/frame.bend as FR

def pfm.H(a: F.At, r: F.DRes, +k: Nat, +p: String, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat) -> Type:
  &act: F.Act -> {r == F.DRes{F.Desk{AuthFlightDesk.af_moved(k, p, act, pre, post), n}, F.Acts{[F.To{k, act}]}} : F.DRes}

def pfm.G(+a: F.At, +fd: F.Fd, +k: Nat, +p: String, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat) -> Type:
  pfm.H(a, F.found.fit(Nat.is_eq(F.At.tag(a), F.Fd.tag(fd)), fd, k, p, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n), k, p, pre, post, n)

def pfm.done(+k: Nat, +p: String, +a: F.At, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat, nl: {SS.af_live(k, pre) == False{} : Bool}) -> pfm.H(a, F.DRes{F.Desk{F.cut(k, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), n}, F.Acts{[F.To{k, F.DoDone{}}]}}, k, p, pre, post, n):
  (F.DoDone{}, Equal.cong(List<&2, F.Cl>, F.DRes, r => F.DRes{F.Desk{r, n}, F.Acts{[F.To{k, F.DoDone{}}]}}, F.cut(k, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), List.append(&2, F.Cl, pre, post), FR.fr.cut(k, pre, p, a, post, nl)))

def pfm.set(+k: Nat, +p: String, +a: F.At, +a2: F.At, +act: F.Act, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat, nl: {SS.af_live(k, pre) == False{} : Bool}, e: {AuthFlightDesk.af_moved(k, p, act, pre, post) == List.append(&2, F.Cl, pre, F.Cl{k, p, a2} <> post) : List<&2, F.Cl>}) -> pfm.H(a, F.DRes{F.Desk{F.set(k, a2, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), n}, F.Acts{[F.To{k, act}]}}, k, p, pre, post, n):
  (act, Equal.cong(List<&2, F.Cl>, F.DRes, r => F.DRes{F.Desk{r, n}, F.Acts{[F.To{k, act}]}}, F.set(k, a2, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), AuthFlightDesk.af_moved(k, p, act, pre, post), Equal.trans(List<&2, F.Cl>, F.set(k, a2, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), List.append(&2, F.Cl, pre, F.Cl{k, p, a2} <> post), AuthFlightDesk.af_moved(k, p, act, pre, post), FR.fr.set(k, a2, pre, p, a, post, nl), Equal.sym(List<&2, F.Cl>, AuthFlightDesk.af_moved(k, p, act, pre, post), List.append(&2, F.Cl, pre, F.Cl{k, p, a2} <> post), e))))

def pfm.board(fl: Bool, +k: Nat, +p: String, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat, nl: {SS.af_live(k, pre) == False{} : Bool}) -> pfm.H(F.Loads{}, F.board(fl, k, List.append(&2, F.Cl, pre, F.Cl{k, p, F.Loads{}} <> post), n), k, p, pre, post, n):
  match fl:
    case True{}:
      pfm.set(k, p, F.Loads{}, F.Waits{}, F.DoWait{}, pre, post, n, nl, {==})
    case False{}:
      pfm.set(k, p, F.Loads{}, F.Checks{}, F.DoCheck{}, pre, post, n, nl, {==})

def pfm.fit(a: F.At, fd: F.Fd, +k: Nat, +p: String, +pre: List<&2, F.Cl>, +post: List<&2, F.Cl>, +n: Nat, nl: {SS.af_live(k, pre) == False{} : Bool}, answers: {AuthFlightDesk.af_answers(AuthFlightDesk.af_place_act(a), fd) == True{} : Bool}, stays: {S.af_lands(a, fd) == False{} : Bool}) -> pfm.G(a, fd, k, p, pre, post, n):
  match a:
    case F.Loads{}:
      match fd:
        case F.LoadFresh{}:
          pfm.done(k, p, F.Loads{}, pre, post, n, nl)
        case F.LoadExpired{}:
          pfm.board(F.inflight(p, List.append(&2, F.Cl, pre, F.Cl{k, p, F.Loads{}} <> post)), k, p, pre, post, n, nl)
        case F.LoadFailed{}:
          pfm.done(k, p, F.Loads{}, pre, post, n, nl)
        case F.CheckFresh{}:
          Logic.absurd(pfm.G(F.Loads{}, F.CheckFresh{}, k, p, pre, post, n), answers)
        case F.CheckExpired{}:
          Logic.absurd(pfm.G(F.Loads{}, F.CheckExpired{}, k, p, pre, post, n), answers)
        case F.FetchOk{}:
          Logic.absurd(pfm.G(F.Loads{}, F.FetchOk{}, k, p, pre, post, n), answers)
        case F.FetchFailed{}:
          Logic.absurd(pfm.G(F.Loads{}, F.FetchFailed{}, k, p, pre, post, n), answers)
        case F.Stored{}:
          Logic.absurd(pfm.G(F.Loads{}, F.Stored{}, k, p, pre, post, n), answers)
    case F.Checks{}:
      match fd:
        case F.LoadFresh{}:
          Logic.absurd(pfm.G(F.Checks{}, F.LoadFresh{}, k, p, pre, post, n), answers)
        case F.LoadExpired{}:
          Logic.absurd(pfm.G(F.Checks{}, F.LoadExpired{}, k, p, pre, post, n), answers)
        case F.LoadFailed{}:
          Logic.absurd(pfm.G(F.Checks{}, F.LoadFailed{}, k, p, pre, post, n), answers)
        case F.CheckFresh{}:
          Logic.absurd_true(pfm.G(F.Checks{}, F.CheckFresh{}, k, p, pre, post, n), stays)
        case F.CheckExpired{}:
          pfm.set(k, p, F.Checks{}, F.Fetches{}, F.DoFetch{}, pre, post, n, nl, {==})
        case F.FetchOk{}:
          Logic.absurd(pfm.G(F.Checks{}, F.FetchOk{}, k, p, pre, post, n), answers)
        case F.FetchFailed{}:
          Logic.absurd(pfm.G(F.Checks{}, F.FetchFailed{}, k, p, pre, post, n), answers)
        case F.Stored{}:
          Logic.absurd(pfm.G(F.Checks{}, F.Stored{}, k, p, pre, post, n), answers)
    case F.Fetches{}:
      match fd:
        case F.LoadFresh{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.LoadFresh{}, k, p, pre, post, n), answers)
        case F.LoadExpired{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.LoadExpired{}, k, p, pre, post, n), answers)
        case F.LoadFailed{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.LoadFailed{}, k, p, pre, post, n), answers)
        case F.CheckFresh{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.CheckFresh{}, k, p, pre, post, n), answers)
        case F.CheckExpired{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.CheckExpired{}, k, p, pre, post, n), answers)
        case F.FetchOk{}:
          pfm.set(k, p, F.Fetches{}, F.Stores{}, F.DoStore{}, pre, post, n, nl, {==})
        case F.FetchFailed{}:
          Logic.absurd_true(pfm.G(F.Fetches{}, F.FetchFailed{}, k, p, pre, post, n), stays)
        case F.Stored{}:
          Logic.absurd(pfm.G(F.Fetches{}, F.Stored{}, k, p, pre, post, n), answers)
    case F.Stores{}:
      match fd:
        case F.LoadFresh{}:
          Logic.absurd(pfm.G(F.Stores{}, F.LoadFresh{}, k, p, pre, post, n), answers)
        case F.LoadExpired{}:
          Logic.absurd(pfm.G(F.Stores{}, F.LoadExpired{}, k, p, pre, post, n), answers)
        case F.LoadFailed{}:
          Logic.absurd(pfm.G(F.Stores{}, F.LoadFailed{}, k, p, pre, post, n), answers)
        case F.CheckFresh{}:
          Logic.absurd(pfm.G(F.Stores{}, F.CheckFresh{}, k, p, pre, post, n), answers)
        case F.CheckExpired{}:
          Logic.absurd(pfm.G(F.Stores{}, F.CheckExpired{}, k, p, pre, post, n), answers)
        case F.FetchOk{}:
          Logic.absurd(pfm.G(F.Stores{}, F.FetchOk{}, k, p, pre, post, n), answers)
        case F.FetchFailed{}:
          Logic.absurd(pfm.G(F.Stores{}, F.FetchFailed{}, k, p, pre, post, n), answers)
        case F.Stored{}:
          Logic.absurd_true(pfm.G(F.Stores{}, F.Stored{}, k, p, pre, post, n), stays)
    case F.Waits{}:
      match fd:
        case F.LoadFresh{}:
          Logic.absurd(pfm.G(F.Waits{}, F.LoadFresh{}, k, p, pre, post, n), answers)
        case F.LoadExpired{}:
          Logic.absurd(pfm.G(F.Waits{}, F.LoadExpired{}, k, p, pre, post, n), answers)
        case F.LoadFailed{}:
          Logic.absurd(pfm.G(F.Waits{}, F.LoadFailed{}, k, p, pre, post, n), answers)
        case F.CheckFresh{}:
          Logic.absurd(pfm.G(F.Waits{}, F.CheckFresh{}, k, p, pre, post, n), answers)
        case F.CheckExpired{}:
          Logic.absurd(pfm.G(F.Waits{}, F.CheckExpired{}, k, p, pre, post, n), answers)
        case F.FetchOk{}:
          Logic.absurd(pfm.G(F.Waits{}, F.FetchOk{}, k, p, pre, post, n), answers)
        case F.FetchFailed{}:
          Logic.absurd(pfm.G(F.Waits{}, F.FetchFailed{}, k, p, pre, post, n), answers)
        case F.Stored{}:
          Logic.absurd(pfm.G(F.Waits{}, F.Stored{}, k, p, pre, post, n), answers)

def AuthFlightDesk.flight_found_moves(pre, post, n, k, p, a, first, fd, answers, stays):
  +nl = first
  %Equal.sym(Maybe<&2, F.Cl>, F.find(k, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post)), Some{F.Cl{k, p, a}}, FR.fr.find(k, pre, p, a, post, nl)) : pfm.H(a, F.found(_, fd, k, List.append(&2, F.Cl, pre, F.Cl{k, p, a} <> post), n), k, p, pre, post, n)
  pfm.fit(a, fd, k, p, pre, post, n, nl, answers, stays)
