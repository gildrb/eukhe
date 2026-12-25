import Base
import ./tools.bend as Tl

type Link is Data:
  Link{at: List<&2, Nat>, abs: Bool, to: List<&2, Tl.Seg>}

def Link.at(l: Link) -> List<&2, Nat>:
  match l:
    case Link{a, b, t}:
      a

def max_links() -> Nat:
  40n

def link.pick(hit: Bool, l: Link, rest: Maybe<&2, Link>) -> Maybe<&2, Link>:
  match hit:
    case True{}:
      Some{l}
    case False{}:
      rest

def link.find(ls: List<&2, Link>, +at: List<&2, Nat>) -> Maybe<&2, Link>:
  match ls:
    case Nil{}:
      None{}
    case +l <> rest:
      link.pick(Tl.ids.eq(Link.at(l), at), l, link.find(rest, at))

def look.at(+ls: List<&2, Link>, segs: List<&2, Tl.Seg>, at: List<&2, Nat>) -> Maybe<&2, Link>:
  match segs:
    case Nil{}:
      None{}
    case s <> rest:
      match s:
        case Tl.Name{n}:
          link.find(ls, n <> at)
        case Tl.Up{}:
          None{}
        case Tl.Here{}:
          None{}

def up(at: List<&2, Nat>) -> List<&2, Nat>:
  match at:
    case Nil{}:
      Nil{}
    case a <> above:
      above

type Res is Data:
  Res{at: List<&2, Nat>, looped: Bool}

def Res.at(r: Res) -> List<&2, Nat>:
  match r:
    case Res{a, l}:
      a

def Res.looped(r: Res) -> Bool:
  match r:
    case Res{a, l}:
      l

def go(fuel: Nat, segs: List<&2, Tl.Seg>, +ls: List<&2, Link>, +at: List<&2, Nat>, looped: Bool, look: Maybe<&2, Link>) -> Res:
  match fuel:
    case 0n:
      match segs:
        case Nil{}:
          Res{at, looped}
        case s <> +rest:
          match s:
            case Tl.Name{+n}:
              go(0n, rest, ls, n <> at, Bool.or(looped, Maybe.is_some(&2, Link, look)), look.at(ls, rest, n <> at))
            case Tl.Up{}:
              go(0n, rest, ls, up(at), looped, look.at(ls, rest, up(at)))
            case Tl.Here{}:
              go(0n, rest, ls, at, looped, look.at(ls, rest, at))
    case 1n+f:
      match segs:
        case Nil{}:
          Res{at, looped}
        case s <> +rest:
          match s:
            case Tl.Name{+n}:
              match look:
                case None{}:
                  go(1n+f, rest, ls, n <> at, looped, look.at(ls, rest, n <> at))
                case Some{l}:
                  match l:
                    case Link{la, abs, +to}:
                      match abs:
                        case True{}:
                          go(f, List.append(&2, Tl.Seg, to, rest), ls, Nil{}, looped, look.at(ls, List.append(&2, Tl.Seg, to, rest), Nil{}))
                        case False{}:
                          go(f, List.append(&2, Tl.Seg, to, rest), ls, at, looped, look.at(ls, List.append(&2, Tl.Seg, to, rest), at))
            case Tl.Up{}:
              go(1n+f, rest, ls, up(at), looped, look.at(ls, rest, up(at)))
            case Tl.Here{}:
              go(1n+f, rest, ls, at, looped, look.at(ls, rest, at))

def real(+ls: List<&2, Link>, +segs: List<&2, Tl.Seg>) -> Res:
  go(max_links(), segs, ls, Nil{}, False{}, look.at(ls, segs, Nil{}))

def linkfree(+ls: List<&2, Link>, at: List<&2, Nat>) -> Bool:
  match at:
    case Nil{}:
      True{}
    case a <> +above:
      Bool.and(Maybe.is_none(&2, Link, link.find(ls, a <> above)), linkfree(ls, above))

type Rule is Data:
  Tree{p: List<&2, Nat>}
  Dir{p: List<&2, Nat>}
  Named{n: Nat}

type Pol is Data:
  Pol{roots: List<&2, List<&2, Nat>>, rules: List<&2, Rule>, secret: List<&2, List<&2, Nat>>}

def Pol.roots(p: Pol) -> List<&2, List<&2, Nat>>:
  match p:
    case Pol{r, u, s}:
      r

def Pol.rules(p: Pol) -> List<&2, Rule>:
  match p:
    case Pol{r, u, s}:
      u

def Pol.secret(p: Pol) -> List<&2, List<&2, Nat>>:
  match p:
    case Pol{r, u, s}:
      s

type Cls is Data:
  Inside{}
  Outside{}
  Protected{}
  Secret{}

def under(+p: List<&2, Nat>, real: List<&2, Nat>) -> Bool:
  match real:
    case Nil{}:
      Tl.ids.eq(p, Nil{})
    case +x <> +r:
      Bool.or(Tl.ids.eq(p, x <> r), under(p, r))

