import Base
import ../../laws/review.bend as Review

def Review.review_interjections(inputs, A, capture):
  match inputs:
    case Nil{}:
      {==}
    case Con{False{}, rest}:
      Review.review_interjections(rest, A, capture)
    case Con{True{}, rest}:
      Review.review_interjections(rest, A, capture)
