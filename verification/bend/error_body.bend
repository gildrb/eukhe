import Base

type Probe is Data:
  PNone{}
  PText{s: String}
  PObj{s: String}

def is_ws(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_le(9, x), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_le(8192, x), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), Bool.or(U32.is_eq(x, 12288), U32.is_eq(x, 65279)))))))))))

def when(b: Bool, yes: Unit -> String, no: String) -> String:
  match b:
    case True{}:
      yes(Unit{})
    case False{}:
      no

def trim_start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      when(is_ws(c), u => trim_start(t), SCon{c, t})

def trim_end.last(c: Char, ws: Bool) -> String:
  match ws:
    case True{}:
      SNil{}
    case False{}:
      SCon{c, SNil{}}

def trim_end.at(+c: Char, r: String) -> String:
  match r:
    case SNil{}:
      trim_end.last(c, is_ws(c))
    case SCon{d, u}:
      SCon{c, SCon{d, u}}

def trim_end(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      trim_end.at(c, trim_end(t))

def trim(s: String) -> String:
  trim_end(trim_start(s))

def units1.at(astral: Bool) -> Nat:
  match astral:
    case True{}:
      2n
    case False{}:
      1n

def units1(c: Char) -> Nat:
  units1.at(U32.is_le(65536, Char.to_u32(c)))

def units(s: String) -> Nat:
  match s:
    case SNil{}:
      0n
    case SCon{c, t}:
      Nat.add(units1(c), units(t))

def prefix(s: String, +room: Nat) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      +need = units1(c)
      when(Nat.is_le(need, room), u => SCon{c, prefix(t, Nat.sub(room, need))}, SNil{})

def truncate.at(+text: String, +max: Nat, +n: Nat, fits: Bool) -> String:
  match fits:
    case True{}:
      text
    case False{}:
      String.concat([prefix(text, max), "... [truncated ", Nat.show(Nat.sub(n, max)), " chars]"])

def truncate(+text: String, +max: Nat) -> String:
  +n = units(text)
  truncate.at(text, max, n, Nat.is_le(n, max))

def body_cap() -> Nat:
  4000n

def pick.response(r: Probe) -> Maybe<&2, String>:
  match r:
    case PNone{}:
      None{}
    case PText{s}:
      Some{s}
    case PObj{s}:
      Some{s}

def pick.error(e: Probe, r: Probe) -> Maybe<&2, String>:
  match e:
    case PObj{s}:
      Some{s}
    case PNone{}:
      pick.response(r)
    case PText{s}:
      pick.response(r)

def pick(b: Probe, e: Probe, r: Probe) -> Maybe<&2, String>:
  match b:
    case PText{s}:
      Some{s}
    case PNone{}:
      pick.error(e, r)
    case PObj{s}:
      pick.error(e, r)

def body.of(t: String) -> Maybe<&2, String>:
  match t:
    case SNil{}:
      None{}
    case SCon{c, u}:
      Some{truncate(SCon{c, u}, body_cap())}

def body.trim(m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      body.of(trim(s))

def body(b: Probe, e: Probe, r: Probe) -> Maybe<&2, String>:
  body.trim(pick(b, e, r))

def show.plain(prefix: Maybe<&2, String>, status: Maybe<&2, String>, +message: String) -> String:
  match prefix status:
    case Some{p} Some{st}:
      String.concat([p, " (", st, "): ", message])
    case Some{p} None{}:
      message
    case None{} _:
      message

def show.body(prefix: Maybe<&2, String>, st: String, b: String) -> String:
  match prefix:
    case Some{p}:
      String.concat([p, " (", st, "): ", b])
    case None{}:
      String.concat([st, ": ", b])

def show(carried: Bool, status: Maybe<&2, String>, b: Maybe<&2, String>, prefix: Maybe<&2, String>, +message: String) -> String:
  match carried status b:
    case False{} Some{st} Some{x}:
      show.body(prefix, st, x)
    case False{} Some{st} None{}:
      show.plain(prefix, Some{st}, message)
    case False{} None{} _:
      show.plain(prefix, None{}, message)
    case True{} _ _:
      show.plain(prefix, status, message)
