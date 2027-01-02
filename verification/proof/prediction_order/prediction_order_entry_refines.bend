import Base
import ../../laws/prediction_order.bend as PredictionOrder
import ../../bend/ffi_prediction_order.bend as Fp
import ../../bend/prediction_order.bend as P
import ../../bend/wire.bend as W

def cmp(+c: Cmp, +rest: String) -> {W.Got{c, rest} == Fp.get_cmp(SCon{PredictionOrder.order.symbol(c), rest}) : W.Dec<Cmp>}:
  match c:
    case LT{}:
      {==}
    case EQ{}:
      {==}
    case GT{}:
      {==}

def flag(+b: Bool, +rest: String) -> {W.Got{b, rest} == W.get_bool(SCon{Bool.pick(Char, b, 'T', 'F'), rest}) : W.Dec<Bool>}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def represented(+result: Maybe<&2, Cmp>) -> PredictionOrder.order.represented(Fp.answer(result), result):
  match result:
    case Some{LT{}}:
      Inl{Inl{({==}, {==})}}
    case Some{EQ{}}:
      Inl{Inr{({==}, {==})}}
    case Some{GT{}}:
      Inr{Inl{({==}, {==})}}
    case None{}:
      Inr{Inr{({==}, {==})}}

def PredictionOrder.prediction_order_entry_refines(context, in_draft, frequency, recency, has_context, conflict):
  +result = P.order(has_context, conflict, context, in_draft, frequency, recency)
  +last = {SCon{Bool.pick(Char, conflict, 'T', 'F'), SNil{}} : String}
  +flags = {SCon{Bool.pick(Char, has_context, 'T', 'F'), last} : String}
  +recent = {SCon{PredictionOrder.order.symbol(recency), flags} : String}
  +count = {SCon{PredictionOrder.order.symbol(frequency), recent} : String}
  %cmp(context, SCon{PredictionOrder.order.symbol(in_draft), count}) : PredictionOrder.order.represented(Fp.context(_), result)
  %cmp(in_draft, count) : PredictionOrder.order.represented(Fp.in_draft(context, _), result)
  %cmp(frequency, recent) : PredictionOrder.order.represented(Fp.frequency(context, in_draft, _), result)
  %cmp(recency, flags) : PredictionOrder.order.represented(Fp.recency(context, in_draft, frequency, _), result)
  %flag(has_context, last) : PredictionOrder.order.represented(Fp.has_context(context, in_draft, frequency, recency, _), result)
  %flag(conflict, "") : PredictionOrder.order.represented(Fp.conflict(context, in_draft, frequency, recency, has_context, _), result)
  represented(result)
