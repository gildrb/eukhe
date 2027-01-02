import Base
import ../../laws/text_match.bend as L
import ../../bend/ffi_text_match.bend as F
import ../../bend/text_match.bend as T
import ../../bend/wire.bend as W
import ./text_match_unique.bend as U

def flags(+zero: Bool, +one: Bool, +many: Bool, +rest: String,
  -stage: W.Dec<T.Count> -> String, -next: T.Count -> String -> String -> Type,
  bad: L.text_match.rejected(stage(W.Bad{})),
  good: @n: T.Count -> @s: String -> next(n, s, stage(W.Got{n, s}))) ->
  Bool.pick(Type, zero || (one || many),
    next(Bool.pick(T.Count, zero, T.Absent{}, Bool.pick(T.Count, one, T.Single{}, T.Multiple{})), rest, stage(F.count(zero, one, many, rest))),
    L.text_match.rejected(stage(F.count(zero, one, many, rest)))):
  match zero one many:
    case True{} _ _:
      good(T.Absent{}, rest)
    case False{} True{} _:
      good(T.Single{}, rest)
    case False{} False{} True{}:
      good(T.Multiple{}, rest)
    case False{} False{} False{}:
      bad

def field(+input: String,
  -stage: W.Dec<T.Count> -> String, -next: T.Count -> String -> String -> Type,
  bad: L.text_match.rejected(stage(W.Bad{})),
  good: @n: T.Count -> @s: String -> next(n, s, stage(W.Got{n, s}))) ->
  L.text_match.field(input, next, stage(F.read_count(input))):
  match input:
    case SNil{}:
      bad
    case SCon{+c, rest}:
      flags(Char.is_eq(c, 'Z'), Char.is_eq(c, 'O'), Char.is_eq(c, 'M'), rest, stage, next, bad, good)

def finish(+rest: String, +exact: T.Count, +alternate: T.Count) ->
  L.text_match.end(exact, alternate, rest, F.alternate(exact, W.Got{alternate, rest})):
  match rest:
    case SNil{}:
      U.unique(exact, alternate)
    case SCon{_, _}:
      {==}

def L.text_match_wire_domain(input):
  field(input, F.exact, L.text_match.alternate, {==}, exact => s =>
    field(s, F.alternate(exact), L.text_match.end(exact), {==}, alternate => rest =>
      finish(rest, exact, alternate)))
