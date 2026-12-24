import Base

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

type Pick is Data:
  Use{model: Nat}
  Unavailable{}

def up.at(+chain: List<&2, Nat>, +up: List<&2, Nat>) -> Bool:
  match chain:
    case Nil{}:
      False{}
    case m <> rest:
      elem(up, m)

def pick.go(chain: List<&2, Nat>, +up: List<&2, Nat>, hit: Bool) -> Pick:
  match chain:
    case Nil{}:
      Unavailable{}
    case +m <> +rest:
      match hit:
        case True{}:
          Use{m}
        case False{}:
          pick.go(rest, up, up.at(rest, up))

def pick(+chain: List<&2, Nat>, +up: List<&2, Nat>) -> Pick:
  pick.go(chain, up, up.at(chain, up))

def none_up(xs: List<&2, Nat>, +up: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      Bool.and(Bool.not(elem(up, x)), none_up(rest, up))

type Ev is Data:
  Need{p: Nat, tag: Nat}
  Gone{}

type W is Data:
  NoWorker{}
  Worker{owner: Nat, tag: Nat}

type Got is Data:
  Started{}
  Joined{}
  Replaced{}

def W.tag(w: W) -> Maybe<&2, Nat>:
  match w:
    case NoWorker{}:
      None{}
    case Worker{o, t}:
      Some{t}

def need.w(same: Bool, +p: Nat, +tag: Nat, w: W) -> W:
  match same:
    case True{}:
      w
    case False{}:
      Worker{p, tag}

def need.g(same: Bool) -> Got:
  match same:
    case True{}:
      Joined{}
    case False{}:
      Replaced{}

def step(w: W, e: Ev) -> W:
  match w:
    case NoWorker{}:
      match e:
        case Gone{}:
          NoWorker{}
        case Need{p, tag}:
          Worker{p, tag}
    case Worker{o, +t}:
      match e:
        case Gone{}:
          NoWorker{}
        case Need{+p, +tag}:
          need.w(Nat.is_eq(t, tag), p, tag, Worker{o, t})

def got(w: W, e: Ev) -> List<&2, Got>:
  match w:
    case NoWorker{}:
      match e:
        case Gone{}:
          Nil{}
        case Need{p, tag}:
          [Started{}]
    case Worker{o, t}:
      match e:
        case Gone{}:
          Nil{}
        case Need{p, tag}:
          [need.g(Nat.is_eq(t, tag))]

def run(es: List<&2, Ev>, w: W) -> W:
  match es:
    case Nil{}:
      w
    case e <> rest:
      run(rest, step(w, e))

def gots(es: List<&2, Ev>, +w: W) -> List<&2, Got>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      List.append(&2, Got, got(w, e), gots(rest, step(w, e)))

def last_tag(es: List<&2, Ev>, t: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      t
    case e <> rest:
      match e:
        case Need{p, tag}:
          last_tag(rest, Some{tag})
        case Gone{}:
          last_tag(rest, None{})

def needs(es: List<&2, Ev>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Need{p, t}:
          1n+needs(rest)
        case Gone{}:
          needs(rest)

type Probe is Data:
  Missing{}
  Unreachable{}
  Pong{tag: String}
  Odd{}
  Garbled{}
  Hung{}

type Act is Data:
  Join{}
  Replace{}
  Start{}
  Broken{}

def same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, v}:
      False{}
    case SCon{x, u} SNil{}:
      False{}
    case SCon{x, u} SCon{y, v}:
      Bool.and(Char.is_eq(x, y), same(u, v))

def elect.pong(s: Bool) -> Act:
  match s:
    case True{}:
      Join{}
    case False{}:
      Replace{}

def elect(p: Probe, mine: String) -> Act:
  match p:
    case Missing{}:
      Start{}
    case Unreachable{}:
      Broken{}
    case Pong{t}:
      elect.pong(same(t, mine))
    case Odd{}:
      Broken{}
    case Garbled{}:
      Broken{}
    case Hung{}:
      Start{}

type Heard is Data:
  Bye{}
  Other{}
  Eof{}
  Dropped{}

type Shut is Data:
  Down{}
  Spoke{}
  Cut{}

def shut(h: Heard) -> Shut:
  match h:
    case Bye{}:
      Down{}
    case Other{}:
      Spoke{}
    case Eof{}:
      Down{}
    case Dropped{}:
      Cut{}

type Fresh is Data:
  First{}
  Again{}

type Launch is Data:
  Bound{}
  Adopted{}

def launched(f: Fresh, l: Launch) -> Got:
  match f:
    case First{}:
      match l:
        case Bound{}:
          Started{}
        case Adopted{}:
          Joined{}
    case Again{}:
      match l:
        case Bound{}:
          Replaced{}
        case Adopted{}:
          Joined{}

type Check is Data:
  Serving{}
  Mistagged{}
  Vacant{}
  Faulty{}

def confirm.pong(s: Bool) -> Check:
  match s:
    case True{}:
      Serving{}
    case False{}:
      Mistagged{}

def confirm(p: Probe, mine: String) -> Check:
  match p:
    case Missing{}:
      Vacant{}
    case Unreachable{}:
      Faulty{}
    case Pong{t}:
      confirm.pong(same(t, mine))
    case Odd{}:
      Faulty{}
    case Garbled{}:
      Faulty{}
    case Hung{}:
      Vacant{}

type Seat is Data:
  Adopt{}
  Take{}
  Fault{}

def bind(p: Probe) -> Seat:
  match p:
    case Missing{}:
      Take{}
    case Unreachable{}:
      Fault{}
    case Pong{t}:
      Adopt{}
    case Odd{}:
      Fault{}
    case Garbled{}:
      Fault{}
    case Hung{}:
      Take{}

type Seen is Data:
  Pinged{p: Probe}
  ShutHeard{h: Heard}
  Came{l: Launch}
  NoSpawn{}
  Locked{}

type Why is Data:
  WhyIo{}
  WhyProtocol{}
  WhyMistagged{}
  WhyVacant{}
  WhySpawn{}

type Do is Data:
  DoPing{}
  DoShutdown{}
  DoLaunch{}
  DoUse{g: Got}
  DoFail{why: Why}
  DoLock{}
  DoAdopt{}
  DoTake{}
  DoFault{}
  DoNothing{}

type Phase is Data:
  Probing{}
  Shutting{}
  Launching{f: Fresh}
  Checking{g: Got}
  Locking{}
  Seating{}
  Over{}

type Run is Data:
  Run{mine: String, ph: Phase}

def need(mine: String) -> Run & Do:
  (Run{mine, Probing{}}, DoPing{})

def seat() -> Run & Do:
  (Run{"", Locking{}}, DoLock{})

def run.elect(+mine: String, a: Act) -> Run & Do:
  match a:
    case Join{}:
      (Run{mine, Over{}}, DoUse{Joined{}})
    case Replace{}:
      (Run{mine, Shutting{}}, DoShutdown{})
    case Start{}:
      (Run{mine, Launching{First{}}}, DoLaunch{})
    case Broken{}:
      (Run{mine, Over{}}, DoFail{WhyIo{}})

def run.shut(+mine: String, x: Shut) -> Run & Do:
  match x:
    case Down{}:
      (Run{mine, Launching{Again{}}}, DoLaunch{})
    case Spoke{}:
      (Run{mine, Over{}}, DoFail{WhyProtocol{}})
    case Cut{}:
      (Run{mine, Over{}}, DoFail{WhyIo{}})

def run.check(+mine: String, g: Got, c: Check) -> Run & Do:
  match c:
    case Serving{}:
      (Run{mine, Over{}}, DoUse{g})
    case Mistagged{}:
      (Run{mine, Over{}}, DoFail{WhyMistagged{}})
    case Vacant{}:
      (Run{mine, Over{}}, DoFail{WhyVacant{}})
    case Faulty{}:
      (Run{mine, Over{}}, DoFail{WhyIo{}})

def run.seat(+mine: String, x: Seat) -> Run & Do:
  match x:
    case Adopt{}:
      (Run{mine, Over{}}, DoAdopt{})
    case Take{}:
      (Run{mine, Over{}}, DoTake{})
    case Fault{}:
      (Run{mine, Over{}}, DoFault{})

def run.probing(+mine: String, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      run.elect(mine, elect(p, mine))
    case ShutHeard{h}:
      (Run{mine, Probing{}}, DoNothing{})
    case Came{l}:
      (Run{mine, Probing{}}, DoNothing{})
    case NoSpawn{}:
      (Run{mine, Probing{}}, DoNothing{})
    case Locked{}:
      (Run{mine, Probing{}}, DoNothing{})

def run.shutting(+mine: String, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      (Run{mine, Shutting{}}, DoNothing{})
    case ShutHeard{h}:
      run.shut(mine, shut(h))
    case Came{l}:
      (Run{mine, Shutting{}}, DoNothing{})
    case NoSpawn{}:
      (Run{mine, Shutting{}}, DoNothing{})
    case Locked{}:
      (Run{mine, Shutting{}}, DoNothing{})

def run.launching(+mine: String, f: Fresh, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      (Run{mine, Launching{f}}, DoNothing{})
    case ShutHeard{h}:
      (Run{mine, Launching{f}}, DoNothing{})
    case Came{l}:
      (Run{mine, Checking{launched(f, l)}}, DoPing{})
    case NoSpawn{}:
      (Run{mine, Over{}}, DoFail{WhySpawn{}})
    case Locked{}:
      (Run{mine, Launching{f}}, DoNothing{})

def run.checking(+mine: String, g: Got, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      run.check(mine, g, confirm(p, mine))
    case ShutHeard{h}:
      (Run{mine, Checking{g}}, DoNothing{})
    case Came{l}:
      (Run{mine, Checking{g}}, DoNothing{})
    case NoSpawn{}:
      (Run{mine, Checking{g}}, DoNothing{})
    case Locked{}:
      (Run{mine, Checking{g}}, DoNothing{})

def run.locking(+mine: String, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      (Run{mine, Locking{}}, DoNothing{})
    case ShutHeard{h}:
      (Run{mine, Locking{}}, DoNothing{})
    case Came{l}:
      (Run{mine, Locking{}}, DoNothing{})
    case NoSpawn{}:
      (Run{mine, Locking{}}, DoNothing{})
    case Locked{}:
      (Run{mine, Seating{}}, DoPing{})

def run.seating(+mine: String, s: Seen) -> Run & Do:
  match s:
    case Pinged{p}:
      run.seat(mine, bind(p))
    case ShutHeard{h}:
      (Run{mine, Seating{}}, DoNothing{})
    case Came{l}:
      (Run{mine, Seating{}}, DoNothing{})
    case NoSpawn{}:
      (Run{mine, Seating{}}, DoNothing{})
    case Locked{}:
      (Run{mine, Seating{}}, DoNothing{})

def run.at(+mine: String, ph: Phase, s: Seen) -> Run & Do:
  match ph:
    case Probing{}:
      run.probing(mine, s)
    case Shutting{}:
      run.shutting(mine, s)
    case Launching{f}:
      run.launching(mine, f, s)
    case Checking{g}:
      run.checking(mine, g, s)
    case Locking{}:
      run.locking(mine, s)
    case Seating{}:
      run.seating(mine, s)
    case Over{}:
      (Run{mine, Over{}}, DoNothing{})

def step_run(r: Run, s: Seen) -> Run & Do:
  match r:
    case Run{mine, ph}:
      run.at(mine, ph, s)
