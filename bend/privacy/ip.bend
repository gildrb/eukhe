import Base
import ./context.bend as Cx

type Sym is Data:
  Dig{c: Char}
  Hx{c: Char}
  Col{}
  Dot{}
  Let{}
  Und{}
  Dash{}
  Oth{}

def Sym.when(hit: Bool, y: Sym, miss: Sym) -> Sym:
  match hit:
    case True{}:
      y
    case False{}:
      miss

def Sym.of(c: Char) -> Sym:
  match c:
    case Chr{+x}:
      Sym.when(Cx.in(x, 48, 57), Dig{Chr{x}}, Sym.when(Cx.in(x, 97, 102), Hx{Chr{x}}, Sym.when(Cx.in(x, 65, 70), Hx{Chr{x}}, Sym.when(U32.is_eq(x, 58), Col{}, Sym.when(U32.is_eq(x, 46), Dot{}, Sym.when(Cx.in(x, 103, 122), Let{}, Sym.when(Cx.in(x, 71, 90), Let{}, Sym.when(U32.is_eq(x, 95), Und{}, Sym.when(U32.is_eq(x, 170), Und{}, Sym.when(U32.is_eq(x, 45), Dash{}, Oth{}))))))))))

def Sym.list(s: String) -> List<&2, Sym>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      Sym.of(c) <> Sym.list(t)

def Sym.free(y: Sym) -> Bool:
  match y:
    case Dig{c}:
      False{}
    case Hx{c}:
      False{}
    case Col{}:
      False{}
    case Dot{}:
      False{}
    case Let{}:
      False{}
    case Und{}:
      False{}
    case Dash{}:
      True{}
    case Oth{}:
      True{}

def Sym.alnum(y: Sym) -> Bool:
  match y:
    case Dig{c}:
      True{}
    case Hx{c}:
      True{}
    case Col{}:
      False{}
    case Dot{}:
      False{}
    case Let{}:
      True{}
    case Und{}:
      False{}
    case Dash{}:
      False{}
    case Oth{}:
      False{}

def Sym.word(y: Sym) -> Bool:
  match y:
    case Dig{c}:
      True{}
    case Hx{c}:
      True{}
    case Col{}:
      False{}
    case Dot{}:
      False{}
    case Let{}:
      True{}
    case Und{}:
      True{}
    case Dash{}:
      False{}
    case Oth{}:
      False{}

type Cut is Data:
  Cut{s: String, rest: List<&2, Sym>}

def run.cons(c: Char, r: Cut) -> Cut:
  match r:
    case Cut{h, rest}:
      Cut{SCon{c, h}, rest}

def run(ss: List<&2, Sym>) -> Cut:
  match ss:
    case Nil{}:
      Cut{SNil{}, Nil{}}
    case y <> t:
      match y:
        case Dig{c}:
          run.cons(c, run(t))
        case Hx{c}:
          run.cons(c, run(t))
        case Col{}:
          Cut{SNil{}, Col{} <> t}
        case Dot{}:
          Cut{SNil{}, Dot{} <> t}
        case Let{}:
          Cut{SNil{}, Let{} <> t}
        case Und{}:
          Cut{SNil{}, Und{} <> t}
        case Dash{}:
          Cut{SNil{}, Dash{} <> t}
        case Oth{}:
          Cut{SNil{}, Oth{} <> t}

def drun(ss: List<&2, Sym>) -> Cut:
  match ss:
    case Nil{}:
      Cut{SNil{}, Nil{}}
    case y <> t:
      match y:
        case Dig{c}:
          run.cons(c, drun(t))
        case Hx{c}:
          Cut{SNil{}, Hx{c} <> t}
        case Col{}:
          Cut{SNil{}, Col{} <> t}
        case Dot{}:
          Cut{SNil{}, Dot{} <> t}
        case Let{}:
          Cut{SNil{}, Let{} <> t}
        case Und{}:
          Cut{SNil{}, Und{} <> t}
        case Dash{}:
          Cut{SNil{}, Dash{} <> t}
        case Oth{}:
          Cut{SNil{}, Oth{} <> t}

