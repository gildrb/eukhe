import Base
import ../bend/semver.bend as Sv
import ../bend/staging.bend as Sg
import ../bend/wire.bend as Wr
import ../bend/doc_lines.bend as Dl

def rank_spec.short(+x: Nat) -> Bool:
  Nat.is_le(List.length(&2, Sv.Dig, Sv.Num.dec(x)), 14n)

def wire_digits.go(f: Nat, q: Nat) -> Nat:
  match f:
    case 0n:
      0n
    case 1n+g:
      match q:
        case 0n:
          0n
        case 1n+p:
          +m = {1n+p : Nat}
          1n+wire_digits.go(g, Nat.div(m, 10n))

def wire_digits(n: Nat) -> Nat:
  +m = n
  1n+wire_digits.go(m, Nat.div(m, 10n))

def wire_fits(n: Nat) -> Bool:
  Nat.is_le(wire_digits(n), 14n)

def wire_nats_fit(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(wire_fits(x), wire_nats_fit(t))

def wire_dec_char(d: Nat) -> Char:
  Chr{U32.from_nat(Nat.add(48n, d))}

def wire_dec.go(f: Nat, n: Nat, acc: String) -> String:
  match f:
    case 0n:
      acc
    case 1n+g:
      match n:
        case 0n:
          acc
        case 1n+p:
          +m = {1n+p : Nat}
          wire_dec.go(g, Nat.div(m, 10n), SCon{wire_dec_char(Nat.mod(m, 10n)), acc})

def wire_dec(n: Nat, rest: String) -> String:
  +m = n
  wire_dec.go(m, Nat.div(m, 10n), SCon{wire_dec_char(Nat.mod(m, 10n)), SCon{',', rest}})

def wire_dec_str(+a: String, rest: String) -> String:
  wire_dec(String.length(a), String.append(a, rest))

def wire_bool_char(b: Bool) -> Char:
  match b:
    case True{}:
      Chr{U32.from_nat(84n)}
    case False{}:
      Chr{U32.from_nat(70n)}

def wire_dec_nats.items(xs: List<&2, Nat>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      wire_dec(x, wire_dec_nats.items(t, rest))

def wire_dec_nats(+xs: List<&2, Nat>, rest: String) -> String:
  wire_dec(List.length(&2, Nat, xs), wire_dec_nats.items(xs, rest))

def wire_dec_strs.items(xs: List<&2, String>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      wire_dec_str(x, wire_dec_strs.items(t, rest))

def wire_dec_strs(+xs: List<&2, String>, rest: String) -> String:
  wire_dec(List.length(&2, String, xs), wire_dec_strs.items(xs, rest))

def wire_opens_err(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Char.is_eq(c, 'E')

def wire_digits_all(ds: List<&2, Nat>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case Con{+d, t}:
      Bool.and(Nat.is_lt(d, 10n), wire_digits_all(t))

def wire_overlong(+ds: List<&2, Nat>) -> Bool:
  Bool.and(wire_digits_all(ds), Nat.is_lt(14n, List.length(&2, Nat, ds)))

def wire_digit_chars(ds: List<&2, Nat>, rest: String) -> String:
  match ds:
    case Nil{}:
      rest
    case Con{d, t}:
      SCon{wire_dec_char(d), wire_digit_chars(t, rest)}

def wire_items.cons(-A: Data, x: A, d: Wr.Dec<List<&2, A>>) -> Wr.Dec<List<&2, A>>:
  match d:
    case Wr.Got{xs, r}:
      Wr.Got{x <> xs, r}
    case Wr.Bad{}:
      Wr.Bad{}

def wire_items.then(-A: Data, d: Wr.Dec<A>, more: String -> Wr.Dec<List<&2, A>>) -> Wr.Dec<List<&2, A>>:
  match d:
    case Wr.Got{x, r}:
      wire_items.cons(A, x, more(r))
    case Wr.Bad{}:
      Wr.Bad{}

def wire_items(~A: Data, ~get: String -> Wr.Dec<A>, n: Nat, s: String) -> Wr.Dec<List<&2, A>>:
  match n:
    case 0n:
      Wr.Got{Nil{}, s}
    case 1n+m:
      wire_items.then(A, get(s), r => wire_items(~A, ~get, m, r))

def wire_read_list.count(~A: Data, ~get: String -> Wr.Dec<A>, d: Wr.Dec<Nat>) -> Wr.Dec<List<&2, A>>:
  match d:
    case Wr.Got{n, r}:
      wire_items(~A, ~get, n, r)
    case Wr.Bad{}:
      Wr.Bad{}

def wire_read_list(~A: Data, ~get: String -> Wr.Dec<A>, s: String) -> Wr.Dec<List<&2, A>>:
  wire_read_list.count(~A, ~get, Wr.get_nat(s))

def wire_put_items(~A: Data, ~put: A -> String -> String, xs: List<&2, A>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      put(x, wire_put_items(~A, ~put, t, rest))

def wire_spell_strs.items(xs: List<&2, String>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      Wr.put_str(x, wire_spell_strs.items(t, rest))

def wire_spell_strs(+xs: List<&2, String>, rest: String) -> String:
  Wr.put_nat(List.length(&2, String, xs), wire_spell_strs.items(xs, rest))

def wire_spell_nats.items(xs: List<&2, Nat>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      Wr.put_nat(x, wire_spell_nats.items(t, rest))

def wire_spell_nats(+xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Nat, xs), wire_spell_nats.items(xs, rest))

def wire_strs_all(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(wire_fits(String.length(x)), wire_strs_all(t))

def wire_strs_fit(+xs: List<&2, String>) -> Bool:
  Bool.and(wire_fits(List.length(&2, String, xs)), wire_strs_all(xs))

def core_mfits(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      wire_fits(x)

def wire_mfits(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      wire_fits(x)

def text_same(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, v}:
      False{}
    case SCon{x, u} SNil{}:
      False{}
    case SCon{x, u} SCon{y, v}:
      Bool.and(Char.is_eq(x, y), text_same(u, v))

def text_named(+s: String, n: Sg.Name) -> Bool:
  match n:
    case Sg.Utf{t}:
      text_same(t, s)
    case Sg.Raw{}:
      False{}

def text_has_name(+s: String, es: List<&2, Sg.Seen>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Sg.Seen{n, k}:
          Bool.or(text_named(s, n), text_has_name(s, rest))

def text_found(b: Bool, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match b:
    case True{}:
      Some{""}
    case False{}:
      m

def text_cons(c: Char, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{r}:
      Some{SCon{c, r}}

def text_unsuffix(+p: String, +s: String) -> Maybe<&2, String>:
  match s:
    case SNil{}:
      text_found(String.is_empty(p), None{})
    case SCon{c, t}:
      text_found(text_same(SCon{c, t}, p), text_cons(c, text_unsuffix(p, t)))

def proj_spell_end(e: Dl.End, rest: String) -> String:
  match e:
    case Dl.Lf{}:
      Wr.put_nat(0n, rest)
    case Dl.CrLf{}:
      Wr.put_nat(1n, rest)

def proj_spell_mend(m: Maybe<&2, Dl.End>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{e}:
      Wr.put_nat(1n, proj_spell_end(e, rest))

def proj_spell_line(l: Dl.Line, rest: String) -> String:
  match l:
    case Dl.Line{n, en}:
      Wr.put_nat(n, proj_spell_mend(en, rest))

def proj_spell(p: Dl.Proj, rest: String) -> String:
  match p:
    case Dl.Proj{b, ls}:
      Wr.put_bool(b, Wr.put_list(~Dl.Line, ~proj_spell_line, ls, rest))

def proj_lines_fit(ls: List<&2, Dl.Line>) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case l <> rest:
      match l:
        case Dl.Line{+n, en}:
          Bool.and(wire_fits(n), proj_lines_fit(rest))

def proj_fits(p: Dl.Proj) -> Bool:
  match p:
    case Dl.Proj{b, +ls}:
      Bool.and(wire_fits(List.length(&2, Dl.Line, ls)), proj_lines_fit(ls))
