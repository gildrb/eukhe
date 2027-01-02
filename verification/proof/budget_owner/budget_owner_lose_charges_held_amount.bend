import Base
import ../../bend/budget_owner.bend as B
import ../../laws/budget_owner.bend as L

def nat_add_zero(n: Nat) -> {Nat.add(n, 0n) == n : Nat}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      %nat_add_zero(p) : {1n+Nat.add(p, 0n) == 1n+_ : Nat}
      {==}

def L.budget_owner_lose_charges_held_amount(lost_list, key, amount, owner):
  nat_add_zero(amount)