def le255(a: Char, b: Char, c: Char) -> Bool:
  match a b c:
    case Chr{+x} Chr{+y} Chr{z}:
      Bool.or(U32.is_lt(x, 50), Bool.and(U32.is_eq(x, 50), Bool.or(U32.is_lt(y, 53), Bool.and(U32.is_eq(y, 53), U32.is_le(z, 53)))))

def oct_ok(ds: String) -> Bool:
  match ds:
    case SNil{}:
      False{}
    case SCon{+a, t1}:
      match t1:
        case SNil{}:
          True{}
        case SCon{b, t2}:
          match t2:
            case SNil{}:
              Bool.not(Char.is_eq(a, '0'))
            case SCon{c, t3}:
              match t3:
                case SNil{}:
                  Bool.and(Bool.not(Char.is_eq(a, '0')), le255(a, b, c))
                case SCon{d, t4}:
                  False{}

type Quad is Data:
  Quad{a: String, b: String, c: String, d: String}

type QCut is Data:
  QCut{q: Quad, rest: List<&2, Sym>}

def oct.ok(ok: Bool, +ds: String, +rest: List<&2, Sym>) -> Maybe<&2, Cut>:
  match ok:
    case True{}:
      Some{Cut{ds, rest}}
    case False{}:
      None{}

def oct.of(r: Cut) -> Maybe<&2, Cut>:
  match r:
    case Cut{+ds, rest}:
      oct.ok(oct_ok(ds), ds, rest)

def oct(ss: List<&2, Sym>) -> Maybe<&2, Cut>:
  oct.of(drun(ss))

def dot_oct(ss: List<&2, Sym>) -> Maybe<&2, Cut>:
  match ss:
    case Nil{}:
      None{}
    case y <> t:
      match y:
        case Dot{}:
          oct(t)
        case Dig{c}:
          None{}
        case Hx{c}:
          None{}
        case Col{}:
          None{}
        case Let{}:
          None{}
        case Und{}:
          None{}
        case Dash{}:
          None{}
        case Oth{}:
          None{}

def quad.d(+a: String, +b: String, +c: String, m: Maybe<&2, Cut>) -> Maybe<&2, QCut>:
  match m:
    case None{}:
      None{}
    case Some{Cut{d, rest}}:
      Some{QCut{Quad{a, b, c, d}, rest}}

def quad.c(+a: String, +b: String, m: Maybe<&2, Cut>) -> Maybe<&2, QCut>:
  match m:
    case None{}:
      None{}
    case Some{Cut{c, rest}}:
      quad.d(a, b, c, dot_oct(rest))

def quad.b(+a: String, m: Maybe<&2, Cut>) -> Maybe<&2, QCut>:
  match m:
    case None{}:
      None{}
    case Some{Cut{b, rest}}:
      quad.c(a, b, dot_oct(rest))

def quad.a(m: Maybe<&2, Cut>) -> Maybe<&2, QCut>:
  match m:
    case None{}:
      None{}
    case Some{Cut{a, rest}}:
      quad.b(a, dot_oct(rest))

def quad(ss: List<&2, Sym>) -> Maybe<&2, QCut>:
  quad.a(oct(ss))

type Addr is Data:
  Full{gs: List<&2, String>, q: Maybe<&2, Quad>}
  Gap{l: List<&2, String>, r: List<&2, String>, q: Maybe<&2, Quad>}

type Acc is Data:
  Acc{gap: Bool, l: List<&2, String>, r: List<&2, String>}

type Mode is Data:
  Begin{}
  Grp{start: List<&2, Sym>, room: Nat}
  Long{start: List<&2, Sym>}
  Open{}

type Read is Data:
  Got{a: Addr, rest: List<&2, Sym>}
  Bad{}

def Acc.push(acc: Acc, g: String) -> Acc:
  match acc:
    case Acc{gap, l, r}:
      match gap:
        case False{}:
          Acc{False{}, List.append(&2, String, l, [g]), r}
        case True{}:
          Acc{True{}, l, List.append(&2, String, r, [g])}

def Acc.addr(acc: Acc, q: Maybe<&2, Quad>) -> Addr:
  match acc:
    case Acc{gap, l, r}:
      match gap:
        case False{}:
          Full{l, q}
        case True{}:
          Gap{l, r, q}

