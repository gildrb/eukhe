import Base
import ./parse.bend as GParse
import ./items.bend as GItems
import ./match.bend as GMatch

def check.r(r: Result<&2, &2, GParse.Err, GParse.Glob>) -> Maybe<&2, GParse.Err>:
  match r:
    case Fail{e}:
      Some{e}
    case Done{g}:
      None{}

def check(p: String) -> Maybe<&2, GParse.Err>:
  check.r(GParse.parse(p))

def compile.r(+o: GItems.Opts, r: Result<&2, &2, GParse.Err, GParse.Glob>, rest: List<&2, List<&2, GItems.It>>) -> List<&2, List<&2, GItems.It>>:
  match r:
    case Fail{e}:
      rest
    case Done{g}:
      List.append(&2, List<&2, GItems.It>, GItems.items(o, g), rest)

def compile(+o: GItems.Opts, ps: List<&2, String>) -> List<&2, List<&2, GItems.It>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> r:
      compile.r(o, GParse.parse(p), compile(o, r))

def hit_any(ss: List<&2, String>, +xs: List<&2, List<&2, GItems.It>>) -> Bool:
  match ss:
    case Nil{}:
      False{}
    case s <> r:
      GMatch.or_else(GMatch.any_full(GItems.bytes(s), xs), u => hit_any(r, xs))

def groups(ks: List<&2, Nat>, +xs: List<&2, List<&2, GItems.It>>, +ss: List<&2, String>) -> List<&2, Bool>:
  match ks:
    case Nil{}:
      Nil{}
    case +k <> r:
      hit_any(List.take(&2, String, ss, k), xs) <> groups(r, xs, List.drop(&2, String, ss, k))

def match_groups(+o: GItems.Opts, ps: List<&2, String>, ss: List<&2, String>, ks: List<&2, Nat>) -> List<&2, Bool>:
  groups(ks, compile(o, ps), ss)

def rules(ks: List<&2, Nat>, +o: GItems.Opts, +ps: List<&2, String>, +ss: List<&2, String>) -> List<&2, Bool>:
  match ks:
    case Nil{}:
      Nil{}
    case +k <> r:
      hit_any(ss, compile(o, List.take(&2, String, ps, k))) <> rules(r, o, List.drop(&2, String, ps, k), ss)

type IR is Data:
  IGlob{xs: List<&2, List<&2, GItems.It>>, anchored: Bool, negated: Bool, dir_only: Bool}
  IAll{prefix: String}
  ISkip{}

def ir(p: String, c: Nat) -> IR:
  match c:
    case 0n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), False{}, False{}, False{}}
    case 1n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), True{}, False{}, False{}}
    case 2n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), False{}, True{}, False{}}
    case 3n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), True{}, True{}, False{}}
    case 4n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), False{}, False{}, True{}}
    case 5n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), True{}, False{}, True{}}
    case 6n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), False{}, True{}, True{}}
    case 7n:
      IGlob{compile(GItems.Opts{True{}, False{}}, [p]), True{}, True{}, True{}}
    case 8n:
      IAll{p}
    case 9n+k:
      ISkip{}

def irs(ps: List<&2, String>, cs: List<&2, Nat>, acc: List<&2, IR>) -> List<&2, IR>:
  match ps cs:
    case Nil{} cs:
      acc
    case p <> pr Nil{}:
      acc
    case p <> pr c <> cr:
      irs(pr, cr, ir(p, c) <> acc)

def after_slashes.k(sl: Bool, t: String, rest: List<&2, String>) -> List<&2, String>:
  match sl:
    case True{}:
      t <> rest
    case False{}:
      rest

def after_slashes(s: String) -> List<&2, String>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, +t}:
      after_slashes.k(GParse.is_c(c, 47), t, after_slashes(t))

def glob_hit(anchored: Bool, +path: String, +xs: List<&2, List<&2, GItems.It>>) -> Bool:
  match anchored:
    case True{}:
      GMatch.any_full(GItems.bytes(path), xs)
    case False{}:
      hit_any(path <> after_slashes(path), xs)

def decide.hit(hit: Bool, negated: Bool, rest: Unit -> Bool) -> Bool:
  match hit:
    case True{}:
      Bool.not(negated)
    case False{}:
      rest(Unit{})

