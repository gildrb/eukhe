import Base
import ../../bend/transmission.bend as T
import ../../bend/ffi_transmission.bend as F
import ../../bend/ffi_retry.bend as R
import ../../bend/wire.bend as W
import ../../laws/transmission.bend as L
import ../../laws/wire.bend as Wire
import ../base/wire.bend as PWire

def encoded(b: Bool, -tail: String, -next: Bool -> String -> String, -reply: String,
  proof: {next(b, tail) == reply : String}) -> {F.field(W.get_bool(W.put_bool(b, tail)), next) == reply : String}:
  match b:
    case False{}:
      proof
    case True{}:
      proof

def decoded(+status: Maybe<&2, Nat>, fits: {L.transmission.fits(status) == True{} : Bool}) ->
  {W.Got{status, ""} == R.get_mnat(L.transmission.status(status)) : W.Dec<Maybe<&2, Nat>>}:
  match status:
    case None{}:
      {==}
    case Some{+n}:
      %Equal.sym(W.Dec<Nat>, W.get_nat(W.put_nat(n, "")), W.Got{n, ""}, Wire.wire_nat_round_trip(n, "", fits)) :
        {W.Got{Some{n}, ""} == R.get_mnat.some(_) : W.Dec<Maybe<&2, Nat>>}
      {==}

def client_error(low: Cmp, high: Cmp) ->
  {W.put_bool(Cmp.is_ge(low) && Cmp.is_lt(high), "") == Bool.pick(String, Cmp.is_lt(low) || Cmp.is_ge(high), "F", "T") : String}:
  match low high:
    case LT{} _:
      {==}
    case EQ{} LT{}:
      {==}
    case EQ{} EQ{}:
      {==}
    case EQ{} GT{}:
      {==}
    case GT{} LT{}:
      {==}
    case GT{} EQ{}:
      {==}
    case GT{} GT{}:
      {==}

def decide(d: Bool, p: Bool, c: Bool, e: Bool, u: Bool, status: Maybe<&2, Nat>) ->
  {W.put_bool(T.admit(d, p, c, u, e, status), "") == L.transmission.reply(d, p, c, u, e, status) : String}:
  match d p c e u status:
    case False{} _ _ _ _ _:
      {==}
    case True{} True{} _ _ _ _:
      {==}
    case True{} False{} True{} _ _ _:
      {==}
    case True{} False{} False{} True{} _ _:
      {==}
    case True{} False{} False{} False{} True{} _:
      {==}
    case True{} False{} False{} False{} False{} None{}:
      {==}
    case True{} False{} False{} False{} False{} Some{+n}:
      client_error(Nat.cmp(n, 400n), Nat.cmp(n, 500n))

def L.transmission_entry_admission(d, p, c, u, e, status, fits):
  +tail = L.transmission.status(status)
  +output = W.put_bool(e, tail)
  +evidence = W.put_bool(u, output)
  +target = W.put_bool(c, evidence)
  +reply = L.transmission.reply(d, p, c, u, e, status)
  encoded(d, W.put_bool(p, target), F.durable, reply,
    encoded(p, target, F.primary(d), reply,
      encoded(c, evidence, F.candidate(d, p), reply,
        encoded(u, output, F.unsent(d, p, c), reply,
          encoded(e, tail, F.emitted(d, p, c, u), reply,
            %decoded(status, fits) : {F.finish(d, p, c, u, e, _) == reply : String}
            decide(d, p, c, e, u, status))))))