def any_under(ps: List<&2, List<&2, Nat>>, +real: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(under(p, real), any_under(rest, real))

def any_ancestor(ps: List<&2, List<&2, Nat>>, +real: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case +p <> rest:
      Bool.or(Bool.and(under(real, p), Bool.not(Tl.ids.eq(real, p))), any_ancestor(rest, real))

def entries(rs: List<&2, Rule>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Tree{p}:
          p <> entries(rest)
        case Dir{p}:
          p <> entries(rest)
        case Named{n}:
          entries(rest)

def listed(ps: List<&2, List<&2, Nat>>, +p: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case q <> rest:
      Bool.or(Tl.ids.eq(p, q), listed(rest, p))

def below.pick(hit: Bool, x: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match hit:
    case True{}:
      Nil{}
    case False{}:
      x <> rest

def below(+roots: List<&2, List<&2, Nat>>, real: List<&2, Nat>) -> List<&2, Nat>:
  match real:
    case Nil{}:
      Nil{}
    case +x <> +r:
      below.pick(listed(roots, x <> r), x, below(roots, r))

def parent_is(+real: List<&2, Nat>, +p: List<&2, Nat>) -> Bool:
  match real:
    case Nil{}:
      False{}
    case x <> r:
      Tl.ids.eq(r, p)

def covers(r: Rule, +real: List<&2, Nat>, +low: List<&2, Nat>) -> Bool:
  match r:
    case Tree{p}:
      under(p, real)
    case Dir{+p}:
      Bool.or(Tl.ids.eq(real, p), parent_is(real, p))
    case Named{n}:
      Tl.elem(low, n)

def any_covers(rs: List<&2, Rule>, +real: List<&2, Nat>, +low: List<&2, Nat>) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> rest:
      Bool.or(covers(r, real, low), any_covers(rest, real, low))

def cls.pick(sec: Bool, prot: Bool, inside: Bool) -> Cls:
  match sec:
    case True{}:
      Secret{}
    case False{}:
      match prot:
        case True{}:
          Protected{}
        case False{}:
          match inside:
            case True{}:
              Inside{}
            case False{}:
              Outside{}

def protects(+pol: Pol, +real: List<&2, Nat>) -> Bool:
  Bool.or(any_covers(Pol.rules(pol), real, below(Pol.roots(pol), real)), any_ancestor(List.append(&2, List<&2, Nat>, entries(Pol.rules(pol)), Pol.secret(pol)), real))

def class_of(+pol: Pol, +real: List<&2, Nat>) -> Cls:
  cls.pick(any_under(Pol.secret(pol), real), protects(pol, real), any_under(Pol.roots(pol), real))

def demote(c: Cls, looped: Bool) -> Cls:
  match c:
    case Inside{}:
      match looped:
        case True{}:
          Outside{}
        case False{}:
          Inside{}
    case Outside{}:
      Outside{}
    case Protected{}:
      Protected{}
    case Secret{}:
      Secret{}

def class_res(+pol: Pol, r: Res) -> Cls:
  match r:
    case Res{at, looped}:
      demote(class_of(pol, at), looped)

def class(+pol: Pol, +ls: List<&2, Link>, +segs: List<&2, Tl.Seg>) -> Cls:
  class_res(pol, real(ls, segs))

def inside_ok(sec: Bool, prot: Bool, ins: Bool) -> Bool:
  Bool.and(Bool.not(sec), Bool.and(Bool.not(prot), ins))

def safe(+pol: Pol, r: Res) -> Bool:
  match r:
    case Res{+at, looped}:
      Bool.and(Bool.not(looped), inside_ok(any_under(Pol.secret(pol), at), protects(pol, at), any_under(Pol.roots(pol), at)))

def holds_at(+pol: Pol, +at: List<&2, Nat>) -> Bool:
  Bool.or(any_under(Pol.secret(pol), at), any_ancestor(Pol.secret(pol), at))

type Judged is Data:
  Judged{cls: Cls, holds: Bool}

def Judged.cls(j: Judged) -> Cls:
  match j:
    case Judged{c, h}:
      c

def Judged.holds(j: Judged) -> Bool:
  match j:
    case Judged{c, h}:
      h

def judge(+pol: Pol, +r: Res) -> Judged:
  Judged{class_res(pol, r), holds_at(pol, Res.at(r))}

type Acc is Data:
  Rd{}
  Ls{}
  Sr{holds: Bool}
  Wr{}

def read_of(c: Cls) -> List<&2, Nat>:
  match c:
    case Inside{}:
      [0n]
    case Outside{}:
      [0n]
    case Protected{}:
      [0n]
    case Secret{}:
      [0n, 6n]

def write_of(c: Cls) -> List<&2, Nat>:
  match c:
    case Inside{}:
      [1n]
    case Outside{}:
      [1n, 4n]
    case Protected{}:
      [1n, 5n]
    case Secret{}:
      [1n, 6n]

def search_of(holds: Bool, c: Cls) -> List<&2, Nat>:
  match holds:
    case True{}:
      [0n, 6n]
    case False{}:
      read_of(c)

def effs(c: Cls, a: Acc) -> List<&2, Nat>:
  match a:
    case Rd{}:
      read_of(c)
    case Ls{}:
      read_of(c)
    case Sr{h}:
      search_of(h, c)
    case Wr{}:
      write_of(c)

def Cls.inside(c: Cls) -> Bool:
  match c:
    case Inside{}:
      True{}
    case Outside{}:
      False{}
    case Protected{}:
      False{}
    case Secret{}:
      False{}

def Cls.guarded(c: Cls) -> Bool:
  match c:
    case Inside{}:
      False{}
    case Outside{}:
      False{}
    case Protected{}:
      True{}
    case Secret{}:
      True{}

def Cls.secret(c: Cls) -> Bool:
  match c:
    case Inside{}:
      False{}
    case Outside{}:
      False{}
    case Protected{}:
      False{}
    case Secret{}:
      True{}
