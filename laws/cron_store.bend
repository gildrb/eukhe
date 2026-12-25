import Base
import ../bend/cron.bend as Cr
import ../bend/cron_store.bend as CS

def pause_min_spec(k: Nat) -> Nat:
  match k:
    case 0n:
      2n
    case 1n:
      2n
    case 2n:
      4n
    case 3n:
      8n
    case 4n:
      16n
    case 5n:
      32n
    case 6n+r:
      60n

def cap_spec() -> Nat:
  8n

def next_spec(p: CS.Plan, +now: Nat) -> CS.Next:
  match p:
    case CS.POnce{}:
      CS.NNone{}
    case CS.PEvery{ms}:
      CS.NAt{Nat.add(now, ms)}
    case CS.PRule{}:
      CS.NRoll{}

def once_spec(p: CS.Plan) -> Bool:
  match p:
    case CS.POnce{}:
      True{}
    case CS.PEvery{ms}:
      False{}
    case CS.PRule{}:
      False{}

def next_of_spec(m: Maybe<&2, Nat>) -> CS.Next:
  match m:
    case None{}:
      CS.NNone{}
    case Some{n}:
      CS.NAt{n}

def take_spec.due(le: Bool, claimed: Bool, p: CS.Plan, +now: Nat) -> CS.Took:
  match le:
    case False{}:
      CS.Keep{}
    case True{}:
      match claimed:
        case True{}:
          CS.Roll{next_spec(p, now)}
        case False{}:
          CS.Claimed{next_spec(p, now)}

def take_spec(f: CS.Fact, claimed: Bool, +due: Nat, +now: Nat) -> CS.Took:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          match nx:
            case None{}:
              CS.Keep{}
            case Some{n}:
              take_spec.due(Nat.is_le(n, due), claimed, p, now)
        case Cr.Paused{}:
          CS.Keep{}
        case Cr.Finished{}:
          CS.Keep{}
        case Cr.Cancelled{}:
          CS.Keep{}

def clear_spec(w: CS.Who) -> Bool:
  match w:
    case CS.Mine{running}:
      match running:
        case True{}:
          False{}
        case False{}:
          True{}
    case CS.Theirs{dead}:
      dead

def recover_spec.on(st: Cr.Status, once: Bool, nx: Maybe<&2, Nat>) -> CS.Back:
  match st:
    case Cr.Active{}:
      match once:
        case True{}:
          CS.Refire{}
        case False{}:
          CS.Interrupted{Cr.Active{}, nx}
    case Cr.Paused{}:
      CS.Kept{}
    case Cr.Finished{}:
      CS.Kept{}
    case Cr.Cancelled{}:
      CS.Kept{}

def recover_spec(f: CS.Fact, cleared: Bool) -> CS.Back:
  match f:
    case CS.Fact{st, p, nx, k}:
      match cleared:
        case False{}:
          CS.Kept{}
        case True{}:
          recover_spec.on(st, once_spec(p), nx)

def later_spec.pick(b: Bool, n: Nat, w: Nat) -> Nat:
  match b:
    case True{}:
      w
    case False{}:
      n

def later_spec(nx: Maybe<&2, Nat>, +w: Nat) -> Nat:
  match nx:
    case None{}:
      w
    case Some{+n}:
      later_spec.pick(Nat.is_lt(n, w), n, w)

def finish_spec.fail(under: Bool, nx: Maybe<&2, Nat>, +k: Nat, +now: Nat, +u: Nat) -> CS.Fin:
  match under:
    case True{}:
      CS.Ran{Cr.Active{}, CS.NAt{later_spec(nx, Nat.add(now, Nat.mul(pause_min_spec(k), u)))}, k}
    case False{}:
      CS.Ran{Cr.Paused{}, CS.NNone{}, k}

def finish_spec.on(failed: Bool, ran: Bool, once: Bool, p: CS.Plan, nx: Maybe<&2, Nat>, +k: Nat, +now: Nat, +u: Nat) -> CS.Fin:
  match failed:
    case True{}:
      match once:
        case True{}:
          CS.Ran{Cr.Finished{}, CS.NNone{}, 1n+k}
        case False{}:
          finish_spec.fail(Nat.is_lt(1n+k, cap_spec()), nx, 1n+k, now, u)
    case False{}:
      match ran:
        case True{}:
          match once:
            case True{}:
              CS.Ran{Cr.Finished{}, CS.NNone{}, 0n}
            case False{}:
              CS.Ran{Cr.Active{}, next_of_spec(nx), 0n}
        case False{}:
          match once:
            case True{}:
              CS.Skipped{Cr.Finished{}, CS.NNone{}, k}
            case False{}:
              CS.Skipped{Cr.Active{}, next_spec(p, now), k}

