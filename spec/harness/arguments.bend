import Base
import ../../bend/arg_repair.bend as Ar

def member(+s: String, xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(String.eq(s, x), member(s, t))

def sent_keys(args: List<&2, Ar.Arg>) -> List<&2, String>:
  match args:
    case Nil{}:
      Nil{}
    case a <> t:
      match a:
        case Ar.Arg{k, p, v}:
          k <> sent_keys(t)

def decoding.keep(drop: Bool, p: String) -> Maybe<&2, String>:
  match drop:
    case True{}:
      None{}
    case False{}:
      Some{p}

def decoding(+ks: List<&2, String>, +k: String, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{+p}:
      decoding.keep(Bool.or(String.eq(p, k), member(p, ks)), p)

def key_read.of(dm: Maybe<&2, String>, k: String) -> String:
  match dm:
    case None{}:
      k
    case Some{p}:
      p

def key_read(+ks: List<&2, String>, a: Ar.Arg) -> String:
  match a:
    case Ar.Arg{+k, p, v}:
      key_read.of(decoding(ks, k, p), k)

def first_text.at(hit: Bool, x: String, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      r

def first_text(+k: String, kvs: List<&2, Ar.KV>) -> Maybe<&2, String>:
  match kvs:
    case Nil{}:
      None{}
    case e <> t:
      match e:
        case Ar.KV{+x, c}:
          first_text.at(String.eq(k, x), c, first_text(k, t))

def declared_names(ps: List<&2, Ar.Prop>) -> List<&2, String>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> t:
      match p:
        case Ar.Prop{n, k, i}:
          n <> declared_names(t)

def declared.at(hit: Bool, p: Ar.Prop, r: Maybe<&2, Ar.Prop>) -> Maybe<&2, Ar.Prop>:
  match hit:
    case True{}:
      Some{p}
    case False{}:
      r

def declared(+k: String, ps: List<&2, Ar.Prop>) -> Maybe<&2, Ar.Prop>:
  match ps:
    case Nil{}:
      None{}
    case p <> t:
      match p:
        case Ar.Prop{+n, i, j}:
          declared.at(String.eq(k, n), Ar.Prop{n, i, j}, declared(k, t))

def is_some(m: Maybe<&2, Ar.Prop>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{p}:
      True{}

def name_of.at(dec: Bool, al: Maybe<&2, String>, k: String) -> String:
  match dec:
    case True{}:
      k
    case False{}:
      match al:
        case None{}:
          k
        case Some{c}:
          c

def name_of(+ps: List<&2, Ar.Prop>, +als: List<&2, Ar.KV>, +k: String) -> String:
  name_of.at(is_some(declared(k, ps)), first_text(k, als), k)

def names(+ps: List<&2, Ar.Prop>, +als: List<&2, Ar.KV>, +ks: List<&2, String>, xs: List<&2, Ar.Arg>) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case a <> t:
      name_of(ps, als, key_read(ks, a)) <> names(ps, als, ks, t)

def fresh(ns: List<&2, String>, +taken: List<&2, String>) -> Bool:
  match ns:
    case Nil{}:
      True{}
    case +n <> t:
      Bool.and(Bool.not(member(n, taken)), fresh(t, n <> taken))

def renamed(same: Bool, k: String, c: String) -> List<&2, Ar.Record>:
  match same:
    case True{}:
      Nil{}
    case False{}:
      [Ar.RAlias{k, c}]

def read_rec(c: String, v: Ar.Val, to: Maybe<&2, Ar.To>) -> List<&2, Ar.Record>:
  match to:
    case None{}:
      Nil{}
    case Some{x}:
      [Ar.RCoerce{c, v, x}]

def name.own(dec: Bool, closed: Bool, +k: String, ps: List<&2, Ar.Prop>) -> Ar.Named:
  match dec:
    case True{}:
      Ar.NAs{k}
    case False{}:
      match closed:
        case True{}:
          Ar.NUnknown{k, declared_names(ps)}
        case False{}:
          Ar.NAs{k}

def name.chain(al: Maybe<&2, String>, +c: String, ps: List<&2, Ar.Prop>) -> Ar.Named:
  match al:
    case None{}:
      Ar.NAs{c}
    case Some{e}:
      Ar.NUnknown{c, declared_names(ps)}

def name.target(h: Maybe<&2, String>, dec: Bool, closed: Bool, al: Maybe<&2, String>, +c: String, ps: List<&2, Ar.Prop>) -> Ar.Named:
  match h:
    case Some{x}:
      Ar.NRefused{c, x}
    case None{}:
      match dec:
        case True{}:
          Ar.NAs{c}
        case False{}:
          match closed:
            case True{}:
              Ar.NUnknown{c, declared_names(ps)}
            case False{}:
              name.chain(al, c, ps)

def name.alias(al: Maybe<&2, String>, dec: Bool, closed: Bool, +k: String, +ps: List<&2, Ar.Prop>, als: List<&2, Ar.KV>, rs: List<&2, Ar.KV>) -> Ar.Named:
  match al:
    case Some{+c}:
      match dec:
        case True{}:
          Ar.NAs{k}
        case False{}:
          name.target(first_text(c, rs), is_some(declared(c, ps)), closed, first_text(c, als), c, ps)
    case None{}:
      name.own(dec, closed, k, ps)

def name.refused(h: Maybe<&2, String>, sc: Ar.Schema, +als: List<&2, Ar.KV>, rs: List<&2, Ar.KV>, +k: String) -> Ar.Named:
  match h:
    case Some{x}:
      Ar.NRefused{k, x}
    case None{}:
      match sc:
        case Ar.Schema{+ps, cl}:
          name.alias(first_text(k, als), is_some(declared(k, ps)), cl, k, ps, als, rs)

def name(sc: Ar.Schema, d: Ar.Dialect, +k: String) -> Ar.Named:
  match d:
    case Ar.Dialect{als, +rs}:
      name.refused(first_text(k, rs), sc, als, rs, k)

def kind.of(t: String, s: Bool, b: Bool, i: Bool, n: Bool, o: Bool, a: Bool) -> Ar.Ty:
  match s:
    case True{}:
      Ar.KString{}
    case False{}:
      match b:
        case True{}:
          Ar.KBoolean{}
        case False{}:
          match i:
            case True{}:
              Ar.KInteger{}
            case False{}:
              match n:
                case True{}:
                  Ar.KNumber{}
                case False{}:
                  match o:
                    case True{}:
                      Ar.KObject{}
                    case False{}:
                      match a:
                        case True{}:
                          Ar.KArray{}
                        case False{}:
                          Ar.KOther{}

def kind(+t: String) -> Ar.Ty:
  kind.of(t, String.eq(t, "string"), String.eq(t, "boolean"), String.eq(t, "integer"), String.eq(t, "number"), String.eq(t, "object"), String.eq(t, "array"))

def bool_word(b: Bool) -> String:
  match b:
    case True{}:
      "true"
    case False{}:
      "false"

def lone.at(b: Bool) -> Maybe<&2, Ar.To>:
  match b:
    case True{}:
      Some{Ar.TOne{}}
    case False{}:
      None{}

def lone(it: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match it:
    case None{}:
      None{}
    case Some{t}:
      lone.at(String.eq(t, "string"))

def read_arr(sh: Ar.Shape, it: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match sh:
    case Ar.SPlain{}:
      lone(it)
    case Ar.SBrace{o}:
      lone(it)
    case Ar.SBracket{a}:
      match a:
        case True{}:
          Some{Ar.TArr{}}
        case False{}:
          None{}

def small.at(up: Bool, x: U32) -> U32:
  match up:
    case True{}:
      U32.add(x, 32)
    case False{}:
      x

def small(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          SCon{Chr{small.at(Bool.and(U32.is_ge(x, 65), U32.is_le(x, 90)), x)}, small(t)}

def lead.at(w: Bool, c: Char, t: String, r: String) -> String:
  match w:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def white.code(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_ge(x, 9), U32.is_le(x, 13)), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(Bool.and(U32.is_ge(x, 8192), U32.is_le(x, 8202)), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def white(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      white.code(x)

def lead(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      lead.at(white(c), c, t, lead(t))

def trimmed(s: String) -> String:
  String.reverse(lead(String.reverse(lead(s))))

def truth.of(yes: Bool, no: Bool) -> Maybe<&2, Ar.To>:
  match yes:
    case True{}:
      Some{Ar.TBool{True{}}}
    case False{}:
      match no:
        case True{}:
          Some{Ar.TBool{False{}}}
        case False{}:
          None{}

def truth(+w: String) -> Maybe<&2, Ar.To>:
  truth.of(member(w, ["true", "yes", "on", "1"]), member(w, ["false", "no", "off", "0"]))

def read_bool(m: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      truth(small(trimmed(s)))

def digit(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.and(U32.is_ge(x, 48), U32.is_le(x, 57))

def all_digits(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(digit(c), all_digits(t))

def integer.in(ok: Bool, text: String) -> Maybe<&2, Ar.To>:
  match ok:
    case True{}:
      Some{Ar.TNum{text}}
    case False{}:
      None{}

def not_above(+a: String, +b: String) -> Bool:
  +la = String.length(a)
  +lb = String.length(b)
  Bool.or(Nat.is_lt(la, lb), Bool.and(Nat.is_eq(la, lb), String.is_le(a, b)))

def integer.minus.at(zero: Bool, +c: String) -> Maybe<&2, Ar.To>:
  match zero:
    case True{}:
      integer.in(True{}, "0")
    case False{}:
      integer.in(not_above(c, "9223372036854775808"), SCon{'-', c})

def integer.minus(+c: String) -> Maybe<&2, Ar.To>:
  integer.minus.at(String.eq(c, "0"), c)

def integer.signed(neg: Bool, +c: String) -> Maybe<&2, Ar.To>:
  match neg:
    case True{}:
      integer.minus(c)
    case False{}:
      integer.in(not_above(c, "9223372036854775807"), c)

def nozero.at(z: Bool, c: Char, t: String, r: String) -> String:
  match z:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def nozero(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      nozero.at(Char.is_eq(c, '0'), c, t, nozero(t))

def plain_digits.fin(s: String) -> String:
  match s:
    case SNil{}:
      "0"
    case SCon{c, t}:
      SCon{c, t}

def plain_digits(s: String) -> String:
  plain_digits.fin(nozero(s))

def integer.body.at(ok: Bool, neg: Bool, d: String) -> Maybe<&2, Ar.To>:
  match ok:
    case True{}:
      integer.signed(neg, plain_digits(d))
    case False{}:
      None{}

def integer.body(neg: Bool, +d: String) -> Maybe<&2, Ar.To>:
  integer.body.at(Bool.and(Bool.not(String.is_empty(d)), all_digits(d)), neg, d)

def integer.lead(minus: Bool, plus: Bool, c: Char, t: String) -> Maybe<&2, Ar.To>:
  match minus:
    case True{}:
      integer.body(True{}, t)
    case False{}:
      match plus:
        case True{}:
          integer.body(False{}, t)
        case False{}:
          integer.body(False{}, SCon{c, t})

def integer(s: String) -> Maybe<&2, Ar.To>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, t}:
      integer.lead(Char.is_eq(c, '-'), Char.is_eq(c, '+'), c, t)

def read_int(m: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      integer(trimmed(s))

def read_num(m: Maybe<&2, String>) -> Maybe<&2, Ar.To>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      Some{Ar.TNum{x}}

def read_obj(sh: Ar.Shape) -> Maybe<&2, Ar.To>:
  match sh:
    case Ar.SPlain{}:
      None{}
    case Ar.SBrace{o}:
      match o:
        case True{}:
          Some{Ar.TObj{}}
        case False{}:
          None{}
    case Ar.SBracket{a}:
      None{}

def read_str(k: Ar.Ty, it: Maybe<&2, String>, text: Maybe<&2, String>, num: Maybe<&2, String>, sh: Ar.Shape) -> Maybe<&2, Ar.To>:
  match k:
    case Ar.KString{}:
      None{}
    case Ar.KBoolean{}:
      read_bool(text)
    case Ar.KInteger{}:
      read_int(text)
    case Ar.KNumber{}:
      read_num(num)
    case Ar.KObject{}:
      read_obj(sh)
    case Ar.KArray{}:
      read_arr(sh, it)
    case Ar.KOther{}:
      None{}

def text_of(k: Ar.Ty, text: String) -> Maybe<&2, Ar.To>:
  match k:
    case Ar.KString{}:
      Some{Ar.TStr{text}}
    case Ar.KBoolean{}:
      None{}
    case Ar.KInteger{}:
      None{}
    case Ar.KNumber{}:
      None{}
    case Ar.KObject{}:
      None{}
    case Ar.KArray{}:
      None{}
    case Ar.KOther{}:
      None{}

def read_val(+k: Ar.Ty, it: Maybe<&2, String>, v: Ar.Val) -> Maybe<&2, Ar.To>:
  match v:
    case Ar.VNull{}:
      None{}
    case Ar.VBool{b}:
      text_of(k, bool_word(b))
    case Ar.VNum{x}:
      text_of(k, x)
    case Ar.VStr{t, n, sh}:
      read_str(k, it, t, n, sh)
    case Ar.VArr{}:
      None{}
    case Ar.VObj{}:
      None{}

def read(p: Maybe<&2, Ar.Prop>, v: Ar.Val) -> Maybe<&2, Ar.To>:
  match p:
    case None{}:
      None{}
    case Some{q}:
      match q:
        case Ar.Prop{n, k, it}:
          match k:
            case None{}:
              None{}
            case Some{t}:
              read_val(kind(t), it, v)

def take.ok(same: Bool, +c: String, +to: Maybe<&2, Ar.To>, pre: List<&2, Ar.Record>, +k: String, v: Ar.Val) -> Ar.Step:
  Ar.StepOk{Ar.Out{c, to}, List.append(&2, Ar.Record, pre, List.append(&2, Ar.Record, renamed(same, k, c), read_rec(c, v, to))), Ar.Seen{c, k}}

def take.free(f: Maybe<&2, String>, +c: String, ps: List<&2, Ar.Prop>, pre: List<&2, Ar.Record>, +k: String, +v: Ar.Val) -> Ar.Step:
  match f:
    case Some{x}:
      Ar.StepNo{Ar.Ambiguous{c, x, k}}
    case None{}:
      take.ok(String.eq(c, k), c, read(declared(c, ps), v), pre, k, v)

def taken.at(hit: Bool, x: String, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      r

def taken(+c: String, ss: List<&2, Ar.Seen>) -> Maybe<&2, String>:
  match ss:
    case Nil{}:
      None{}
    case s <> t:
      match s:
        case Ar.Seen{+n, k}:
          taken.at(String.eq(c, n), k, taken(c, t))

def take.named(n: Ar.Named, ps: List<&2, Ar.Prop>, ss: List<&2, Ar.Seen>, pre: List<&2, Ar.Record>, +k: String, v: Ar.Val) -> Ar.Step:
  match n:
    case Ar.NRefused{j, x}:
      Ar.StepNo{Ar.Refused{j, x}}
    case Ar.NUnknown{j, ns}:
      Ar.StepNo{Ar.Unknown{j, ns}}
    case Ar.NAs{+c}:
      take.free(taken(c, ss), c, ps, pre, k, v)

def take.key(sc: Ar.Schema, d: Ar.Dialect, ss: List<&2, Ar.Seen>, pre: List<&2, Ar.Record>, +k: String, v: Ar.Val) -> Ar.Step:
  match sc:
    case Ar.Schema{+ps, cl}:
      take.named(name(Ar.Schema{ps, cl}, d, k), ps, ss, pre, k, v)

def take.decoded(sc: Ar.Schema, d: Ar.Dialect, ss: List<&2, Ar.Seen>, +sent: String, dm: Maybe<&2, String>, v: Ar.Val) -> Ar.Step:
  match dm:
    case None{}:
      take.key(sc, d, ss, Nil{}, sent, v)
    case Some{+p}:
      take.key(sc, d, ss, [Ar.RAlias{sent, p}], p, v)

def take(sc: Ar.Schema, d: Ar.Dialect, +ks: List<&2, String>, ss: List<&2, Ar.Seen>, a: Ar.Arg) -> Ar.Step:
  match a:
    case Ar.Arg{+k, m, v}:
      take.decoded(sc, d, ss, k, decoding(ks, k, m), v)

def walk.cons(st: Ar.Step, rest: Ar.Verdict) -> Ar.Verdict:
  match st:
    case Ar.StepOk{o, r, s}:
      match rest:
        case Ar.Repaired{os, rs}:
          Ar.Repaired{o <> os, List.append(&2, Ar.Record, r, rs)}
        case Ar.Rejected{x}:
          Ar.Rejected{x}
    case Ar.StepNo{x}:
      Ar.Rejected{x}

def walk.next(st: Ar.Step, ss: List<&2, Ar.Seen>) -> List<&2, Ar.Seen>:
  match st:
    case Ar.StepOk{o, r, s}:
      s <> ss
    case Ar.StepNo{x}:
      ss

def walk(args: List<&2, Ar.Arg>, +sc: Ar.Schema, +d: Ar.Dialect, +ks: List<&2, String>, +ss: List<&2, Ar.Seen>) -> Ar.Verdict:
  match args:
    case Nil{}:
      Ar.Repaired{Nil{}, Nil{}}
    case a <> t:
      +st = take(sc, d, ks, ss, a)
      walk.cons(st, walk(t, sc, d, ks, walk.next(st, ss)))

def repair(sc: Ar.Schema, d: Ar.Dialect, +args: List<&2, Ar.Arg>) -> Ar.Verdict:
  walk(args, sc, d, sent_keys(args), Nil{})
