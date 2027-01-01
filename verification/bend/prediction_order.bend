import Base

def then_by(first: Cmp, next: Cmp) -> Cmp:
  match first:
    case LT{}:
      LT{}
    case EQ{}:
      next
    case GT{}:
      GT{}

def compare(context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp) -> Cmp:
  then_by(context, then_by(in_draft, then_by(frequency, recency)))

def order(has_context: Bool, conflict: Bool, context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp) -> Maybe<&2, Cmp>:
  match has_context conflict:
    case False{} True{}:
      None{}
    case _ _:
      Some{compare(context, in_draft, frequency, recency)}
