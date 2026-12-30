import Base

type Outcome is Data:
  Good{}
  Unreadable{}
  Malformed{}
  Incomplete{}

type Cand is Data:
  Cand{path: Nat, o: Outcome}

type Diag is Data:
  Diag{path: Nat, kind: Nat}

def Cand.path(c: Cand) -> Nat:
  match c:
    case Cand{p, o}:
      p

def Diag.path(d: Diag) -> Nat:
  match d:
    case Diag{p, k}:
      p

def loaded(cs: List<&2, Cand>) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      match c:
        case Cand{p, o}:
          match o:
            case Good{}:
              p <> loaded(rest)
            case Unreadable{}:
              loaded(rest)
            case Malformed{}:
              loaded(rest)
            case Incomplete{}:
              loaded(rest)

def diags(cs: List<&2, Cand>) -> List<&2, Diag>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      match c:
        case Cand{p, o}:
          match o:
            case Good{}:
              diags(rest)
            case Unreadable{}:
              Diag{p, 0n} <> diags(rest)
            case Malformed{}:
              Diag{p, 1n} <> diags(rest)
            case Incomplete{}:
              Diag{p, 2n} <> diags(rest)

def named(ds: List<&2, Diag>) -> List<&2, Nat>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> rest:
      Diag.path(d) <> named(rest)

def paths(cs: List<&2, Cand>) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      Cand.path(c) <> paths(rest)

def listed(ns: List<&2, Nat>, +n: Nat) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, n), listed(rest, n))

def distinct(cs: List<&2, Cand>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case +c <> +rest:
      Bool.and(Bool.not(listed(paths(rest), Cand.path(c))), distinct(rest))

def ws.code(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_le(9, x), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_le(8192, x), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def ws(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      ws.code(x)

def blank(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ws(c), blank(t))

def utf8.code(one: Bool, two: Bool, three: Bool) -> Nat:
  match one:
    case True{}:
      1n
    case False{}:
      match two:
        case True{}:
          2n
        case False{}:
          match three:
            case True{}:
              3n
            case False{}:
              4n

def utf8(c: Char) -> Nat:
  match c:
    case Chr{+x}:
      utf8.code(U32.is_lt(x, 128), U32.is_lt(x, 2048), U32.is_lt(x, 65536))

def bytes(s: String, n: Nat) -> Nat:
  match s:
    case SNil{}:
      n
    case SCon{c, t}:
      bytes(t, Nat.add(utf8(c), n))

def name.char(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_le(97, x), U32.is_le(x, 122)), Bool.or(Bool.and(U32.is_le(48, x), U32.is_le(x, 57)), U32.is_eq(x, 45)))

def name.chars(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(name.char(c), name.chars(t))

def name.max() -> Nat:
  64n

def desc.max() -> Nat:
  1024n

def when(b: Bool, x: String, xs: List<&2, String>) -> List<&2, String>:
  match b:
    case True{}:
      x <> xs
    case False{}:
      xs

def desc.msgs.go(empty: Bool, +n: Nat) -> List<&2, String>:
  match empty:
    case True{}:
      ["description is required"]
    case False{}:
      when(Nat.is_lt(desc.max(), n), String.concat(["description exceeds 1024 characters (", Nat.show(n), ")"]), [])

def desc.msgs(+d: String) -> List<&2, String>:
  desc.msgs.go(blank(d), bytes(d, 0n))

def name.msgs(+name: String, +parent: String) -> List<&2, String>:
  +n = bytes(name, 0n)
  when(Bool.not(String.eq(name, parent)), String.concat(["name \"", name, "\" does not match parent directory \"", parent, "\""]), when(Nat.is_lt(name.max(), n), String.concat(["name exceeds 64 characters (", Nat.show(n), ")"]), when(Bool.or(Bool.not(name.chars(name)), String.is_empty(name)), "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)", when(Bool.or(String.starts_with(name, "-"), String.ends_with(name, "-")), "name must not start or end with a hyphen", when(String.contains(name, "--"), "name must not contain consecutive hyphens", [])))))

def name.pick(empty: Bool, n: String, parent: String) -> String:
  match empty:
    case True{}:
      parent
    case False{}:
      n

def name.of(m: Maybe<&2, String>, +parent: String) -> String:
  match m:
    case None{}:
      parent
    case Some{+n}:
      name.pick(String.is_empty(n), n, parent)

def text.of(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      ""
    case Some{d}:
      d

type Checked is Data:
  Checked{loaded: Bool, name: String, msgs: List<&2, String>}

def check.go(+name: String, +parent: String, +d: String) -> Checked:
  Checked{Bool.not(blank(d)), name, List.append(&2, String, desc.msgs(d), name.msgs(name, parent))}

def check(m: Maybe<&2, String>, +parent: String, dm: Maybe<&2, String>) -> Checked:
  check.go(name.of(m, parent), parent, text.of(dm))

def trim.go(t: String, space: Bool, c: Char) -> String:
  match t:
    case SNil{}:
      match space:
        case True{}:
          SNil{}
        case False{}:
          SCon{c, SNil{}}
    case SCon{+d, r}:
      match space:
        case True{}:
          trim.go(r, ws(d), d)
        case False{}:
          SCon{c, SCon{d, r}}

def trim.start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      trim.go(t, ws(c), c)

def trim(s: String) -> String:
  String.reverse(trim.start(String.reverse(trim.start(s))))

def first.go(ls: List<&2, String>, empty: Bool, l: String) -> String:
  match ls:
    case Nil{}:
      match empty:
        case True{}:
          ""
        case False{}:
          trim(l)
    case +m <> rest:
      match empty:
        case True{}:
          first.go(rest, blank(m), m)
        case False{}:
          trim(l)

def first(ls: List<&2, String>) -> String:
  match ls:
    case Nil{}:
      ""
    case +l <> rest:
      first.go(rest, blank(l), l)

def cut.if(long: Bool, l: String) -> String:
  match long:
    case True{}:
      String.concat([String.take(l, 60n), "..."])
    case False{}:
      l

def cut(+l: String) -> String:
  cut.if(Nat.is_lt(60n, String.length(l)), l)

def summary.pick(empty: Bool, d: String, body: String) -> String:
  match empty:
    case True{}:
      cut(first(String.lines(body)))
    case False{}:
      d

def summary.go(+d: String, body: String) -> String:
  summary.pick(String.is_empty(d), d, body)

def summary(m: Maybe<&2, String>, body: String) -> String:
  summary.go(text.of(m), body)

type Ask is Data:
  AskSkill{name: Maybe<&2, String>, parent: String, desc: Maybe<&2, String>}
  AskTemplate{desc: Maybe<&2, String>, body: String}
