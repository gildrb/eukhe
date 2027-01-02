import Base
import ../../laws/prediction_order.bend as PredictionOrder
import ../../bend/ffi_prediction_order.bend as Fp
import ../../bend/prediction_order.bend as P
import ../../bend/wire.bend as W

def cmp.pick(+lt: Bool, +eq: Bool, +gt: Bool, +rest: String, +n: Nat, -stage: W.Dec<Cmp> -> String,
  bad: PredictionOrder.order.response(False{}, stage(W.Bad{})),
  good: @c: Cmp -> @s: String -> PredictionOrder.order.response(PredictionOrder.order.fields(n, s), stage(W.Got{c, s}))) ->
  PredictionOrder.order.response((lt || eq || gt) && PredictionOrder.order.fields(n, rest), stage(Fp.get_cmp.pick(lt, eq, gt, rest))):
  match lt eq gt:
    case True{} _ _:
      good(LT{}, rest)
    case False{} True{} _:
      good(EQ{}, rest)
    case False{} False{} True{}:
      good(GT{}, rest)
    case False{} False{} False{}:
      bad

def cmp(+input: String, +n: Nat, -stage: W.Dec<Cmp> -> String,
  bad: PredictionOrder.order.response(False{}, stage(W.Bad{})),
  good: @c: Cmp -> @s: String -> PredictionOrder.order.response(PredictionOrder.order.fields(n, s), stage(W.Got{c, s}))) ->
  PredictionOrder.order.response(PredictionOrder.order.fields(1n+n, input), stage(Fp.get_cmp(input))):
  match input:
    case SNil{}:
      bad
    case SCon{+c, rest}:
      cmp.pick(Char.is_eq(c, 'L'), Char.is_eq(c, 'E'), Char.is_eq(c, 'G'), rest, n, stage, bad, good)

def flag.pick(+t: Bool, +f: Bool, +rest: String, +n: Nat, -stage: W.Dec<Bool> -> String,
  bad: PredictionOrder.order.response(False{}, stage(W.Bad{})),
  good: @b: Bool -> @s: String -> PredictionOrder.order.response(PredictionOrder.order.flags(n, s), stage(W.Got{b, s}))) ->
  PredictionOrder.order.response((t || f) && PredictionOrder.order.flags(n, rest), stage(W.get_bool.pick(t, f, rest))):
  match t f:
    case True{} _:
      good(True{}, rest)
    case False{} True{}:
      good(False{}, rest)
    case False{} False{}:
      bad

def flag(+input: String, +n: Nat, -stage: W.Dec<Bool> -> String,
  bad: PredictionOrder.order.response(False{}, stage(W.Bad{})),
  good: @b: Bool -> @s: String -> PredictionOrder.order.response(PredictionOrder.order.flags(n, s), stage(W.Got{b, s}))) ->
  PredictionOrder.order.response(PredictionOrder.order.flags(1n+n, input), stage(W.get_bool(input))):
  match input:
    case SNil{}:
      bad
    case SCon{Chr{+x}, rest}:
      flag.pick(Char.is_eq(Chr{x}, 'T'), Char.is_eq(Chr{x}, 'F'), rest, n, stage, bad, good)

def accepted(result: Maybe<&2, Cmp>) -> PredictionOrder.order.response(True{}, Fp.answer(result)):
  match result:
    case Some{LT{}}:
      Inl{Inl{{==}}}
    case Some{EQ{}}:
      Inl{Inr{{==}}}
    case Some{GT{}}:
      Inr{Inl{{==}}}
    case None{}:
      Inr{Inr{{==}}}

def finish(+rest: String, context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp, has_context: Bool, conflict: Bool) ->
  PredictionOrder.order.response(PredictionOrder.order.flags(0n, rest), Fp.conflict(context, in_draft, frequency, recency, has_context, W.Got{conflict, rest})):
  match rest:
    case SNil{}:
      accepted(P.order(has_context, conflict, context, in_draft, frequency, recency))
    case SCon{_, _}:
      {==}

def PredictionOrder.prediction_order_wire_domain(input):
  cmp(input, 3n, Fp.context, {==}, context => a =>
    cmp(a, 2n, Fp.in_draft(context), {==}, in_draft => b =>
      cmp(b, 1n, Fp.frequency(context, in_draft), {==}, frequency => c =>
        cmp(c, 0n, Fp.recency(context, in_draft, frequency), {==}, recency => d =>
          flag(d, 1n, Fp.has_context(context, in_draft, frequency, recency), {==}, has_context => e =>
            flag(e, 0n, Fp.conflict(context, in_draft, frequency, recency, has_context), {==}, conflict => rest =>
              finish(rest, context, in_draft, frequency, recency, has_context, conflict)))))))
