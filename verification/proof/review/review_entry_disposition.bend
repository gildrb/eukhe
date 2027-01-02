import Base
import ../../laws/review.bend as Review

def Review.review_entry_disposition(same_input, settled):
  match same_input settled:
    case True{} False{}:
      ({==}, {==})
    case True{} True{}:
      ({==}, {==})
    case False{} False{}:
      (Inl{{==}}, {==})
    case False{} True{}:
      (Inr{{==}}, {==})
