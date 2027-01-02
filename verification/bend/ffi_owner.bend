import Base
import ./wire.bend as W
import ./once.bend as Once
import ./owner.bend as O

def err() -> String:
  W.err("owner: malformed request")

def kind_of(tag: Nat) -> Maybe<&2, O.OKind>:
  match tag:
    case 0n:
      Some{O.KindWrite{}}
    case 1n:
      Some{O.KindEdit{}}
    case 2n:
      Some{O.KindGit{}}
    case 3n:
      Some{O.KindJob{}}
    case 4n:
      Some{O.KindSpawn{}}
    case 5n:
      Some{O.KindQueue{}}
    case 6n+p:
      None{}

def mode_of(tag: Nat) -> Maybe<&2, O.Mode>:
  match tag:
    case 0n:
      Some{O.ModeResume{}}
    case 1n:
      Some{O.ModeStop{}}
    case 2n+p:
      None{}

def queue_of(tag: Nat) -> Maybe<&2, O.QueueResult>:
  match tag:
    case 0n:
      Some{O.QueueAborted{}}
    case 1n:
      Some{O.QueueAlreadyPlaced{}}
    case 2n:
      Some{O.QueueSettled{}}
    case 3n:
      Some{O.QueueNotFound{}}
    case 4n+p:
      None{}

def flag_of(tag: Nat) -> Maybe<&2, Bool>:
  match tag:
    case 0n:
      Some{False{}}
    case 1n:
      Some{True{}}
    case 2n+p:
      None{}

def seen_tag(s: Once.Seen) -> Nat:
  match s:
    case Once.Dark{}:
      0n
    case Once.Landed{}:
      1n
    case Once.Clean{}:
      2n

def verdict_tag(v: Once.Verdict) -> Nat:
  match v:
    case Once.Skip{}:
      0n
    case Once.Launch{}:
      1n
    case Once.Adopt{}:
      2n
    case Once.Interrupt{}:
      3n
    case Once.Abandon{}:
      4n
    case Once.Settled{}:
      5n

def cause_tag(c: O.JobCause) -> Nat:
  match c:
    case O.CauseNone{}:
      0n
    case O.CauseNotRepeatSafe{}:
      1n
    case O.CauseRunStopped{}:
      2n

def job_out(a: O.JobAction) -> String:
  match a:
    case O.JobRan{}:
      W.put_nat(0n, W.put_nat(0n, ""))
    case O.JobNotRun{cause}:
      W.put_nat(1n, W.put_nat(cause_tag(cause), ""))

def spawn_tag(a: O.SpawnAction) -> Nat:
  match a:
    case O.ReuseSpawn{}:
      0n
    case O.OpenSaved{}:
      1n
    case O.CreateSpawn{}:
      2n
    case O.RejectSpawn{}:
      3n

def queue_tag(a: O.QueueAction) -> Nat:
  match a:
    case O.ContinueQueue{}:
      0n
    case O.RejectQueue{}:
      1n

def probe_finish(ok: Bool, mk: Maybe<&2, O.OKind>, ml: Maybe<&2, Bool>, mc: Maybe<&2, Bool>) -> String:
  match ok:
    case True{}:
      match mk:
        case Some{kind}:
          match ml:
            case Some{landed}:
              match mc:
                case Some{clean}:
                  W.put_nat(seen_tag(O.probe(kind, landed, clean)), "")
                case None{}:
                  err()
            case None{}:
              err()
        case None{}:
          err()
    case False{}:
      err()

