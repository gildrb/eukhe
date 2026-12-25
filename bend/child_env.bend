import Base

type Var is Data:
  Var{name: String, value: String}

def Var.name(v: Var) -> String:
  match v:
    case Var{n, x}:
      n

def In(+x: Var, xs: List<&2, Var>) -> Type:
  match xs:
    case Nil{}:
      Empty
    case +w <> t:
      Or({x == w : Var}, In(x, t))

def up(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      SCon{Char.to_upper(c), up(t)}

def patterns() -> List<&2, String>:
  ["API_KEY", "APIKEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "PRIVATE_KEY", "ACCESS_KEY"]

def listed.at(ns: List<&2, String>, +u: String) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case r <> rest:
      String.eq(r, u)

def listed.go(ns: List<&2, String>, +u: String, hit: Bool) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case r <> +rest:
      match hit:
        case True{}:
          True{}
        case False{}:
          listed.go(rest, u, listed.at(rest, u))

def listed(+ns: List<&2, String>, +u: String) -> Bool:
  listed.go(ns, u, listed.at(ns, u))

def matched.at(ps: List<&2, String>, +u: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      String.contains(u, p)

def matched.go(ps: List<&2, String>, +u: String, hit: Bool) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> +rest:
      match hit:
        case True{}:
          True{}
        case False{}:
          matched.go(rest, u, matched.at(rest, u))

def matched(+ps: List<&2, String>, +u: String) -> Bool:
  matched.go(ps, u, matched.at(ps, u))

def registered(reg: List<&2, String>, n: String) -> Bool:
  listed(reg, up(n))

def cred(+reg: List<&2, String>, n: String) -> Bool:
  +u = up(n)
  Bool.or(listed(reg, u), matched(patterns(), u))

def passes.pat(hit: Bool, keep: List<&2, String>, +n: String) -> Bool:
  match hit:
    case True{}:
      listed(keep, n)
    case False{}:
      True{}

def passes.reg(hit: Bool, +u: String, keep: List<&2, String>, +n: String) -> Bool:
  match hit:
    case True{}:
      False{}
    case False{}:
      passes.pat(matched(patterns(), u), keep, n)

def passes(+reg: List<&2, String>, keep: List<&2, String>, +n: String) -> Bool:
  +u = up(n)
  passes.reg(listed(reg, u), u, keep, n)

def named(+n: String, xs: List<&2, Var>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case v <> rest:
      Bool.or(String.eq(Var.name(v), n), named(n, rest))

def under.put(hit: Bool, v: Var, r: List<&2, Var>) -> List<&2, Var>:
  match hit:
    case True{}:
      r
    case False{}:
      v <> r

def under(base: List<&2, Var>, +over: List<&2, Var>) -> List<&2, Var>:
  match base:
    case Nil{}:
      Nil{}
    case +v <> rest:
      under.put(named(Var.name(v), over), v, under(rest, over))

def merge(base: List<&2, Var>, +over: List<&2, Var>) -> List<&2, Var>:
  List.append(&2, Var, over, under(base, over))

def keep.put(ok: Bool, v: Var, r: List<&2, Var>) -> List<&2, Var>:
  match ok:
    case True{}:
      v <> r
    case False{}:
      r

def keep(+reg: List<&2, String>, +ks: List<&2, String>, xs: List<&2, Var>) -> List<&2, Var>:
  match xs:
    case Nil{}:
      Nil{}
    case +v <> rest:
      keep.put(passes(reg, ks, Var.name(v)), v, keep(reg, ks, rest))

def child(+reg: List<&2, String>, +ks: List<&2, String>, base: List<&2, Var>, over: List<&2, Var>) -> List<&2, Var>:
  keep(reg, ks, merge(base, over))
