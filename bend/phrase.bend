import Base

type Cls is Data:
  CIn{lo: U32, hi: U32}
  COut{cs: List<&2, Char>}

type It is Data:
  One{c: Cls}
  Opt{c: Cls}
  Star{c: Cls}

type Edge is Data:
  EFree{}
  EWord{}
  EText{}

type Ph is Data:
  Ph{start: Edge, its: List<&2, It>, end: Edge}

def in_range(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def is_word(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(in_range(x, 97, 122), Bool.or(in_range(x, 65, 90), Bool.or(in_range(x, 48, 57), U32.is_eq(x, 95))))

def none_of(cs: List<&2, Char>, +x: Char) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> t:
      Bool.and(Bool.not(Char.is_eq(c, x)), none_of(t, x))

def is1(k: Cls, +x: Char) -> Bool:
  match k:
    case CIn{lo, hi}:
      in_range(Char.to_u32(x), lo, hi)
    case COut{cs}:
      none_of(cs, x)

def pm.and(hit: Bool, rest: Unit -> Bool) -> Bool:
  match hit:
    case True{}:
      rest(Unit{})
    case False{}:
      False{}

def pm.or(hit: Bool, rest: Unit -> Bool) -> Bool:
  match hit:
    case True{}:
      True{}
    case False{}:
      rest(Unit{})

def end_ok(e: Edge, s: String) -> Bool:
  match e:
    case EFree{}:
      True{}
    case EWord{}:
      match s:
        case SNil{}:
          True{}
        case SCon{x, t}:
          Bool.not(is_word(x))
    case EText{}:
      String.is_empty(s)

def step(e: Edge, x: Char) -> Bool:
  match e:
    case EFree{}:
      True{}
    case EWord{}:
      Bool.not(is_word(x))
    case EText{}:
      False{}

def pm(s: String, its: List<&2, It>, +end: Edge) -> Bool:
  match s:
    case SNil{}:
      match its:
        case Nil{}:
          end_ok(end, SNil{})
        case i <> k:
          match i:
            case One{c}:
              False{}
            case Opt{c}:
              pm(SNil{}, k, end)
            case Star{c}:
              pm(SNil{}, k, end)
    case SCon{+x, +t}:
      match its:
        case Nil{}:
          end_ok(end, SCon{x, t})
        case i <> +k:
          match i:
            case One{c}:
              pm.and(is1(c, x), u => pm(t, k, end))
            case Opt{c}:
              pm.or(pm(SCon{x, t}, k, end), u => pm.and(is1(c, x), v => pm(t, k, end)))
            case Star{+c}:
              pm.or(pm(SCon{x, t}, k, end), u => pm.and(is1(c, x), v => pm(t, Star{c} <> k, end)))

def occ(s: String, +st: Edge, +its: List<&2, It>, +end: Edge, may: Bool) -> Bool:
  match s:
    case SNil{}:
      pm.and(may, u => pm(SNil{}, its, end))
    case SCon{+x, +t}:
      pm.or(pm.and(may, u => pm(SCon{x, t}, its, end)), v => occ(t, st, its, end, step(st, x)))

def found(s: String, ph: Ph) -> Bool:
  match ph:
    case Ph{st, its, end}:
      occ(s, st, its, end, True{})

def may(e: Edge, first: Bool, w: Bool) -> Bool:
  match e:
    case EFree{}:
      True{}
    case EWord{}:
      match first:
        case True{}:
          True{}
        case False{}:
          Bool.not(w)
    case EText{}:
      first

def pm.if(b: Bool, s: String, its: List<&2, It>, end: Edge) -> Bool:
  match b:
    case True{}:
      pm(s, its, end)
    case False{}:
      False{}

def pm.at(+x: Char, t: String, its: List<&2, It>, +end: Edge) -> Bool:
  match its:
    case Nil{}:
      end_ok(end, SCon{x, t})
    case i <> k:
      match i:
        case One{c}:
          pm.if(is1(c, x), t, k, end)
        case Opt{c}:
          pm(SCon{x, t}, Opt{c} <> k, end)
        case Star{c}:
          pm(SCon{x, t}, Star{c} <> k, end)

def pm.at.if(b: Bool, +x: Char, t: String, its: List<&2, It>, end: Edge) -> Bool:
  match b:
    case True{}:
      pm.at(x, t, its, end)
    case False{}:
      False{}

def here(phs: List<&2, Ph>, hit: Bool, +x: Char, +t: String, +first: Bool, +w: Bool) -> Bool:
  match phs:
    case Nil{}:
      hit
    case p <> more:
      match p:
        case Ph{st, its, end}:
          match hit:
            case True{}:
              True{}
            case False{}:
              here(more, pm.at.if(may(st, first, w), x, t, its, end), x, t, first, w)

def here.end(phs: List<&2, Ph>, hit: Bool, +first: Bool, +w: Bool) -> Bool:
  match phs:
    case Nil{}:
      hit
    case p <> more:
      match p:
        case Ph{st, its, end}:
          match hit:
            case True{}:
              True{}
            case False{}:
              here.end(more, pm.if(may(st, first, w), SNil{}, its, end), first, w)

def any.go(s: String, +phs: List<&2, Ph>, +first: Bool, +w: Bool, hit: Bool) -> Bool:
  match s:
    case SNil{}:
      match hit:
        case True{}:
          True{}
        case False{}:
          here.end(phs, False{}, first, w)
    case SCon{+x, +t}:
      match hit:
        case True{}:
          True{}
        case False{}:
          any.go(t, phs, False{}, is_word(x), here(phs, False{}, x, t, first, w))

def any(s: String, +phs: List<&2, Ph>) -> Bool:
  any.go(s, phs, True{}, False{}, False{})
