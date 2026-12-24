import Base

type Disk is Data:
  NoFile{}
  Unread{}
  Holds{s: String}
  Huge{}

type Said is Data:
  Spoken{s: String}
  Overlong{}

type First is Data:
  NoText{}
  NotPairing{}
  Pair{token: Said}

type Shown is Data:
  Hex{bytes: List<&2, Nat>}
  Blank{}
  Junk{}

type Pass is Data:
  Admit{}
  Refuse{text: String}

type Rotation is Data:
  KeepToken{}
  RotateToken{}

type Keep is Data:
  Mint{}
  Reuse{}
  Restrict{}
  Unreadable{}
  Tokenless{}

def find.hit(b: Bool, n: Nat, r: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{n}
    case False{}:
      r

def find(+c: Char, ds: String, +n: Nat) -> Maybe<&2, Nat>:
  match ds:
    case SNil{}:
      None{}
    case SCon{d, rest}:
      find.hit(Char.is_eq(c, d), n, find(c, rest, 1n+n))

def digit.upper(+c: Char, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      find(c, "ABCDEF", 10n)
    case Some{v}:
      Some{v}

def digit(+c: Char) -> Maybe<&2, Nat>:
  digit.upper(c, find(c, "0123456789abcdef", 0n))

def byte(x: Maybe<&2, Nat>, y: Maybe<&2, Nat>, r: Maybe<&2, List<&2, Nat>>) -> Maybe<&2, List<&2, Nat>>:
  match x:
    case None{}:
      None{}
    case Some{h}:
      match y:
        case None{}:
          None{}
        case Some{l}:
          match r:
            case None{}:
              None{}
            case Some{bs}:
              Some{Nat.add(Nat.mul(h, 16n), l) <> bs}

def bytes(k: Nat, s: String) -> Maybe<&2, List<&2, Nat>>:
  match k:
    case 0n:
      match s:
        case SNil{}:
          Some{Nil{}}
        case SCon{c, t}:
          None{}
    case 1n+j:
      match s:
        case SNil{}:
          None{}
        case SCon{a, t}:
          match t:
            case SNil{}:
              None{}
            case SCon{b, u}:
              byte(digit(a), digit(b), bytes(j, u))

def parse(s: String) -> Maybe<&2, List<&2, Nat>>:
  bytes(32n, s)

def shown.of(m: Maybe<&2, List<&2, Nat>>, e: Bool) -> Shown:
  match m:
    case Some{bs}:
      Hex{bs}
    case None{}:
      match e:
        case True{}:
          Blank{}
        case False{}:
          Junk{}

def shown(x: Said) -> Shown:
  match x:
    case Spoken{+s}:
      shown.of(parse(s), String.is_empty(s))
    case Overlong{}:
      Junk{}

def spaces() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def space.in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), space.in(x, rest))

def space(c: Char) -> Bool:
  space.in(Char.to_u32(c), spaces())

def trim_start.if(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def trim_start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      trim_start.if(space(c), c, t, trim_start(t))

def trim(s: String) -> String:
  String.reverse(trim_start(String.reverse(trim_start(s))))

def stored(f: Disk) -> Maybe<&2, List<&2, Nat>>:
  match f:
    case NoFile{}:
      None{}
    case Unread{}:
      None{}
    case Holds{s}:
      parse(trim(s))
    case Huge{}:
      None{}

def missing() -> String:
  "pairing needed: open the link that `eukhe dashboard` prints"

def wrong() -> String:
  "this pairing link is not valid any more: open the link that `eukhe dashboard` prints"

def unset() -> String:
  "the dashboard has no pairing token: restart `eukhe dashboard`"

def pass.matches(matches: Bool) -> Pass:
  match matches:
    case True{}:
      Admit{}
    case False{}:
      Refuse{wrong()}

def check(m: Maybe<&2, List<&2, Nat>>, matches: Bool) -> Pass:
  match m:
    case None{}:
      Refuse{unset()}
    case Some{bs}:
      pass.matches(matches)

def gate.shown(s: Shown, f: Disk, matches: Bool) -> Pass:
  match s:
    case Hex{bs}:
      check(stored(f), matches)
    case Blank{}:
      Refuse{missing()}
    case Junk{}:
      Refuse{wrong()}

def gate(x: First, f: Disk, matches: Bool) -> Pass:
  match x:
    case NoText{}:
      Refuse{missing()}
    case NotPairing{}:
      Refuse{missing()}
    case Pair{t}:
      gate.shown(shown(t), f, matches)

def frame(f: Disk, matches: Bool) -> Pass:
  check(stored(f), matches)

def keep.private(b: Bool) -> Keep:
  match b:
    case True{}:
      Reuse{}
    case False{}:
      Restrict{}

def keep.mode(mode: Nat) -> Keep:
  keep.private(Nat.is_eq(Nat.mod(mode, 64n), 0n))

def keep.held(m: Maybe<&2, List<&2, Nat>>, mode: Nat) -> Keep:
  match m:
    case None{}:
      Tokenless{}
    case Some{bs}:
      keep.mode(mode)

def keep(r: Rotation, f: Disk, mode: Nat) -> Keep:
  match r:
    case RotateToken{}:
      Mint{}
    case KeepToken{}:
      match f:
        case NoFile{}:
          Mint{}
        case Unread{}:
          Unreadable{}
        case Holds{s}:
          keep.held(parse(trim(s)), mode)
        case Huge{}:
          Tokenless{}

type Conn is Data:
  Waiting{}
  Paired{}
  Closed{}

type CEv is Data:
  CFirst{first: First, file: Disk, matches: Bool}
  CFrame{file: Disk, matches: Bool}

type Verdict is Data:
  VPaired{}
  VRun{}
  VRefuse{text: String}
  VClosed{}

def first.pass(p: Pass) -> Conn & Verdict:
  match p:
    case Admit{}:
      (Paired{}, VPaired{})
    case Refuse{t}:
      (Closed{}, VRefuse{t})

def frame.pass(p: Pass) -> Conn & Verdict:
  match p:
    case Admit{}:
      (Paired{}, VRun{})
    case Refuse{t}:
      (Closed{}, VRefuse{t})

def cstep(c: Conn, e: CEv) -> Conn & Verdict:
  match c:
    case Waiting{}:
      match e:
        case CFirst{x, f, m}:
          first.pass(gate(x, f, m))
        case CFrame{f, m}:
          (Closed{}, VRefuse{missing()})
    case Paired{}:
      match e:
        case CFirst{x, f, m}:
          (Closed{}, VRefuse{missing()})
        case CFrame{f, m}:
          frame.pass(frame(f, m))
    case Closed{}:
      (Closed{}, VClosed{})
