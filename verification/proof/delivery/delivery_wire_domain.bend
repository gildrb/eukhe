import Base
import ../../laws/delivery.bend as L
import ../../bend/delivery.bend as D
import ../../bend/ffi_delivery.bend as F
import ../../bend/wire.bend as W

def flag(t: Bool, f: Bool, rest: String, -n: Nat, -next: Bool -> String -> String,
  good: @b: Bool -> @s: String -> L.delivery.reply(L.delivery.frame(n, s), next(b, s))) ->
  L.delivery.reply((t || f) && L.delivery.frame(n, rest), F.field(W.get_bool.pick(t, f, rest), next)):
  match t f:
    case True{} _:
      good(True{}, rest)
    case False{} True{}:
      good(False{}, rest)
    case False{} False{}:
      {==}

def field(input: String, -n: Nat, -next: Bool -> String -> String,
  good: @b: Bool -> @s: String -> L.delivery.reply(L.delivery.frame(n, s), next(b, s))) ->
  L.delivery.reply(L.delivery.frame(1n+n, input), F.field(W.get_bool(input), next)):
  match input:
    case SNil{}:
      {==}
    case SCon{Chr{+x}, rest}:
      flag(Char.is_eq(Chr{x}, 'T'), Char.is_eq(Chr{x}, 'F'), rest, n, next, good)

def answer(result: D.Outcome) -> L.delivery.reply(True{}, F.answer(result)):
  match result:
    case D.PermitSpent{}:
      Inl{{==}}
    case D.Denied{_}:
      Inr{{==}}

def finish(facts: D.Facts, unused: Bool, rest: String) ->
  L.delivery.reply(L.delivery.frame(0n, rest), F.finish(facts, unused, rest)):
  match rest:
    case SNil{}:
      answer(D.step(unused, facts))
    case SCon{_, _}:
      {==}

def L.delivery_wire_domain(input):
  field(input, 5n, F.authorized, a => r =>
    field(r, 4n, F.bound(a), b => v =>
      field(v, 3n, F.settled(a, b), s => w =>
        field(w, 2n, F.certified(a, b, s), c => x =>
          field(x, 1n, F.current(a, b, s, c), t => y =>
            field(y, 0n, F.finish(D.Facts{a, b, s, c, t}), finish(D.Facts{a, b, s, c, t})))))))
