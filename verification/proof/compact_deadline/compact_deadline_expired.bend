import Base
import ../../laws/compact_deadline.bend as L
import ../../bend/compact_deadline.bend as D

def bounds(+budget: Cmp, +change: Cmp, +preserves: Bool, +marked: Bool) -> L.expired_result(
    Bool.pick(D.Decision, Cmp.is_gt(budget) || Cmp.is_ge(change) || Bool.not(preserves) || Bool.not(marked), D.DeadlineFailure{}, D.Recover{}),
    Cmp.is_le(budget) && Cmp.is_lt(change) && preserves && marked):
  match budget change:
    case GT{} _:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case LT{} LT{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case LT{} EQ{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case LT{} GT{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case EQ{} LT{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case EQ{} EQ{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}
    case EQ{} GT{}:
      match preserves marked:
        case True{} True{}:
          {==}
        case True{} False{}:
          {==}
        case False{} True{}:
          {==}
        case False{} False{}:
          {==}

def L.compact_deadline_expired(automatic, checkpoint):
  match automatic checkpoint:
    case False{} _:
      {==}
    case True{} None{}:
      {==}
    case True{} Some{D.Checkpoint{original, +replacement, allowance, preserves, omissions_marked}}:
      bounds(Nat.cmp(replacement, allowance), Nat.cmp(replacement, original), preserves, omissions_marked)