def finish(acc: Acc, q: Maybe<&2, Quad>, rest: List<&2, Sym>) -> Read:
  Got{Acc.addr(acc, q), rest}

def quad_end(acc: Acc, m: Maybe<&2, QCut>) -> Read:
  match m:
    case None{}:
      Bad{}
    case Some{QCut{q, rest}}:
      finish(acc, Some{q}, rest)

def group.of(r: Cut) -> String:
  match r:
    case Cut{g, rest}:
      g

def group(start: List<&2, Sym>) -> String:
  group.of(run(start))

def read.stop(m: Mode, acc: Acc, rest: List<&2, Sym>) -> Read:
  match m:
    case Begin{}:
      Bad{}
    case Grp{start, room}:
      finish(Acc.push(acc, group(start)), None{}, rest)
    case Long{start}:
      Bad{}
    case Open{}:
      finish(acc, None{}, rest)

def read.colon(m: Mode, acc: Acc, rest: List<&2, Sym>) -> Read:
  match m:
    case Begin{}:
      Bad{}
    case Grp{start, room}:
      Bad{}
    case Long{start}:
      Bad{}
    case Open{}:
      finish(acc, None{}, rest)

def read(ss: List<&2, Sym>, m: Mode, acc: Acc) -> Read:
  match ss:
    case Nil{}:
      match m:
        case Begin{}:
          Bad{}
        case Grp{start, room}:
          finish(Acc.push(acc, group(start)), None{}, Nil{})
        case Long{start}:
          Bad{}
        case Open{}:
          finish(acc, None{}, Nil{})
    case y <> +t:
      match y:
        case Dig{c}:
          match m:
            case Begin{}:
              read(t, Grp{Dig{c} <> t, 3n}, acc)
            case Grp{start, room}:
              match room:
                case 0n:
                  read(t, Long{start}, acc)
                case 1n+p:
                  read(t, Grp{start, p}, acc)
            case Long{start}:
              read(t, Long{start}, acc)
            case Open{}:
              read(t, Grp{Dig{c} <> t, 3n}, acc)
        case Hx{c}:
          match m:
            case Begin{}:
              read(t, Grp{Hx{c} <> t, 3n}, acc)
            case Grp{start, room}:
              match room:
                case 0n:
                  read(t, Long{start}, acc)
                case 1n+p:
                  read(t, Grp{start, p}, acc)
            case Long{start}:
              read(t, Long{start}, acc)
            case Open{}:
              read(t, Grp{Hx{c} <> t, 3n}, acc)
        case Col{}:
          match t:
            case Nil{}:
              match m:
                case Begin{}:
                  Bad{}
                case Grp{start, room}:
                  Bad{}
                case Long{start}:
                  Bad{}
                case Open{}:
                  finish(acc, None{}, [Col{}])
            case z <> u:
              match z:
                case Col{}:
                  match m:
                    case Begin{}:
                      read(u, Open{}, Acc{True{}, Nil{}, Nil{}})
                    case Grp{start, room}:
                      match acc:
                        case Acc{gap, l, r}:
                          match gap:
                            case False{}:
                              read(u, Open{}, Acc{True{}, List.append(&2, String, l, [group(start)]), r})
                            case True{}:
                              Bad{}
                    case Long{start}:
                      Bad{}
                    case Open{}:
                      finish(acc, None{}, Col{} <> t)
                case Dig{c}:
                  match m:
                    case Begin{}:
                      Bad{}
                    case Grp{start, room}:
                      read(t, Open{}, Acc.push(acc, group(start)))
                    case Long{start}:
                      Bad{}
                    case Open{}:
                      finish(acc, None{}, Col{} <> t)
                case Hx{c}:
                  match m:
                    case Begin{}:
                      Bad{}
                    case Grp{start, room}:
                      read(t, Open{}, Acc.push(acc, group(start)))
                    case Long{start}:
                      Bad{}
                    case Open{}:
                      finish(acc, None{}, Col{} <> t)
                case Dot{}:
                  read.colon(m, acc, Col{} <> t)
                case Let{}:
                  read.colon(m, acc, Col{} <> t)
                case Und{}:
                  read.colon(m, acc, Col{} <> t)
                case Dash{}:
                  read.colon(m, acc, Col{} <> t)
                case Oth{}:
                  read.colon(m, acc, Col{} <> t)
        case Dot{}:
          match m:
            case Begin{}:
              Bad{}
            case Grp{start, room}:
              quad_end(acc, quad(start))
            case Long{start}:
              quad_end(acc, quad(start))
            case Open{}:
              finish(acc, None{}, Dot{} <> t)
        case Let{}:
          read.stop(m, acc, Let{} <> t)
        case Und{}:
          read.stop(m, acc, Und{} <> t)
        case Dash{}:
          read.stop(m, acc, Dash{} <> t)
        case Oth{}:
          read.stop(m, acc, Oth{} <> t)

