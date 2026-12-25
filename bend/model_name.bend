import Base
import ./text_pat.bend as Tp
import ./phrase.bend as P

type Rule is Data:
  RContains{ps: List<&2, String>}
  RIs{ps: List<&2, String>}
  RStarts{ps: List<&2, String>}
  RThen{a: String, b: String}
  RNumber{after: List<&2, String>, least: Nat, whole: Bool}
  RSegment{ps: List<&2, String>}

def ite(b: Bool, t: Unit -> Bool, f: Unit -> Bool) -> Bool:
  match b:
    case True{}:
      t(Unit{})
    case False{}:
      f(Unit{})

def strip.go(ok: Bool, rest: Unit -> Maybe<&2, String>) -> Maybe<&2, String>:
  match ok:
    case True{}:
      rest(Unit{})
    case False{}:
      None{}

def strip(p: String, s: String) -> Maybe<&2, String>:
  match p:
    case SNil{}:
      Some{s}
    case SCon{c, pt}:
      match s:
        case SNil{}:
          None{}
        case SCon{x, st}:
          strip.go(Char.is_eq(c, x), u => strip(pt, st))

def got(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{r}:
      True{}

def got_all(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{r}:
      String.is_empty(r)

def part(+p: String, s: String) -> Bool:
  match s:
    case SNil{}:
      got(strip(p, SNil{}))
    case SCon{+x, +t}:
      P.pm.or(got(strip(p, SCon{x, t})), u => part(p, t))

def parts(ps: List<&2, String>, +s: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      P.pm.or(part(p, s), u => parts(more, s))

def iss(ps: List<&2, String>, +s: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      P.pm.or(got_all(strip(p, s)), u => iss(more, s))

def heads(ps: List<&2, String>, +s: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      P.pm.or(got(strip(p, s)), u => heads(more, s))

def line_part(+b: String, s: String) -> Bool:
  match s:
    case SNil{}:
      got(strip(b, SNil{}))
    case SCon{+x, +t}:
      P.pm.or(got(strip(b, SCon{x, t})), u => P.pm.and(Bool.not(Char.is_eq(x, '\n')), v => line_part(b, t)))

def then.at(m: Maybe<&2, String>, +b: String) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{r}:
      line_part(b, r)

def then(+a: String, +b: String, s: String) -> Bool:
  match s:
    case SNil{}:
      then.at(strip(a, SNil{}), b)
    case SCon{+x, +t}:
      P.pm.or(then.at(strip(a, SCon{x, t}), b), u => then(a, b, t))

def digit(c: Char) -> Nat:
  Nat.sub(U32.to_nat(Char.to_u32(c)), 48n)

def drop0.at(z: Bool, s: String, rest: Unit -> String) -> String:
  match z:
    case True{}:
      rest(Unit{})
    case False{}:
      s

def drop0(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+x, +t}:
      drop0.at(Char.is_eq(x, '0'), SCon{x, t}, u => drop0(t))

def num.end(whole: Bool, x: Char) -> Bool:
  match whole:
    case True{}:
      Char.is_eq(x, '-')
    case False{}:
      True{}

def num.rest(s: String, +whole: Bool) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+x, t}:
      ite(Tp.is_dig(x), u => num.rest(t, whole), v => num.end(whole, x))

def num.second(s: String, ok: Bool, +whole: Bool) -> Bool:
  match s:
    case SNil{}:
      ok
    case SCon{+x, t}:
      ite(Tp.is_dig(x), u => num.rest(t, whole), v => Bool.and(ok, num.end(whole, x)))

def num.first(s: String, +least: Nat, +whole: Bool) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+x, t}:
      ite(Tp.is_dig(x), u => num.second(t, Nat.is_le(least, digit(x)), whole), v => False{})

def num.on(m: Maybe<&2, String>, +least: Nat, +whole: Bool) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{r}:
      num.first(drop0(r), least, whole)

def nums(ps: List<&2, String>, +s: String, +least: Nat, +whole: Bool) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> more:
      P.pm.or(num.on(strip(p, s), least, whole), u => nums(more, s, least, whole))

def seg.at(slash: Bool, t: String, at: String) -> String:
  match slash:
    case True{}:
      t
    case False{}:
      at

def seg.go(s: String, at: String) -> String:
  match s:
    case SNil{}:
      at
    case SCon{x, +t}:
      seg.go(t, seg.at(Char.is_eq(x, '/'), t, at))

def seg(+s: String) -> String:
  seg.go(s, s)

def rule(r: Rule, +s: String) -> Bool:
  match r:
    case RContains{ps}:
      parts(ps, s)
    case RIs{ps}:
      iss(ps, s)
    case RStarts{ps}:
      heads(ps, s)
    case RThen{a, b}:
      then(a, b, s)
    case RNumber{ps, n, w}:
      nums(ps, s, n, w)
    case RSegment{ps}:
      heads(ps, seg(s))

def rules(rs: List<&2, Rule>, +s: String) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> more:
      P.pm.or(rule(r, s), u => rules(more, s))

def set_holds(+rs: List<&2, Rule>, g: List<&2, String>) -> Bool:
  match g:
    case Nil{}:
      False{}
    case s <> more:
      P.pm.or(rules(rs, s), u => set_holds(rs, more))

def row(sets: List<&2, List<&2, Rule>>, +g: List<&2, String>, rest: List<&2, Bool>) -> List<&2, Bool>:
  match sets:
    case Nil{}:
      rest
    case rs <> more:
      set_holds(rs, g) <> row(more, g, rest)

def holds(+sets: List<&2, List<&2, Rule>>, groups: List<&2, List<&2, String>>) -> List<&2, Bool>:
  match groups:
    case Nil{}:
      Nil{}
    case g <> more:
      row(sets, g, holds(sets, more))

def is_sep(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Tp.is_ws(Chr{x}), Bool.or(U32.is_eq(x, 95), Bool.or(U32.is_eq(x, 46), U32.is_eq(x, 58))))

def dash.at(sep: Bool, run: Bool, c: Char, rest: Bool -> String) -> String:
  match sep:
    case True{}:
      match run:
        case True{}:
          rest(True{})
        case False{}:
          SCon{'-', rest(True{})}
    case False{}:
      SCon{c, rest(False{})}

def dash.go(s: String, run: Bool) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      dash.at(is_sep(c), run, c, r => dash.go(t, r))

def dash(s: String) -> String:
  dash.go(s, False{})

def dashes(ts: List<&2, String>) -> List<&2, String>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> more:
      dash(t) <> dashes(more)
