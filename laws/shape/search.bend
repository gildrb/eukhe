import Base
import ../../bend/shape.bend as S
import ./match.bend as ShapeMatch

def sp_try(m: Maybe<&2, S.St>, +p: Nat, more: Unit -> Maybe<&2, S.Hit>) -> Maybe<&2, S.Hit>:
  match m:
    case None{}:
      more(Unit{})
    case Some{r}:
      Some{S.Hit{r, p}}

def sp_next(st: S.Start, more: Unit -> Maybe<&2, S.Hit>) -> Maybe<&2, S.Hit>:
  match st:
    case S.AtStart{}:
      None{}
    case S.Anywhere{}:
      more(Unit{})

def sp_find.go(text: String, +f: Nat, +st: S.Start, +ps: List<&2, S.Piece>, +ends: Bool, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, S.Got>>) -> Maybe<&2, S.Hit>:
  match text:
    case SNil{}:
      sp_try(ShapeMatch.sp_answer(f, ps, ends, S.St{pos, left, word, SNil{}, caps}), pos, k => None{})
    case SCon{+x, +t}:
      sp_try(ShapeMatch.sp_answer(f, ps, ends, S.St{pos, left, word, SCon{x, t}, caps}), pos, k => sp_next(st, j => sp_find.go(t, f, st, ps, ends, 1n+pos, ShapeMatch.sp_dec(left), ShapeMatch.sp_word(x), caps)))

def sp_none_caps(n: Nat) -> List<&2, Maybe<&2, S.Got>>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      None{} <> sp_none_caps(m)

def sp_find(f: Nat, sh: S.Shape, a: S.At) -> Maybe<&2, S.Hit>:
  match sh:
    case S.Shape{st, +ps, ends}:
      match a:
        case S.At{text, pos, left, word}:
          sp_find.go(text, f, st, ps, ends, pos, left, word, sp_none_caps(ShapeMatch.sp_ncaps(ps)))

def sp_got_text(g: Maybe<&2, S.Got>) -> Maybe<&2, String>:
  match g:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case S.Got{at, to, from}:
          Some{String.take(from, Nat.sub(to, at))}

def sp_got_texts(cs: List<&2, Maybe<&2, S.Got>>) -> List<&2, Maybe<&2, String>>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      sp_got_text(c) <> sp_got_texts(t)

def sp_fit(p: Nat, r: S.St) -> S.Fit:
  match r:
    case S.St{pos, left, word, rest, caps}:
      S.Fit{p, pos, sp_got_texts(caps)}

def sp_start(+text: String) -> S.At:
  S.At{text, 0n, String.length(text), False{}}

def sp_first.hit(m: Maybe<&2, S.Hit>, +i: Nat, more: Unit -> Maybe<&2, S.Found>) -> Maybe<&2, S.Found>:
  match m:
    case None{}:
      more(Unit{})
    case Some{h}:
      match h:
        case S.Hit{r, p}:
          Some{S.Found{i, sp_fit(p, r)}}

def sp_first.go(shs: List<&2, S.Shape>, +f: Nat, +a: S.At, +i: Nat) -> Maybe<&2, S.Found>:
  match shs:
    case Nil{}:
      None{}
    case sh <> t:
      sp_first.hit(sp_find(f, sh, a), i, k => sp_first.go(t, f, a, 1n+i))

def sp_first(shs: List<&2, S.Shape>, +text: String) -> Maybe<&2, S.Found>:
  sp_first.go(shs, 1n+String.length(text), sp_start(text), 0n)

def sp_may(st: S.Start, +pos: Nat) -> Bool:
  match st:
    case S.AtStart{}:
      Nat.is_eq(pos, 0n)
    case S.Anywhere{}:
      True{}

def sp_tried(b: Bool, +f: Nat, +ps: List<&2, S.Piece>, +ends: Bool, s: S.St) -> Maybe<&2, S.St>:
  match b:
    case True{}:
      ShapeMatch.sp_answer(f, ps, ends, s)
    case False{}:
      None{}

def sp_covers(+p: Nat, r: S.St) -> Nat:
  match r:
    case S.St{pos, left, word, rest, caps}:
      ShapeMatch.sp_dec(Nat.sub(pos, p))

def sp_all.last(m: Maybe<&2, S.St>, +p: Nat) -> List<&2, S.Fit>:
  match m:
    case None{}:
      Nil{}
    case Some{r}:
      [sp_fit(p, r)]

def sp_all.step(m: Maybe<&2, S.St>, +p: Nat, cover: Nat, more: Nat -> List<&2, S.Fit>) -> List<&2, S.Fit>:
  match m:
    case None{}:
      more(ShapeMatch.sp_dec(cover))
    case Some{+r}:
      sp_fit(p, r) <> more(sp_covers(p, r))