def Quad.n(q: Maybe<&2, Quad>) -> Nat:
  match q:
    case None{}:
      0n
    case Some{x}:
      2n

def counted(a: Addr) -> Bool:
  match a:
    case Full{+gs, q}:
      Nat.is_eq(Nat.add(List.length(&2, String, gs), Quad.n(q)), 8n)
    case Gap{+l, +r, q}:
      +n = Nat.add(Nat.add(List.length(&2, String, l), List.length(&2, String, r)), Quad.n(q))
      Bool.and(Nat.is_le(3n, n), Nat.is_le(n, 7n))

def dig_in(g: String) -> Bool:
  match g:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(Char.is_digit(c), dig_in(t))

def digs(gs: List<&2, String>) -> Bool:
  match gs:
    case Nil{}:
      False{}
    case g <> rest:
      Bool.or(dig_in(g), digs(rest))

def digit(a: Addr) -> Bool:
  match a:
    case Full{gs, q}:
      Bool.or(digs(gs), Maybe.is_some(&2, Quad, q))
    case Gap{l, r, q}:
      Bool.or(digs(l), Bool.or(digs(r), Maybe.is_some(&2, Quad, q)))

def ans(ok: Bool, n: Nat) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      Some{n}
    case False{}:
      None{}

def last2(s: String, p: Maybe<&2, Char>, q: Maybe<&2, Char>) -> Maybe<&2, Char> & Maybe<&2, Char>:
  match s:
    case SNil{}:
      (p, q)
    case SCon{c, t}:
      last2(t, q, Some{c})

def last.of(r: Maybe<&2, Char> & Maybe<&2, Char>) -> Maybe<&2, Char>:
  match r:
    case (p, q):
      q

def last(s: String) -> Maybe<&2, Char>:
  last.of(last2(s, None{}, None{}))

