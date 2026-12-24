import Base

type Cls is Data:
  CLit{c: Char}
  CAny{}
  CDig{}
  CDigC{}
  CSp{}

type It is Data:
  One{c: Cls}
  Star{c: Cls}

type Pat is Data:
  Pat{anchored: Bool, alts: List<&2, List<&2, It>>}

def is_ws(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_le(9, x), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_le(8192, x), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def is_dig(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.and(U32.is_le(48, x), U32.is_le(x, 57))

def is1(k: Cls, +x: Char) -> Bool:
  match k:
    case CLit{c}:
      Char.is_eq(c, x)
    case CAny{}:
      Bool.not(Char.is_eq(x, '\n'))
    case CDig{}:
      is_dig(x)
    case CDigC{}:
      Bool.or(is_dig(x), Char.is_eq(x, ','))
    case CSp{}:
      is_ws(x)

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

def pm(s: String, its: List<&2, It>) -> Bool:
  match s:
    case SNil{}:
      match its:
        case Nil{}:
          True{}
        case i <> k:
          match i:
            case One{c}:
              False{}
            case Star{c}:
              pm(SNil{}, k)
    case SCon{+x, +t}:
      match its:
        case Nil{}:
          True{}
        case i <> +k:
          match i:
            case One{c}:
              pm.and(is1(c, x), u => pm(t, k))
            case Star{+c}:
              pm.or(pm(SCon{x, t}, k), u => pm.and(is1(c, x), v => pm(t, Star{c} <> k)))

def occ(s: String, +its: List<&2, It>) -> Bool:
  match s:
    case SNil{}:
      pm(SNil{}, its)
    case SCon{+x, +t}:
      pm.or(pm(SCon{x, t}, its), u => occ(t, its))

def found(anchored: Bool, +s: String, +its: List<&2, It>) -> Bool:
  match anchored:
    case True{}:
      pm(s, its)
    case False{}:
      occ(s, its)

def hit.go(+anchored: Bool, +s: String, alts: List<&2, List<&2, It>>) -> Bool:
  match alts:
    case Nil{}:
      False{}
    case its <> +more:
      pm.or(found(anchored, s, its), u => hit.go(anchored, s, more))

def hit(+s: String, p: Pat) -> Bool:
  match p:
    case Pat{a, alts}:
      hit.go(a, s, alts)

def any(+s: String, ps: List<&2, Pat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      pm.or(hit(s, p), u => any(s, more))

def fold.at(+x: U32, upper: Bool, kelvin: Bool, longs: Bool) -> Char:
  match upper kelvin longs:
    case True{} _ _:
      Chr{U32.add(x, 32)}
    case False{} True{} _:
      'k'
    case False{} False{} True{}:
      's'
    case False{} False{} False{}:
      Chr{x}

def fold(c: Char) -> Char:
  match c:
    case Chr{+x}:
      fold.at(x, Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), U32.is_eq(x, 8490), U32.is_eq(x, 383))

def fold_str(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      SCon{fold(c), fold_str(t)}

def lower.at(+x: U32, upper: Bool, kelvin: Bool, idot: Bool, rest: String) -> String:
  match upper kelvin idot:
    case True{} _ _:
      SCon{Chr{U32.add(x, 32)}, rest}
    case False{} True{} _:
      SCon{'k', rest}
    case False{} False{} True{}:
      SCon{'i', SCon{Chr{775}, rest}}
    case False{} False{} False{}:
      SCon{Chr{x}, rest}

def lower(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          lower.at(x, Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), U32.is_eq(x, 8490), U32.is_eq(x, 304), lower(t))
