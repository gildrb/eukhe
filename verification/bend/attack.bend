import Base
import ./verify.bend as V
import ./strength.bend as St

type Outcome is Data:
  Survived{}
  Clean{}
  Unrun{}

type Finding is Data:
  Counterexample{}
  Tested{outcome: Outcome}

type Run is Data:
  Run{ran: Bool, passes: Bool, differs: Bool, agrees: Maybe<&2, Bool>}

def outcome.verdict(survives: Bool) -> Outcome:
  match survives:
    case True{}:
      Survived{}
    case False{}:
      Clean{}

def outcome.judged(agrees: Maybe<&2, Bool>) -> Outcome:
  match agrees:
    case None{}:
      Unrun{}
    case Some{yes}:
      outcome.verdict(yes)

def outcome.wrong(wrong: Bool, agrees: Maybe<&2, Bool>) -> Outcome:
  match wrong:
    case True{}:
      outcome.judged(agrees)
    case False{}:
      Clean{}

def outcome.ran(passes: Bool, differs: Bool, agrees: Maybe<&2, Bool>) -> Outcome:
  outcome.wrong(Bool.and(passes, differs), agrees)

def outcome(r: Run) -> Outcome:
  match r:
    case Run{ran, passes, differs, agrees}:
      match ran:
        case True{}:
          outcome.ran(passes, differs, agrees)
        case False{}:
          Unrun{}

def finding.real(o: Outcome) -> Finding:
  match o:
    case Survived{}:
      Counterexample{}
    case Clean{}:
      Tested{Clean{}}
    case Unrun{}:
      Tested{Unrun{}}

def finding(real: Bool, r: Run) -> Finding:
  match real:
    case False{}:
      Tested{outcome(r)}
    case True{}:
      match r:
        case Run{ran, passes, replacement, agrees}:
          finding.real(outcome(Run{ran, passes, True{}, agrees}))

def is_survived(o: Outcome) -> Bool:
  match o:
    case Survived{}:
      True{}
    case Clean{}:
      False{}
    case Unrun{}:
      False{}

def is_clean(o: Outcome) -> Bool:
  match o:
    case Survived{}:
      False{}
    case Clean{}:
      True{}
    case Unrun{}:
      False{}

def survived(os: List<&2, Outcome>) -> Bool:
  match os:
    case Nil{}:
      False{}
    case Con{o, t}:
      Bool.or(is_survived(o), survived(t))

def cleans.add(clean: Bool, rest: Nat) -> Nat:
  match clean:
    case True{}:
      1n+rest
    case False{}:
      rest

def cleans(os: List<&2, Outcome>) -> Nat:
  match os:
    case Nil{}:
      0n
    case Con{o, t}:
      cleans.add(is_clean(o), cleans(t))

def needed() -> Nat:
  2n

def certified(+now: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, Outcome>) -> Bool:
  Bool.and(
    Bool.not(survived(os)),
    Bool.or(
      St.certified(now, gs),
      Bool.and(St.clear(now, gs), Nat.is_le(needed(), cleans(os)))))

def label(+l: V.Label, +now: Nat, +gs: List<&2, St.Gauge>, +os: List<&2, Outcome>) -> St.Label:
  St.label.pass(St.passes(l), certified(now, gs, os), l)

def exit.held(held: Bool, base: Nat, +now: Nat, +slots: List<&2, V.Slot>, +gs: List<&2, St.Gauge>, +os: List<&2, Outcome>) -> Nat:
  match held:
    case True{}:
      St.exit.cert(Bool.or(Bool.not(V.some(slots)), certified(now, gs, os)), base)
    case False{}:
      V.exit.code(False{}, base)

def exit(base: Nat, +now: Nat, +slots: List<&2, V.Slot>, +gs: List<&2, St.Gauge>, +os: List<&2, Outcome>) -> Nat:
  exit.held(V.holds(now, slots), base, now, slots, gs, os)
