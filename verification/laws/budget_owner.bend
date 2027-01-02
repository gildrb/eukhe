import Base
import ../bend/budget_owner.bend as B
import ../bend/ffi_budget_owner.bend as F

law budget_owner_reserve_keeps_lost:
  for +book: B.Book
  for +id: Nat
  for +owner: Nat
  for +key: B.HoldKey
  for +amount: Nat
  {B.lost(B.reserve(book, B.Hold{id, owner, key, amount})) == B.lost(book) : List<&2, B.LostRec>}

law budget_owner_settle_keeps_lost:
  for +book: B.Book
  for +id: Nat
  for +actual: Nat
  {B.lost(B.settle(book, id, actual)) == B.lost(book) : List<&2, B.LostRec>}

law budget_owner_lose_records_key:
  for +lost_list: List<&2, B.LostRec>
  for +key: Nat
  for +amount: Nat
  for +owner: Nat
  {B.lost(B.lose(B.Book{[B.Hold{0n, owner, B.HasKey{key}, amount}], lost_list, 0n}, 0n)) == List.append(&2, B.LostRec, [B.LostEntry{key, amount}], lost_list) : List<&2, B.LostRec>}

law budget_owner_lose_charges_held_amount:
  for +lost_list: List<&2, B.LostRec>
  for +key: Nat
  for +amount: Nat
  for +owner: Nat
  {B.spent(B.lose(B.Book{[B.Hold{0n, owner, B.HasKey{key}, amount}], lost_list, 0n}, 0n)) == amount : Nat}

law budget_owner_recover_keeps_other_key:
  for +lost_list: List<&2, B.LostRec>
  for +key0: Nat
  for +amount0: Nat
  for +key1: Nat
  for +amount1: Nat
  {B.holds(B.recover(B.Book{[B.Hold{0n, 0n, B.HasKey{key0}, amount0}, B.Hold{1n, 1n, B.HasKey{key1}, amount1}], lost_list, 0n}, 0n)) == [B.Hold{1n, 1n, B.HasKey{key1}, amount1}] : List<&2, B.Hold>}

law budget_owner_recover_records_lost_key:
  for +lost_list: List<&2, B.LostRec>
  for +key0: Nat
  for +amount0: Nat
  for +key1: Nat
  for +amount1: Nat
  {B.lost(B.recover(B.Book{[B.Hold{0n, 0n, B.HasKey{key0}, amount0}, B.Hold{1n, 1n, B.HasKey{key1}, amount1}], lost_list, 0n}, 0n)) == List.append(&2, B.LostRec, [B.LostEntry{key0, amount0}], lost_list) : List<&2, B.LostRec>}

law budget_owner_lost_value_finds_amount:
  for +amount: Nat
  {B.lost_value([B.LostEntry{1n, amount}], 1n) == Some{amount} : Maybe<&2, Nat>}

law budget_owner_lost_amount_keyed:
  for +amount: Nat
  {B.lost_amount(True{}, amount) == amount : Nat}

law budget_owner_lost_amount_unkeyed:
  for +amount: Nat
  {B.lost_amount(False{}, amount) == 0n : Nat}

law budget_owner_entry_smoke:
  {[F.ffi("0,1,7,"), F.ffi("0,0,7,")] == ["7,", "0,"] : List<&2, String>}
