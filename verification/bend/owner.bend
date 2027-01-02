import Base
import ./once.bend as O

type OKind is Data:
  KindWrite{}
  KindEdit{}
  KindGit{}
  KindJob{}
  KindSpawn{}
  KindQueue{}

type Mode is Data:
  ModeResume{}
  ModeStop{}

type JobCause is Data:
  CauseNone{}
  CauseNotRepeatSafe{}
  CauseRunStopped{}

type JobAction is Data:
  JobRan{}
  JobNotRun{cause: JobCause}

type SpawnAction is Data:
  ReuseSpawn{}
  OpenSaved{}
  CreateSpawn{}
  RejectSpawn{}

type QueueResult is Data:
  QueueAborted{}
  QueueAlreadyPlaced{}
  QueueSettled{}
  QueueNotFound{}

type QueueAction is Data:
  ContinueQueue{}
  RejectQueue{}

def write_seen(landed: Bool, clean: Bool) -> O.Seen:
  match landed:
    case True{}:
      O.Landed{}
    case False{}:
      match clean:
        case True{}:
          O.Clean{}
        case False{}:
          O.Dark{}

def probe(kind: OKind, landed: Bool, clean: Bool) -> O.Seen:
  match kind:
    case KindWrite{}:
      write_seen(landed, clean)
    case KindEdit{}:
      write_seen(landed, clean)
    case KindGit{}:
      write_seen(landed, False{})
    case KindJob{}:
      write_seen(landed, False{})
    case KindSpawn{}:
      write_seen(landed, False{})
    case KindQueue{}:
      write_seen(landed, False{})

def repeat(stored: Bool, current: Bool) -> O.Policy:
  match stored:
    case True{}:
      match current:
        case True{}:
          O.Safe{}
        case False{}:
          O.Never{}
    case False{}:
      O.Never{}

def policy(kind: OKind, stored: Bool, current: Bool) -> O.Policy:
  match kind:
    case KindWrite{}:
      repeat(stored, current)
    case KindEdit{}:
      O.Never{}
    case KindGit{}:
      O.Never{}
    case KindJob{}:
      O.Never{}
    case KindSpawn{}:
      O.Never{}
    case KindQueue{}:
      O.Never{}

def once_mode(mode: Mode) -> O.Mode:
  match mode:
    case ModeResume{}:
      O.Resume{}
    case ModeStop{}:
      O.Stop{}

def restart(+kind: OKind, mode: Mode, stored: Bool, current: Bool, landed: Bool, clean: Bool) -> O.Verdict:
  O.recover(O.Running{0n}, probe(kind, landed, clean), once_mode(mode), policy(kind, stored, current))

def job(mode: Mode, exit: Bool) -> JobAction:
  match mode:
    case ModeResume{}:
      match exit:
        case True{}:
          JobRan{}
        case False{}:
          JobNotRun{CauseNotRepeatSafe{}}
    case ModeStop{}:
      match exit:
        case True{}:
          JobRan{}
        case False{}:
          JobNotRun{CauseRunStopped{}}

def spawn(spawned: Bool, done: Bool, resident: Bool, saved: Bool) -> SpawnAction:
  match spawned:
    case True{}:
      ReuseSpawn{}
    case False{}:
      match done:
        case True{}:
          RejectSpawn{}
        case False{}:
          match resident:
            case True{}:
              ReuseSpawn{}
            case False{}:
              match saved:
                case True{}:
                  OpenSaved{}
                case False{}:
                  CreateSpawn{}

def queue(result: QueueResult) -> QueueAction:
  match result:
    case QueueAborted{}:
      ContinueQueue{}
    case QueueAlreadyPlaced{}:
      RejectQueue{}
    case QueueSettled{}:
      RejectQueue{}
    case QueueNotFound{}:
      RejectQueue{}
