import Base
import ../../bend/tool_call.bend as Tc

def gate_spec(q: Tc.Gate) -> Tc.Go:
  match q:
    case Tc.Enter{found, tool}:
      match found tool:
        case True{} Tc.Offered{r}:
          Tc.Run{}
        case True{} Tc.Gone{}:
          Tc.Unavailable{}
        case False{} Tc.Offered{r}:
          Tc.Missing{}
        case False{} Tc.Gone{}:
          Tc.Missing{}
    case Tc.Recover{found, stored, tool}:
      match found stored tool:
        case True{} Tc.Safe{} Tc.Offered{Tc.Safe{}}:
          Tc.Rerun{}
        case True{} Tc.Safe{} Tc.Offered{Tc.Unsafe{}}:
          Tc.Interrupted{}
        case True{} Tc.Safe{} Tc.Gone{}:
          Tc.Interrupted{}
        case True{} Tc.Unsafe{} Tc.Offered{p}:
          Tc.Interrupted{}
        case True{} Tc.Unsafe{} Tc.Gone{}:
          Tc.Interrupted{}
        case False{} s t:
          Tc.Missing{}
    case Tc.Stop{found, restart, intent}:
      match found restart intent:
        case True{} False{} i:
          Tc.Aborted{}
        case True{} True{} True{}:
          Tc.Interrupted{}
        case True{} True{} False{}:
          Tc.Abandoned{}
        case False{} x i:
          Tc.Missing{}

type Phase is Data:
  NoTask{}
  AtCall{}
  AtExecute{q: Tc.Replay}
  Settled{q: Maybe<&2, Tc.Replay>}

type World is Data:
  Wd{committed: Bool, phase: Phase, running: Bool, effects: Nat, settles: Nat, early: Nat}

type Ev is Data:
  Delta{}
  Commit{}
  Start{tool: Tc.Now}
  Finish{}
  Crash{}
  Abort{restart: Bool}

def w0() -> World:
  Wd{False{}, NoTask{}, False{}, 0n, 0n, 0n}

def early(w: World) -> Nat:
  match w:
    case Wd{c, ph, r, n, s, x}:
      x

def effects(w: World) -> Nat:
  match w:
    case Wd{c, ph, r, n, s, x}:
      n

def settles(w: World) -> Nat:
  match w:
    case Wd{c, ph, r, n, s, x}:
      s

def intent_of(ph: Phase) -> Maybe<&2, Tc.Replay>:
  match ph:
    case NoTask{}:
      None{}
    case AtCall{}:
      None{}
    case AtExecute{q}:
      Some{q}
    case Settled{q}:
      q

def safe_intent(w: World) -> Bool:
  match w:
    case Wd{c, ph, r, n, s, x}:
      match ph:
        case NoTask{}:
          False{}
        case AtCall{}:
          False{}
        case AtExecute{q}:
          match q:
            case Tc.Safe{}:
              True{}
            case Tc.Unsafe{}:
              False{}
        case Settled{q}:
          match q:
            case None{}:
              False{}
            case Some{p}:
              match p:
                case Tc.Safe{}:
                  True{}
                case Tc.Unsafe{}:
                  False{}

def policy(tool: Tc.Now) -> Tc.Replay:
  match tool:
    case Tc.Gone{}:
      Tc.Unsafe{}
    case Tc.Offered{r}:
      r

def early_add(c: Bool, x: Nat) -> Nat:
  match c:
    case True{}:
      x
    case False{}:
      1n+x

def commits(es: List<&2, Ev>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Delta{}:
          commits(rest)
        case Commit{}:
          True{}
        case Start{t}:
          commits(rest)
        case Finish{}:
          commits(rest)
        case Crash{}:
          commits(rest)
        case Abort{x}:
          commits(rest)