def decide.glob(skip: Bool, xs: List<&2, List<&2, GItems.It>>, anchored: Bool, negated: Bool, +path: String, rest: Unit -> Bool) -> Bool:
  match skip:
    case True{}:
      rest(Unit{})
    case False{}:
      decide.hit(glob_hit(anchored, path, xs), negated, rest)

def decide.all(under: Bool, rest: Unit -> Bool) -> Bool:
  match under:
    case True{}:
      True{}
    case False{}:
      rest(Unit{})

def decide.r(r: IR, +path: String, +dir: Bool, rest: Unit -> Bool) -> Bool:
  match r:
    case IGlob{xs, anchored, negated, dir_only}:
      decide.glob(Bool.and(dir_only, Bool.not(dir)), xs, anchored, negated, path, rest)
    case IAll{prefix}:
      decide.all(String.starts_with(path, prefix), rest)
    case ISkip{}:
      rest(Unit{})

def decide(rs: List<&2, IR>, +path: String, +dir: Bool) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> t:
      decide.r(r, path, dir, u => decide(t, path, dir))

def split_dir.cons(+c: Char, r: String & Bool) -> String & Bool:
  match r:
    case (t, d):
      (SCon{c, t}, d)

def split_dir.last(+c: Char, sl: Bool) -> String & Bool:
  match sl:
    case True{}:
      ("", True{})
    case False{}:
      (SCon{c, SNil{}}, False{})

def split_dir(s: String) -> String & Bool:
  match s:
    case SNil{}:
      ("", False{})
    case SCon{+c, t}:
      match t:
        case SNil{}:
          split_dir.last(c, GParse.is_c(c, 47))
        case SCon{x, u}:
          split_dir.cons(c, split_dir(SCon{x, u}))

def ignored.e(+rs: List<&2, IR>, e: String & Bool) -> Bool:
  match e:
    case (+path, +dir):
      decide(rs, path, dir)

def ignored.go(es: List<&2, String>, +rs: List<&2, IR>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> r:
      ignored.e(rs, split_dir(e)) <> ignored.go(r, rs)

def ignored(ps: List<&2, String>, cs: List<&2, Nat>, es: List<&2, String>) -> List<&2, Bool>:
  ignored.go(es, irs(ps, cs, Nil{}))

def ws(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_le(9, x), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_le(8192, x), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def trim_start.k(w: Bool, c: Char, t: String, rest: String) -> String:
  match w:
    case True{}:
      rest
    case False{}:
      SCon{c, t}

def trim_start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      trim_start.k(ws(c), c, t, trim_start(t))

def trim(s: String) -> String:
  String.reverse(trim_start(String.reverse(trim_start(s))))

def wild(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          Bool.or(Bool.or(U32.is_eq(x, 42), Bool.or(U32.is_eq(x, 63), U32.is_eq(x, 91))), wild(t))

def after_slash.k(sl: Bool, t: String, rest: Maybe<&2, String>) -> Maybe<&2, String>:
  match sl:
    case True{}:
      Some{t}
    case False{}:
      rest

def after_slash(s: String) -> Maybe<&2, String>:
  match s:
    case SNil{}:
      None{}
    case SCon{c, +t}:
      after_slash.k(GParse.is_c(c, 47), t, after_slash(t))

def bare.k(s: String, m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      s
    case Some{t}:
      t

def bare(+s: String) -> String:
  bare.k(s, after_slash(s))

def allow.g(r: Result<&2, &2, GParse.Err, GParse.Glob>, +sel: String) -> Bool:
  match r:
    case Fail{e}:
      False{}
    case Done{g}:
      hit_any([sel, bare(sel)], GItems.items(GItems.Opts{False{}, False{}}, g))

def allow.w(w: Bool, +sel: String, +p: String) -> Bool:
  match w:
    case True{}:
      allow.g(GParse.parse(p), sel)
    case False{}:
      Bool.or(String.eq(p, sel), String.eq(p, bare(sel)))

def allow.e(e: Bool, +sel: String, +p: String) -> Bool:
  match e:
    case True{}:
      False{}
    case False{}:
      allow.w(wild(p), sel, p)

def allow.t(+sel: String, +p: String) -> Bool:
  allow.e(String.is_empty(p), sel, p)

def allow1(+sel: String, p: String) -> Bool:
  allow.t(sel, trim(p))

def allowed(+sel: String, ps: List<&2, String>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> r:
      GMatch.or_else(allow1(sel, p), u => allowed(sel, r))