def finish_spec(+u: Nat, f: CS.Fact, ran: Bool, failed: Bool, +now: Nat) -> CS.Fin:
  match f:
    case CS.Fact{st, +p, nx, k}:
      match st:
        case Cr.Active{}:
          finish_spec.on(failed, ran, once_spec(p), p, nx, k, now, u)
        case Cr.Paused{}:
          CS.Untouched{}
        case Cr.Finished{}:
          CS.Untouched{}
        case Cr.Cancelled{}:
          CS.Untouched{}

def cancel_spec(f: CS.Fact) -> CS.Cut:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Cancelled{}:
          CS.Same{}
        case Cr.Active{}:
          CS.Cut{Cr.Cancelled{}, None{}}
        case Cr.Paused{}:
          CS.Cut{Cr.Cancelled{}, None{}}
        case Cr.Finished{}:
          CS.Cut{Cr.Cancelled{}, None{}}

def resume_spec.plan(p: CS.Plan, +now: Nat) -> CS.Again:
  match p:
    case CS.POnce{}:
      CS.NotRecurring{}
    case CS.PEvery{ms}:
      CS.Resumed{Cr.Active{}, CS.NAt{Nat.add(now, ms)}, 0n}
    case CS.PRule{}:
      CS.Resumed{Cr.Active{}, CS.NRoll{}, 0n}

def resume_spec(f: CS.Fact, +now: Nat) -> CS.Again:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          resume_spec.plan(p, now)
        case Cr.Paused{}:
          resume_spec.plan(p, now)
        case Cr.Finished{}:
          CS.Ended{}
        case Cr.Cancelled{}:
          CS.Ended{}

def pause_spec(f: CS.Fact) -> CS.Cut:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Finished{}:
          CS.Same{}
        case Cr.Cancelled{}:
          CS.Same{}
        case Cr.Active{}:
          CS.Cut{Cr.Paused{}, None{}}
        case Cr.Paused{}:
          CS.Cut{Cr.Paused{}, None{}}

def stop_spec(f: CS.Fact) -> CS.Cut:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Finished{}:
          CS.Same{}
        case Cr.Cancelled{}:
          CS.Same{}
        case Cr.Active{}:
          CS.Cut{Cr.Cancelled{}, None{}}
        case Cr.Paused{}:
          CS.Cut{Cr.Cancelled{}, None{}}

def halt_spec(f: CS.Fact, how: CS.Halt) -> CS.Cut:
  match how:
    case CS.HPause{}:
      pause_spec(f)
    case CS.HStop{}:
      stop_spec(f)
    case CS.HDelete{}:
      CS.Cut{Cr.Cancelled{}, None{}}

def edit_spec.live(paused: Bool, nx: Maybe<&2, Nat>, at: Maybe<&2, Nat>) -> CS.Edit:
  match paused:
    case True{}:
      match at:
        case None{}:
          CS.Edited{Cr.Paused{}, nx}
        case Some{a}:
          CS.Edited{Cr.Paused{}, None{}}
    case False{}:
      match at:
        case None{}:
          CS.Edited{Cr.Active{}, nx}
        case Some{a}:
          CS.Edited{Cr.Active{}, Some{a}}

def edit_spec(f: CS.Fact, at: Maybe<&2, Nat>) -> CS.Edit:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Finished{}:
          CS.Locked{}
        case Cr.Cancelled{}:
          CS.Locked{}
        case Cr.Active{}:
          edit_spec.live(False{}, nx, at)
        case Cr.Paused{}:
          edit_spec.live(True{}, nx, at)

def make_spec(at: Nat) -> CS.Made:
  CS.Made{Cr.Active{}, at, 0n}

def open_spec(update: Bool) -> Bool:
  match update:
    case True{}:
      True{}
    case False{}:
      False{}

law cron_open_exact:
  for +b: Bool
  {CS.open(b) == open_spec(b) : Bool}
