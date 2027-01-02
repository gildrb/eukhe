import Base
import ../../laws/delivery.bend as L
import ../../bend/delivery.bend as D
import ../../bend/ffi_delivery.bend as F
import ../../bend/wire.bend as W

def encoded(value: Bool, -tail: String, -next: Bool -> String -> String, -P: @+reply: String -> Type,
  proof: P(next(value, tail))) -> P(F.field(W.get_bool(L.delivery.flag(value, tail)), next)):
  match value:
    case False{}:
      proof
    case True{}:
      proof

def decide(unused: Bool, a: Bool, b: Bool, s: Bool, c: Bool, t: Bool) ->
  L.delivery.authority([a, b, s, c, t], unused, D.step(unused, D.Facts{a, b, s, c, t}), F.answer(D.step(unused, D.Facts{a, b, s, c, t}))):
  match unused a b s c t:
    case False{} _ _ _ _ _:
      ({==}, {==})
    case True{} False{} _ _ _ _:
      ({==}, {==})
    case True{} True{} False{} _ _ _:
      ({==}, {==})
    case True{} True{} True{} False{} _ _:
      ({==}, {==})
    case True{} True{} True{} True{} False{} _:
      ({==}, {==})
    case True{} True{} True{} True{} True{} False{}:
      ({==}, {==})
    case True{} True{} True{} True{} True{} True{}:
      ({==}, {==})

def request(+a: Bool, +b: Bool, +s: Bool, +c: Bool, +t: Bool, +u: Bool, -P: @+reply: String -> Type,
  proof: P(F.answer(D.step(u, D.Facts{a, b, s, c, t})))) -> P(F.ffi(L.delivery.request(a, b, s, c, t, u))):
  +last = L.delivery.flag(u, "")
  +epoch = L.delivery.flag(t, last)
  +checks = L.delivery.flag(c, epoch)
  +review = L.delivery.flag(s, checks)
  encoded(a, L.delivery.flag(b, review), F.authorized, P,
    encoded(b, review, F.bound(a), P,
      encoded(s, checks, F.settled(a, b), P,
        encoded(c, epoch, F.certified(a, b, s), P,
          encoded(t, last, F.current(a, b, s, c), P,
            encoded(u, "", F.finish(D.Facts{a, b, s, c, t}), P, proof))))))

def L.delivery_entry_authority(a, b, s, c, t, u):
  request(a, b, s, c, t, u, L.delivery.authority([a, b, s, c, t], u, D.step(u, D.Facts{a, b, s, c, t})),
    decide(u, a, b, s, c, t))
