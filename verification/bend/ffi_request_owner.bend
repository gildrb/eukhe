import Base
import ./wire.bend as W
import ./request_owner.bend as R

def err() -> String:
  W.err("request_owner: malformed request")

def cut_tag(cut: R.Cut) -> Nat:
  match cut:
    case R.CutUndeclared{}:
      0n
    case R.CutCapped{}:
      1n
    case R.CutStopped{}:
      2n

def action_text(action: R.Action) -> String:
  match action:
    case R.Go{}:
      W.put_nat(0n, W.put_nat(0n, W.put_nat(0n, "")))
    case R.Retry{cut, next}:
      W.put_nat(1n, W.put_nat(cut_tag(cut), W.put_nat(next, "")))
    case R.End{cut}:
      W.put_nat(2n, W.put_nat(cut_tag(cut), W.put_nat(0n, "")))
    case R.Silent{}:
      W.put_nat(3n, W.put_nat(0n, W.put_nat(0n, "")))

def mode_of(tag: Nat) -> Maybe<&2, R.Mode>:
  match tag:
    case 0n:
      Some{R.Resume{}}
    case 1n:
      Some{R.Stop{}}
    case 2n+p:
      None{}

def dedup_of(tag: Nat) -> Maybe<&2, R.Dedup>:
  match tag:
    case 0n:
      Some{R.Undeclared{}}
    case 1n:
      Some{R.Lasting{}}
    case 2n+p:
      None{}

def finish(ok: Bool, mode: Maybe<&2, R.Mode>, dedup: Maybe<&2, R.Dedup>, sends: Nat, resends: Nat, attempt: Nat, max_retries: Nat) -> String:
  match ok:
    case True{}:
      match mode:
        case Some{m}:
          match dedup:
            case Some{dd}:
              action_text(R.decide(m, dd, sends, resends, attempt, max_retries))
            case None{}:
              err()
        case None{}:
          err()
    case False{}:
      err()

def parse_max(d: W.Dec<Nat>, mode: Maybe<&2, R.Mode>, dedup: Maybe<&2, R.Dedup>, sends: Nat, resends: Nat, attempt: Nat) -> String:
  match d:
    case W.Got{max_retries, rest}:
      finish(W.end(rest), mode, dedup, sends, resends, attempt, max_retries)
    case W.Bad{}:
      err()

def parse_attempt(d: W.Dec<Nat>, mode: Maybe<&2, R.Mode>, dedup: Maybe<&2, R.Dedup>, sends: Nat, resends: Nat) -> String:
  match d:
    case W.Got{attempt, rest}:
      parse_max(W.get_nat(rest), mode, dedup, sends, resends, attempt)
    case W.Bad{}:
      err()

def parse_resends(d: W.Dec<Nat>, mode: Maybe<&2, R.Mode>, dedup: Maybe<&2, R.Dedup>, sends: Nat) -> String:
  match d:
    case W.Got{resends, rest}:
      parse_attempt(W.get_nat(rest), mode, dedup, sends, resends)
    case W.Bad{}:
      err()

def parse_sends(d: W.Dec<Nat>, mode: Maybe<&2, R.Mode>, dedup: Maybe<&2, R.Dedup>) -> String:
  match d:
    case W.Got{sends, rest}:
      parse_resends(W.get_nat(rest), mode, dedup, sends)
    case W.Bad{}:
      err()

def parse_dedup(d: W.Dec<Nat>, mode: Maybe<&2, R.Mode>) -> String:
  match d:
    case W.Got{tag, rest}:
      parse_sends(W.get_nat(rest), mode, dedup_of(tag))
    case W.Bad{}:
      err()

def parse_mode(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{tag, rest}:
      parse_dedup(W.get_nat(rest), mode_of(tag))
    case W.Bad{}:
      err()

def ffi(input: String) -> String:
  parse_mode(W.get_nat(input))
