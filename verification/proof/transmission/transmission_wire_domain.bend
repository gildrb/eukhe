import Base
import ../../laws/transmission.bend as L
import ../../bend/transmission.bend as T
import ../../bend/ffi_transmission.bend as F
import ../../bend/ffi_retry.bend as R
import ../../bend/wire.bend as W

def error() -> L.transmission.framed(False{}, F.malformed()):
  ("transmission: malformed request", {==})

def answer(result: Bool) -> L.transmission.framed(True{}, W.put_bool(result, "")):
  match result:
    case True{}:
      Inl{{==}}
    case False{}:
      Inr{{==}}

def status(d: Bool, p: Bool, c: Bool, u: Bool, e: Bool, value: W.Dec<Nat>) ->
  L.transmission.framed(L.transmission.last(value), F.finish(d, p, c, u, e, R.get_mnat.some(value))):
  match value:
    case W.Bad{}:
      error()
    case W.Got{n, SNil{}}:
      answer(T.admit(d, p, c, u, e, Some{n}))
    case W.Got{_, SCon{_, _}}:
      error()

def optional(d: Bool, p: Bool, c: Bool, u: Bool, e: Bool, tag: W.Dec<Nat>) ->
  L.transmission.framed(L.transmission.optional(tag), F.finish(d, p, c, u, e, R.get_mnat.tag(tag))):
  match tag:
    case W.Bad{}:
      error()
    case W.Got{0n, SNil{}}:
      answer(T.admit(d, p, c, u, e, None{}))
    case W.Got{0n, SCon{_, _}}:
      error()
    case W.Got{1n, tail}:
      status(d, p, c, u, e, W.get_nat(tail))
    case W.Got{2n+_, _}:
      error()

def flag(t: Bool, f: Bool, rest: String, -n: Nat, -next: Bool -> String -> String,
  good: @b: Bool -> @s: String -> L.transmission.framed(L.transmission.frame(n, s), next(b, s))) ->
  L.transmission.framed((t || f) && L.transmission.frame(n, rest), F.field(W.get_bool.pick(t, f, rest), next)):
  match t f:
    case True{} _:
      good(True{}, rest)
    case False{} True{}:
      good(False{}, rest)
    case False{} False{}:
      error()

def field(input: String, -n: Nat, -next: Bool -> String -> String,
  good: @b: Bool -> @s: String -> L.transmission.framed(L.transmission.frame(n, s), next(b, s))) ->
  L.transmission.framed(L.transmission.frame(1n+n, input), F.field(W.get_bool(input), next)):
  match input:
    case SNil{}:
      error()
    case SCon{Chr{+x}, rest}:
      flag(Char.is_eq(Chr{x}, 'T'), Char.is_eq(Chr{x}, 'F'), rest, n, next, good)

def L.transmission_wire_domain(input):
  field(input, 4n, F.durable, d => r =>
    field(r, 3n, F.primary(d), p => s =>
      field(s, 2n, F.candidate(d, p), c => t =>
        field(t, 1n, F.unsent(d, p, c), u => v =>
          field(v, 0n, F.emitted(d, p, c, u), e => w =>
            optional(d, p, c, u, e, W.get_nat(w)))))))
