import Base

def letter(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), Bool.and(U32.is_le(97, x), U32.is_le(x, 122)))

def mark(+x: U32) -> Bool:
  Bool.or(U32.is_eq(x, 95), U32.is_eq(x, 36))

def digit(+x: U32) -> Bool:
  Bool.and(U32.is_le(48, x), U32.is_le(x, 57))

def start(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(letter(x), mark(x))

def part(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.or(letter(x), mark(x)), digit(x))

def keep(ok: Bool, c: Char) -> Char:
  match ok:
    case True{}:
      c
    case False{}:
      '_'

def rest(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      SCon{keep(part(c), c), rest(t)}

def of(s: String) -> String:
  match s:
    case SNil{}:
      "_"
    case SCon{+c, t}:
      SCon{keep(start(c), c), rest(t)}

def parts(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(part(c), parts(t))

def test(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.and(start(c), parts(t))