def parse_probe_clean(mk: Maybe<&2, O.OKind>, ml: Maybe<&2, Bool>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{clean_tag, rest}:
      probe_finish(W.end(rest), mk, ml, flag_of(clean_tag))
    case W.Bad{}:
      err()

def parse_probe_landed(mk: Maybe<&2, O.OKind>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{landed_tag, rest}:
      parse_probe_clean(mk, flag_of(landed_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_probe(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{kind_tag, rest}:
      parse_probe_landed(kind_of(kind_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def restart_finish(
  ok: Bool,
  mk: Maybe<&2, O.OKind>,
  mm: Maybe<&2, O.Mode>,
  ms: Maybe<&2, Bool>,
  mc: Maybe<&2, Bool>,
  ml: Maybe<&2, Bool>,
  mcl: Maybe<&2, Bool>,
) -> String:
  match ok:
    case True{}:
      match mk:
        case Some{kind}:
          match mm:
            case Some{mode}:
              match ms:
                case Some{stored}:
                  match mc:
                    case Some{current}:
                      match ml:
                        case Some{landed}:
                          match mcl:
                            case Some{clean}:
                              W.put_nat(verdict_tag(O.restart(kind, mode, stored, current, landed, clean)), "")
                            case None{}:
                              err()
                        case None{}:
                          err()
                    case None{}:
                      err()
                case None{}:
                  err()
            case None{}:
              err()
        case None{}:
          err()
    case False{}:
      err()

def parse_restart_clean(
  mk: Maybe<&2, O.OKind>,
  mm: Maybe<&2, O.Mode>,
  ms: Maybe<&2, Bool>,
  mc: Maybe<&2, Bool>,
  ml: Maybe<&2, Bool>,
  d: W.Dec<Nat>,
) -> String:
  match d:
    case W.Got{clean_tag, rest}:
      restart_finish(W.end(rest), mk, mm, ms, mc, ml, flag_of(clean_tag))
    case W.Bad{}:
      err()

def parse_restart_landed(
  mk: Maybe<&2, O.OKind>,
  mm: Maybe<&2, O.Mode>,
  ms: Maybe<&2, Bool>,
  mc: Maybe<&2, Bool>,
  d: W.Dec<Nat>,
) -> String:
  match d:
    case W.Got{landed_tag, rest}:
      parse_restart_clean(mk, mm, ms, mc, flag_of(landed_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_restart_current(
  mk: Maybe<&2, O.OKind>,
  mm: Maybe<&2, O.Mode>,
  ms: Maybe<&2, Bool>,
  d: W.Dec<Nat>,
) -> String:
  match d:
    case W.Got{current_tag, rest}:
      parse_restart_landed(mk, mm, ms, flag_of(current_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_restart_stored(mk: Maybe<&2, O.OKind>, mm: Maybe<&2, O.Mode>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{stored_tag, rest}:
      parse_restart_current(mk, mm, flag_of(stored_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_restart_mode(mk: Maybe<&2, O.OKind>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{mode_tag, rest}:
      parse_restart_stored(mk, mode_of(mode_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_restart(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{kind_tag, rest}:
      parse_restart_mode(kind_of(kind_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def job_finish(ok: Bool, mm: Maybe<&2, O.Mode>, me: Maybe<&2, Bool>) -> String:
  match ok:
    case True{}:
      match mm:
        case Some{mode}:
          match me:
            case Some{exit}:
              job_out(O.job(mode, exit))
            case None{}:
              err()
        case None{}:
          err()
    case False{}:
      err()

def parse_job_exit(mm: Maybe<&2, O.Mode>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{exit_tag, rest}:
      job_finish(W.end(rest), mm, flag_of(exit_tag))
    case W.Bad{}:
      err()

def parse_job(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{mode_tag, rest}:
      parse_job_exit(mode_of(mode_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def spawn_finish(
  ok: Bool,
  ms: Maybe<&2, Bool>,
  md: Maybe<&2, Bool>,
  mr: Maybe<&2, Bool>,
  mv: Maybe<&2, Bool>,
) -> String:
  match ok:
    case True{}:
      match ms:
        case Some{spawned}:
          match md:
            case Some{done}:
              match mr:
                case Some{resident}:
                  match mv:
                    case Some{saved}:
                      W.put_nat(spawn_tag(O.spawn(spawned, done, resident, saved)), "")
                    case None{}:
                      err()
                case None{}:
                  err()
            case None{}:
              err()
        case None{}:
          err()
    case False{}:
      err()

def parse_spawn_saved(ms: Maybe<&2, Bool>, md: Maybe<&2, Bool>, mr: Maybe<&2, Bool>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{saved_tag, rest}:
      spawn_finish(W.end(rest), ms, md, mr, flag_of(saved_tag))
    case W.Bad{}:
      err()

def parse_spawn_resident(ms: Maybe<&2, Bool>, md: Maybe<&2, Bool>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{resident_tag, rest}:
      parse_spawn_saved(ms, md, flag_of(resident_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_spawn_done(ms: Maybe<&2, Bool>, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{done_tag, rest}:
      parse_spawn_resident(ms, flag_of(done_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def parse_spawn(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{spawned_tag, rest}:
      parse_spawn_done(flag_of(spawned_tag), W.get_nat(rest))
    case W.Bad{}:
      err()

def queue_finish(ok: Bool, mr: Maybe<&2, O.QueueResult>) -> String:
  match ok:
    case True{}:
      match mr:
        case Some{result}:
          W.put_nat(queue_tag(O.queue(result)), "")
        case None{}:
          err()
    case False{}:
      err()

def parse_queue(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{result_tag, rest}:
      queue_finish(W.end(rest), queue_of(result_tag))
    case W.Bad{}:
      err()

def dispatch(tag: Nat, rest: String) -> String:
  match tag:
    case 0n:
      parse_probe(W.get_nat(rest))
    case 1n:
      parse_restart(W.get_nat(rest))
    case 2n:
      parse_job(W.get_nat(rest))
    case 3n:
      parse_spawn(W.get_nat(rest))
    case 4n:
      parse_queue(W.get_nat(rest))
    case 5n+p:
      err()

def read_tag(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{tag, rest}:
      dispatch(tag, rest)
    case W.Bad{}:
      err()

def ffi(input: String) -> String:
  read_tag(W.get_nat(input))