def sp_all.go(text: String, +f: Nat, +st: S.Start, +ps: List<&2, S.Piece>, +ends: Bool, +pos: Nat, +left: Nat, word: Bool, +caps: List<&2, Maybe<&2, S.Got>>, +cover: Nat) -> List<&2, S.Fit>:
  match text:
    case SNil{}:
      sp_all.last(sp_tried(Bool.and(Nat.is_eq(cover, 0n), sp_may(st, pos)), f, ps, ends, S.St{pos, left, word, SNil{}, caps}), pos)
    case SCon{+x, +t}:
      sp_all.step(sp_tried(Bool.and(Nat.is_eq(cover, 0n), sp_may(st, pos)), f, ps, ends, S.St{pos, left, word, SCon{x, t}, caps}), pos, cover, k => sp_all.go(t, f, st, ps, ends, 1n+pos, ShapeMatch.sp_dec(left), ShapeMatch.sp_word(x), caps, k))

def sp_all(sh: S.Shape, +text: String) -> List<&2, S.Fit>:
  match sh:
    case S.Shape{st, +ps, ends}:
      sp_all.go(text, 1n+String.length(text), st, ps, ends, 0n, String.length(text), False{}, sp_none_caps(ShapeMatch.sp_ncaps(ps)), 0n)

def sp_ends_word.go(u: String, w: Bool) -> Bool:
  match u:
    case SNil{}:
      w
    case SCon{x, t}:
      sp_ends_word.go(t, ShapeMatch.sp_word(x))

def sp_ends_word(u: String) -> Bool:
  sp_ends_word.go(u, False{})

def sp_place(+u: String, +v: String, n: Nat) -> S.St:
  S.St{String.length(u), String.length(v), sp_ends_word(u), v, sp_none_caps(n)}

def sp_answer_at(+ps: List<&2, S.Piece>, +ends: Bool, +text: String, +u: String, +v: String) -> Maybe<&2, S.St>:
  ShapeMatch.sp_answer(1n+String.length(text), ps, ends, sp_place(u, v, ShapeMatch.sp_ncaps(ps)))