def edge6(m: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{c}:
      Sym.free(Sym.of(c))

def after6(rest: List<&2, Sym>) -> Bool:
  match rest:
    case Nil{}:
      True{}
    case y <> t:
      Sym.free(y)

def pad(+g: String) -> String:
  String.append(String.repeat("0", Nat.sub(4n, String.length(g))), String.to_lower(g))

def hexs(gs: List<&2, String>) -> String:
  match gs:
    case Nil{}:
      SNil{}
    case g <> rest:
      String.append(pad(g), hexs(rest))

def dval(s: String, acc: U32) -> U32:
  match s:
    case SNil{}:
      acc
    case SCon{Chr{x}, t}:
      dval(t, U32.add(U32.mul(acc, 10), U32.sub(x, 48)))

def nib(+v: U32) -> Char:
  Chr{U32.add(v, U32.add(48, U32.mul(Bool.to_u32(U32.is_ge(v, 10)), 39)))}

def byte(+v: U32, rest: String) -> String:
  SCon{nib(U32.shrn(v, 4n)), SCon{nib(U32.and(v, 15)), rest}}

def hexq(q: Quad) -> String:
  match q:
    case Quad{a, b, c, d}:
      byte(dval(a, 0), byte(dval(b, 0), byte(dval(c, 0), byte(dval(d, 0), SNil{}))))

def mhexq(q: Maybe<&2, Quad>) -> String:
  match q:
    case None{}:
      SNil{}
    case Some{x}:
      hexq(x)

def value6(a: Addr) -> String:
  match a:
    case Full{gs, q}:
      String.append(hexs(gs), mhexq(q))
    case Gap{+l, +r, +q}:
      +n = Nat.add(Nat.add(List.length(&2, String, l), List.length(&2, String, r)), Quad.n(q))
      String.append(hexs(List.append(&2, String, l, List.append(&2, String, List.replicate(String, Nat.sub(8n, n), "0"), r))), mhexq(q))

def special6(+v: String) -> Bool:
  +o = String.drop(v, 24n)
  Bool.and(Bool.or(String.starts_with(v, "000000000000000000000000"), String.starts_with(v, "00000000000000000000ffff")), Bool.or(String.starts_with(o, "00"), Bool.or(String.starts_with(o, "7f"), String.starts_with(o, "ff"))))

def v6.got(n: Nat, r: Read) -> Maybe<&2, Nat>:
  match r:
    case Bad{}:
      None{}
    case Got{+a, +rest}:
      ans(Bool.and(Bool.and(Bool.and(counted(a), digit(a)), Bool.not(special6(value6(a)))), after6(rest)), Nat.sub(n, List.length(&2, Sym, rest)))

def v6.go(ok: Bool, s: String) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      +ss = Sym.list(s)
      v6.got(List.length(&2, Sym, ss), read(ss, Begin{}, Acc{False{}, Nil{}, Nil{}}))
    case False{}:
      None{}

def v6(before: String, s: String) -> Maybe<&2, Nat>:
  v6.go(edge6(last(before)), s)

def first_ok(q: Quad) -> Bool:
  match q:
    case Quad{+a, b, c, d}:
      Bool.not(Bool.or(String.eq(a, "0"), Bool.or(String.eq(a, "127"), String.eq(a, "255"))))

def after4.sep(rest: List<&2, Sym>) -> Bool:
  match rest:
    case Nil{}:
      True{}
    case y <> t:
      Bool.not(Sym.alnum(y))

def after4(rest: List<&2, Sym>) -> Bool:
  match rest:
    case Nil{}:
      True{}
    case y <> t:
      match y:
        case Dig{c}:
          False{}
        case Hx{c}:
          False{}
        case Col{}:
          True{}
        case Dot{}:
          after4.sep(t)
        case Let{}:
          False{}
        case Und{}:
          False{}
        case Dash{}:
          after4.sep(t)
        case Oth{}:
          True{}

def alpha(m: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{c}:
      match c:
        case Chr{+x}:
          Bool.or(Cx.in(x, 65, 90), Cx.in(x, 97, 122))

def Sym.edge4(y: Sym) -> Bool:
  match y:
    case Dig{c}:
      False{}
    case Hx{c}:
      False{}
    case Col{}:
      True{}
    case Dot{}:
      False{}
    case Let{}:
      False{}
    case Und{}:
      False{}
    case Dash{}:
      True{}
    case Oth{}:
      True{}

def edge4(r: Maybe<&2, Char> & Maybe<&2, Char>) -> Bool:
  match r:
    case (p, q):
      match q:
        case None{}:
          True{}
        case Some{+c}:
          Bool.and(Sym.edge4(Sym.of(c)), Bool.not(Bool.and(Char.is_eq(c, '/'), alpha(p))))

def v4.got(n: Nat, m: Maybe<&2, QCut>) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      None{}
    case Some{QCut{q, +rest}}:
      ans(Bool.and(first_ok(q), after4(rest)), Nat.sub(n, List.length(&2, Sym, rest)))

def v4.go(ok: Bool, s: String) -> Maybe<&2, Nat>:
  match ok:
    case True{}:
      +ss = Sym.list(s)
      v4.got(List.length(&2, Sym, ss), quad(ss))
    case False{}:
      None{}

def v4(+before: String, s: String) -> Maybe<&2, Nat>:
  v4.go(Bool.and(edge4(last2(before, None{}, None{})), Bool.not(Cx.vctx(before))), s)

def ip(+before: String, +rest: String) -> Maybe<&2, Nat>:
  Maybe.or(&2, Nat, v6(before, rest), v4(before, rest))
