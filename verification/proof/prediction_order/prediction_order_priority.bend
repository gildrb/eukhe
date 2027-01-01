import Base
import ../../laws/prediction_order.bend as PredictionOrder
import ../../bend/prediction_order.bend as P

def priority(+context: Cmp, +in_draft: Cmp, +frequency: Cmp, +recency: Cmp) ->
  PredictionOrder.order.priority(context, in_draft, frequency, recency, Some{P.compare(context, in_draft, frequency, recency)}):
  match context in_draft frequency recency:
    case LT{} _ _ _:
      Inl{Inl{({==}, Inl{{==}})}}
    case GT{} _ _ _:
      Inl{Inr{({==}, Inl{{==}})}}
    case EQ{} LT{} _ _:
      Inl{Inl{({==}, Inr{({==}, Inl{{==}})})}}
    case EQ{} GT{} _ _:
      Inl{Inr{({==}, Inr{({==}, Inl{{==}})})}}
    case EQ{} EQ{} LT{} _:
      Inl{Inl{({==}, Inr{({==}, Inr{({==}, Inl{{==}})})})}}
    case EQ{} EQ{} GT{} _:
      Inl{Inr{({==}, Inr{({==}, Inr{({==}, Inl{{==}})})})}}
    case EQ{} EQ{} EQ{} LT{}:
      Inl{Inl{({==}, Inr{({==}, Inr{({==}, Inr{({==}, {==})})})})}}
    case EQ{} EQ{} EQ{} GT{}:
      Inl{Inr{({==}, Inr{({==}, Inr{({==}, Inr{({==}, {==})})})})}}
    case EQ{} EQ{} EQ{} EQ{}:
      Inr{({==}, ({==}, ({==}, ({==}, {==}))))}

def PredictionOrder.prediction_order_priority(has_context, conflict, context, in_draft, frequency, recency):
  match has_context conflict:
    case False{} True{}:
      Inl{(({==}, {==}), {==})}
    case False{} False{}:
      Inr{(Inr{{==}}, priority(context, in_draft, frequency, recency))}
    case True{} _:
      Inr{(Inl{{==}}, priority(context, in_draft, frequency, recency))}
