import Base
import ./wire.bend as W
import ./trial_winner.bend as T

def malformed() -> String:
  W.err("trial_winner: malformed request")

def answer(action: T.Action) -> String:
  match action:
    case T.KeepGain{}:
      W.put_nat(0n, "")
    case T.ReplaceGain{}:
      W.put_nat(1n, "")
    case T.TieGain{}:
      W.put_nat(2n, "")
    case T.RejectGain{}:
      W.put_nat(3n, "")
    case T.ReportGain{}:
      W.put_nat(4n, "")
    case T.ConfirmLeader{}:
      W.put_nat(5n, "")

def observe(s: T.Standing, tag: Nat) -> String:
  match tag:
    case 0n:
      answer(T.decide(s, T.SkipGain{}))
    case 1n:
      answer(T.decide(s, T.FirstGain{}))
    case 2n:
      answer(T.decide(s, T.CompareGain{LT{}}))
    case 3n:
      answer(T.decide(s, T.CompareGain{EQ{}}))
    case 4n:
      answer(T.decide(s, T.CompareGain{GT{}}))
    case 5n:
      answer(T.decide(s, T.ConfirmGain{False{}}))
    case 6n:
      answer(T.decide(s, T.ConfirmGain{True{}}))
    case 7n:
      answer(T.decide(s, T.FinishBatch{}))
    case 8n+rest:
      malformed()

def dispatch(state: Nat, tag: Nat) -> String:
  match state:
    case 0n:
      observe(T.NoGain{}, tag)
    case 1n:
      observe(T.UniqueGain{}, tag)
    case 2n:
      observe(T.TiedGain{}, tag)
    case 3n+rest:
      malformed()

def event(state: Nat, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{tag, SNil{}}:
      dispatch(state, tag)
    case _:
      malformed()

def standing(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{state, rest}:
      event(state, W.get_nat(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  standing(W.get_nat(input))
