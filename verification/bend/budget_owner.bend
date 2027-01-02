import Base

type HoldKey is Data:
  NoKey{}
  HasKey{id: Nat}

type Hold is Data:
  Hold{id: Nat, owner: Nat, key: HoldKey, amount: Nat}

type LostRec is Data:
  LostEntry{key: Nat, amount: Nat}

type Book is Data:
  Book{holds: List<&2, Hold>, lost: List<&2, LostRec>, spent: Nat}

def ite_h(b: Bool, yes: Unit -> List<&2, Hold>, no: Unit -> List<&2, Hold>) -> List<&2, Hold>:
  match b:
    case True{}:
      yes(Unit{})
    case False{}:
      no(Unit{})

def ite_l(b: Bool, yes: Unit -> List<&2, LostRec>, no: Unit -> List<&2, LostRec>) -> List<&2, LostRec>:
  match b:
    case True{}:
      yes(Unit{})
    case False{}:
      no(Unit{})

def ite_n(b: Bool, yes: Unit -> Nat, no: Unit -> Nat) -> Nat:
  match b:
    case True{}:
      yes(Unit{})
    case False{}:
      no(Unit{})

def ite_m(b: Bool, yes: Unit -> Maybe<&2, Nat>, no: Unit -> Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      yes(Unit{})
    case False{}:
      no(Unit{})

def holds(b: Book) -> List<&2, Hold>:
  match b:
    case Book{hs, ls, s}:
      hs

def lost(b: Book) -> List<&2, LostRec>:
  match b:
    case Book{hs, ls, s}:
      ls

def spent(b: Book) -> Nat:
  match b:
    case Book{hs, ls, s}:
      s

def reserve(b: Book, h: Hold) -> Book:
  match b:
    case Book{hs, ls, s}:
      Book{h <> hs, ls, s}

def without(hs: List<&2, Hold>, +target: Nat) -> List<&2, Hold>:
  match hs:
    case Nil{}:
      Nil{}
    case h <> +rest:
      match h:
        case Hold{+id, owner, key, amount}:
          ite_h(
            Nat.is_eq(id, target),
            u => without(rest, target),
            u => Hold{id, owner, key, amount} <> without(rest, target)
          )

def lost_key(k: HoldKey, a: Nat) -> List<&2, LostRec>:
  match k:
    case NoKey{}:
      Nil{}
    case HasKey{key}:
      [LostEntry{key, a}]

def lost_match(h: Hold, +target: Nat) -> List<&2, LostRec>:
  match h:
    case Hold{id, owner, key, amount}:
      ite_l(
        Nat.is_eq(id, target),
        u => lost_key(key, amount),
        u => Nil{}
      )

def lost_of(hs: List<&2, Hold>, +target: Nat) -> List<&2, LostRec>:
  match hs:
    case Nil{}:
      Nil{}
    case h <> rest:
      List.append(&2, LostRec, lost_match(h, target), lost_of(rest, target))

def charge_of(hs: List<&2, Hold>, +target: Nat) -> Nat:
  match hs:
    case Nil{}:
      0n
    case h <> +rest:
      match h:
        case Hold{+id, owner, key, amount}:
          ite_n(
            Nat.is_eq(id, target),
            u => Nat.add(amount, charge_of(rest, target)),
            u => charge_of(rest, target)
          )

def settle(b: Book, id: Nat, actual: Nat) -> Book:
  match b:
    case Book{hs, ls, s}:
      Book{without(hs, id), ls, Nat.add(s, actual)}

def lose(b: Book, +id: Nat) -> Book:
  match b:
    case Book{+hs, ls, s}:
      Book{without(hs, id), List.append(&2, LostRec, lost_of(hs, id), ls), Nat.add(s, charge_of(hs, id))}

def owner_without(hs: List<&2, Hold>, +target: Nat) -> List<&2, Hold>:
  match hs:
    case Nil{}:
      Nil{}
    case h <> +rest:
      match h:
        case Hold{id, +owner, key, amount}:
          ite_h(
            Nat.is_eq(owner, target),
            u => owner_without(rest, target),
            u => Hold{id, owner, key, amount} <> owner_without(rest, target)
          )

def owner_lost_match(h: Hold, +target: Nat) -> List<&2, LostRec>:
  match h:
    case Hold{id, owner, key, amount}:
      ite_l(
        Nat.is_eq(owner, target),
        u => lost_key(key, amount),
        u => Nil{}
      )

def owner_lost(hs: List<&2, Hold>, +target: Nat) -> List<&2, LostRec>:
  match hs:
    case Nil{}:
      Nil{}
    case h <> rest:
      List.append(&2, LostRec, owner_lost_match(h, target), owner_lost(rest, target))

def owner_charge(hs: List<&2, Hold>, +target: Nat) -> Nat:
  match hs:
    case Nil{}:
      0n
    case h <> +rest:
      match h:
        case Hold{id, +owner, key, amount}:
          ite_n(
            Nat.is_eq(owner, target),
            u => Nat.add(amount, owner_charge(rest, target)),
            u => owner_charge(rest, target)
          )

def recover(b: Book, +owner: Nat) -> Book:
  match b:
    case Book{+hs, ls, s}:
      Book{owner_without(hs, owner), List.append(&2, LostRec, owner_lost(hs, owner), ls), Nat.add(s, owner_charge(hs, owner))}

def lost_amount(keyed: Bool, amount: Nat) -> Nat:
  match keyed:
    case True{}:
      amount
    case False{}:
      0n

def lost_value(ls: List<&2, LostRec>, +key: Nat) -> Maybe<&2, Nat>:
  match ls:
    case Nil{}:
      None{}
    case l <> +rest:
      match l:
        case LostEntry{k, a}:
          ite_m(
            Nat.is_eq(k, key),
            u => Some{a},
            u => lost_value(rest, key)
          )
