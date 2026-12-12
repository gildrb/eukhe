# eukhe: lemmas of area budget shared by its proofs: the amount of a sum,
# of a difference and of zero in one dimension (bend/budget.bend add4,
# sub4, zero against spec/budget/ledger.bend at)

import Base
import ../../../bend/budget.bend as B
import ../../../spec/budget/ledger.bend as S

# a sum of amounts is the sum in each dimension
def ba.at_add4(x: B.Amt, y: B.Amt, d: B.Dim) -> {S.at(d, B.add4(x, y)) == Nat.add(S.at(d, x), S.at(d, y)) : Nat}:
  match x y:
    case B.Amt{xc, xk, xn, xr} B.Amt{yc, yk, yn, yr}:
      match d:
        case B.Cost{}:
          {==}
        case B.Tok{}:
          {==}
        case B.Time{}:
          {==}
        case B.Calls{}:
          {==}
        case B.Reqs{}:
          {==}

# a difference of amounts is the difference in each dimension
def ba.at_sub4(x: B.Amt, y: B.Amt, d: B.Dim) -> {S.at(d, B.sub4(x, y)) == Nat.sub(S.at(d, x), S.at(d, y)) : Nat}:
  match x y:
    case B.Amt{xc, xk, xn, xr} B.Amt{yc, yk, yn, yr}:
      match d:
        case B.Cost{}:
          {==}
        case B.Tok{}:
          {==}
        case B.Time{}:
          {==}
        case B.Calls{}:
          {==}
        case B.Reqs{}:
          {==}

# zero is zero in each dimension
def ba.at_zero(d: B.Dim) -> {S.at(d, B.zero()) == 0n : Nat}:
  match d:
    case B.Cost{}:
      {==}
    case B.Tok{}:
      {==}
    case B.Time{}:
      {==}
    case B.Calls{}:
      {==}
    case B.Reqs{}:
      {==}
