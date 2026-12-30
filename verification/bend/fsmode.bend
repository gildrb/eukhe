import Base

type Mode is Data:
  Mode{user: Nat, group: Nat, other: Nat}

def dir_mode() -> Mode:
  Mode{7n, 0n, 0n}

def file_mode() -> Mode:
  Mode{6n, 0n, 0n}

def digit.set(d: Nat) -> Bool:
  match d:
    case 0n:
      False{}
    case 1n+p:
      True{}

def Mode.loose(m: Mode) -> Bool:
  match m:
    case Mode{u, g, o}:
      Bool.or(digit.set(g), digit.set(o))

type Node is Data:
  Missing{}
  Dir{}
  Link{}
  Other{}

type Seen is Data:
  Seen{node: Node, mine: Bool, loose: Bool}

type Verdict is Data:
  Create{mode: Mode}
  Use{}
  Refuse{}

def Node.is_dir(k: Node) -> Bool:
  match k:
    case Missing{}:
      False{}
    case Dir{}:
      True{}
    case Link{}:
      False{}
    case Other{}:
      False{}

def Seen.safe(d: Seen) -> Bool:
  match d:
    case Seen{k, mine, loose}:
      Bool.and(Node.is_dir(k), Bool.and(mine, Bool.not(loose)))

def socket_dir.dir(mine: Bool, loose: Bool) -> Verdict:
  match mine loose:
    case True{} False{}:
      Use{}
    case True{} True{}:
      Refuse{}
    case False{} _:
      Refuse{}

def socket_dir(d: Seen) -> Verdict:
  match d:
    case Seen{k, mine, loose}:
      match k:
        case Missing{}:
          Create{dir_mode()}
        case Dir{}:
          socket_dir.dir(mine, loose)
        case Link{}:
          Refuse{}
        case Other{}:
          Refuse{}

type Peer is Data:
  Accept{}
  Drop{}

def peer.at(same: Bool) -> Peer:
  match same:
    case True{}:
      Accept{}
    case False{}:
      Drop{}

def peer(+p: Nat, +own: Nat) -> Peer:
  peer.at(Nat.is_eq(p, own))

type Made is Data:
  DirMade{}
  FileMade{}

def made_mode(k: Made) -> Mode:
  match k:
    case DirMade{}:
      dir_mode()
    case FileMade{}:
      file_mode()

type Cwd is Data:
  NoCwd{}
  GoneCwd{p: Nat}
  FileCwd{p: Nat}
  DirCwd{p: Nat}

type Open is Data:
  Opened{p: Nat}
  NeedsCwd{}
  Gone{p: Nat}
  NotDir{p: Nat}

def open(c: Cwd) -> Open:
  match c:
    case NoCwd{}:
      NeedsCwd{}
    case GoneCwd{p}:
      Gone{p}
    case FileCwd{p}:
      NotDir{p}
    case DirCwd{p}:
      Opened{p}

def bit(+m: Nat, w: Nat) -> Bool:
  Nat.is_eq(Nat.mod(Nat.div(m, w), 2n), 1n)

def Mode.writable(m: Mode) -> Bool:
  match m:
    case Mode{u, g, o}:
      Bool.or(bit(g, 2n), bit(o, 2n))

def made(m: Mode) -> Seen:
  Seen{Dir{}, True{}, Mode.writable(m)}

def look(k: Node, +uid: Nat, +own: Nat, +m: Nat) -> Seen:
  Seen{k, Nat.is_eq(uid, own), Bool.or(bit(m, 16n), bit(m, 2n))}

type Why is Data:
  WhyLink{}
  WhyNotDir{}
  WhyOwner{}
  WhyMode{}

def why.dir(mine: Bool) -> Why:
  match mine:
    case True{}:
      WhyMode{}
    case False{}:
      WhyOwner{}

def why(d: Seen) -> Why:
  match d:
    case Seen{k, mine, loose}:
      match k:
        case Missing{}:
          WhyNotDir{}
        case Dir{}:
          why.dir(mine)
        case Link{}:
          WhyLink{}
        case Other{}:
          WhyNotDir{}

type Stat is Data:
  Absent{}
  AFile{}
  ADir{}

def cwd.named(empty: Bool, s: Stat) -> Cwd:
  match empty:
    case True{}:
      NoCwd{}
    case False{}:
      match s:
        case Absent{}:
          GoneCwd{0n}
        case AFile{}:
          FileCwd{0n}
        case ADir{}:
          DirCwd{0n}

def cwd.of(m: Maybe<&2, String>, s: Stat) -> Cwd:
  match m:
    case None{}:
      NoCwd{}
    case Some{p}:
      cwd.named(String.is_empty(p), s)

type Ask is Data:
  AskDir{k: Node, uid: Nat, own: Nat, mode: Nat}
  AskPeer{peer: Nat, own: Nat}
  AskMade{k: Made}
  AskCwd{cwd: Maybe<&2, String>, s: Stat}