def sp_unfit(m: Maybe<&2, S.Found>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      False{}

def sp_none_fit(shs: List<&2, S.Shape>, +text: String) -> Bool:
  match shs:
    case Nil{}:
      True{}
    case sh <> t:
      Bool.and(sp_unfit(S.first([sh], text)), sp_none_fit(t, text))

law shape_first_leftmost:
  for +st: S.Start
  for +ps: List<&2, S.Piece>
  for +ends: Bool
  for +text: String
  for +p: Nat
  for +q: Nat
  for +cs: List<&2, Maybe<&2, String>>
  for h: {S.first([S.Shape{st, ps, ends}], text) == Some{S.Found{0n, S.Fit{p, q, cs}}} : Maybe<&2, S.Found>}
  for +u: String
  for +v: String
  for split: {String.append(u, v) == text : String}
  for early: {Nat.is_lt(String.length(u), p) == True{} : Bool}
  {sp_answer_at(ps, ends, text, u, v) == None{} : Maybe<&2, S.St>}

law shape_first_fit_place:
  for +st: S.Start
  for +ps: List<&2, S.Piece>
  for +ends: Bool
  for +text: String
  for +p: Nat
  for +q: Nat
  for +cs: List<&2, Maybe<&2, String>>
  for h: {S.first([S.Shape{st, ps, ends}], text) == Some{S.Found{0n, S.Fit{p, q, cs}}} : Maybe<&2, S.Found>}
  exs u: String
  exs v: String
  exs r: S.St
  {String.append(u, v) == text : String} & ({String.length(u) == p : Nat} & ({sp_may(st, p) == True{} : Bool} & ({sp_answer_at(ps, ends, text, u, v) == Some{r} : Maybe<&2, S.St>} & {sp_fit(p, r) == S.Fit{p, q, cs} : S.Fit})))

law shape_first_none:
  for +st: S.Start
  for +ps: List<&2, S.Piece>
  for +ends: Bool
  for +text: String
  for h: {S.first([S.Shape{st, ps, ends}], text) == None{} : Maybe<&2, S.Found>}
  for +u: String
  for +v: String
  for split: {String.append(u, v) == text : String}
  for may: {sp_may(st, String.length(u)) == True{} : Bool}
  {sp_answer_at(ps, ends, text, u, v) == None{} : Maybe<&2, S.St>}

law shape_first_single_index:
  for +sh: S.Shape
  for +text: String
  for +i: Nat
  for +f: S.Fit
  for h: {S.first([sh], text) == Some{S.Found{i, f}} : Maybe<&2, S.Found>}
  {i == 0n : Nat}

law shape_first_earliest:
  for +pre: List<&2, S.Shape>
  for +sh: S.Shape
  for +post: List<&2, S.Shape>
  for +text: String
  for +f: S.Fit
  for none: {sp_none_fit(pre, text) == True{} : Bool}
  for fit: {S.first([sh], text) == Some{S.Found{0n, f}} : Maybe<&2, S.Found>}
  {S.first(List.append(&2, S.Shape, pre, sh <> post), text) == Some{S.Found{List.length(&2, S.Shape, pre), f}} : Maybe<&2, S.Found>}

law shape_first_earliest_none:
  for +shs: List<&2, S.Shape>
  for +text: String
  for none: {sp_none_fit(shs, text) == True{} : Bool}
  {S.first(shs, text) == None{} : Maybe<&2, S.Found>}

law shape_first_of:
  for +shs: List<&2, S.Shape>
  for +text: String
  {S.first(shs, text) == sp_first(shs, text) : Maybe<&2, S.Found>}

law shape_all:
  for +sh: S.Shape
  for +text: String
  {S.all(sh, text) == sp_all(sh, text) : List<&2, S.Fit>}

def ex_nws() -> S.Cls:
  S.Cls{S.Space{}, True{}, False{}}

def ex_az() -> S.Cls:
  S.Cls{S.Codes{[S.Rg{97, 122}]}, False{}, False{}}

def ex_at(ps: List<&2, S.Piece>, ends: Bool) -> S.Shape:
  S.Shape{S.AtStart{}, ps, ends}

def ex_any(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.Anywhere{}, ps, False{}}

def ex_fit(at: Nat, to: Nat, caps: List<&2, Maybe<&2, String>>) -> Maybe<&2, S.Found>:
  Some{S.Found{0n, S.Fit{at, to, caps}}}

law shape_example:
  {[S.first([ex_at([S.Lit{"R "}, S.Cap{[S.Run{ex_nws(), 1n, None{}}]}], True{})], "R w1"), S.first([ex_at([S.Lit{"R "}, S.Cap{[S.Run{ex_nws(), 1n, None{}}]}], True{})], "R w1 x"), S.first([ex_any([S.Cap{[S.Run{ex_nws(), 1n, None{}}]}, S.Lit{"1"}])], "ab1c1"), S.first([ex_any([S.Lit{"a"}, S.Opt{[S.Cap{[S.Lit{"b"}]}]}, S.Lit{"c"}])], "ac"), S.first([ex_any([S.Cap{[S.Alt{[S.Lit{"a"}], [S.Lit{"ab"}]}]}, S.Lit{"c"}])], "abc"), S.first([ex_any([S.Many{[S.Cap{[S.Lit{"ab"}]}], 1n}])], "ababx"), S.first([ex_any([S.Cap{[S.Lit{"a"}]}, S.Same{1n}])], "xaa"), S.first([ex_any([S.Bound{}, S.Lit{"b"}])], "ab b"), S.first([ex_any([S.Lit{"a"}, S.Ahead{[S.Lit{"b"}], True{}}])], "aba"), S.first([ex_any([S.Fold{"ab"}])], "xAB"), S.first([ex_at([S.Lit{"x"}], False{}), ex_any([S.Run{ex_az(), 1n, Some{1n}}])], "1q")] == [ex_fit(0n, 4n, [Some{"w1"}]), None{}, ex_fit(0n, 5n, [Some{"ab1c"}]), ex_fit(0n, 2n, [None{}]), ex_fit(0n, 3n, [Some{"ab"}]), ex_fit(0n, 4n, [Some{"ab"}]), ex_fit(1n, 3n, [Some{"a"}]), ex_fit(3n, 4n, []), ex_fit(2n, 3n, []), ex_fit(1n, 3n, []), Some{S.Found{1n, S.Fit{1n, 2n, []}}}] : List<&2, Maybe<&2, S.Found>>}

law shape_all_example:
  {(S.all(ex_any([S.Run{ex_az(), 0n, None{}}]), "ba1"), S.all(ex_any([S.Cap{[S.Lit{"a"}]}]), "aa"), S.all(ex_at([S.Lit{"a"}], False{}), "aa")) == ([S.Fit{0n, 2n, []}, S.Fit{2n, 2n, []}, S.Fit{3n, 3n, []}], [S.Fit{0n, 1n, [Some{"a"}]}, S.Fit{1n, 2n, [Some{"a"}]}], [S.Fit{0n, 1n, []}]) : List<&2, S.Fit> & (List<&2, S.Fit> & List<&2, S.Fit>)}

law shape_fuel_enough:
  for +f: Nat
  for +ps: List<&2, S.Piece>
  for +s: S.St
  for h: {Nat.is_lt(ShapeMatch.sp_left(s), f) == True{} : Bool}
  {S.go(f, ps, [s], 0n) == S.go(1n+ShapeMatch.sp_left(s), ps, [s], 0n) : List<&2, S.St>}

law shape_find:
  for +f: Nat
  for +sh: S.Shape
  for +a: S.At
  {S.find(f, sh, a) == sp_find(f, sh, a) : Maybe<&2, S.Hit>}
