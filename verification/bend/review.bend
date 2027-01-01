import Base

type Disposition is Data:
  KeepReview{}
  CarryReview{}
  RetireReview{}

def decide(same_input: Bool, settled: Bool) -> Disposition:
  match same_input settled:
    case True{} _:
      KeepReview{}
    case False{} False{}:
      CarryReview{}
    case False{} True{}:
      RetireReview{}
