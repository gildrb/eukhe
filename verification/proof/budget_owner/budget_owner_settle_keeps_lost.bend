import Base
import ../../bend/budget_owner.bend as B
import ../../laws/budget_owner.bend as L

def L.budget_owner_settle_keeps_lost(book, id, actual):
  match book:
    case B.Book{hs, ls, s}:
      {==}
