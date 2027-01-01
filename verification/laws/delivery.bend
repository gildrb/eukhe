import Base
import ../bend/delivery.bend as D
import ../bend/ffi_delivery.bend as F

def delivery.flag(value: Bool, tail: String) -> String:
  SCon{Bool.pick(Char, value, 'T', 'F'), tail}

def delivery.request(authorized: Bool, bound: Bool, settled: Bool, certified: Bool, current: Bool, unused: Bool) -> String:
  delivery.flag(authorized, delivery.flag(bound, delivery.flag(settled,
    delivery.flag(certified, delivery.flag(current, delivery.flag(unused, ""))))))

def delivery.authority(facts: List<&2, Bool>, +unused: Bool, +result: D.Outcome, +reply: String) -> Type:
  Bool.pick(Type, List.any(~&2, ~Bool, ~Bool.not, unused <> facts),
    {reply == "F" : String} & {result == D.Denied{unused} : D.Outcome},
    {reply == "T" : String} & {result == D.PermitSpent{} : D.Outcome})

law delivery_entry_authority:
  for +authorized: Bool
  for +bound: Bool
  for +settled: Bool
  for +certified: Bool
  for +current: Bool
  for +unused: Bool
  delivery.authority([authorized, bound, settled, certified, current], unused,
    D.step(unused, D.Facts{authorized, bound, settled, certified, current}),
    F.ffi(delivery.request(authorized, bound, settled, certified, current, unused)))

def delivery.budget(unused: Bool) -> Nat:
  Bool.pick(Nat, unused, 1n, 0n)

def delivery.issued(result: D.Outcome) -> Nat:
  match result:
    case D.PermitSpent{}:
      1n
    case D.Denied{_}:
      0n

def delivery.account(attempts: List<&2, D.Facts>, unused: Bool) -> Nat:
  match attempts:
    case Nil{}:
      delivery.budget(unused)
    case facts <> rest:
      +result = D.step(unused, facts)
      Nat.add(delivery.issued(result), delivery.account(rest, D.remaining(result)))

def delivery.retry(result: D.Outcome, again: D.Facts, unused: Bool) -> Type:
  match result:
    case D.Denied{left}:
      {D.remaining(D.Denied{left}) == unused : Bool}
    case D.PermitSpent{}:
      {D.step(D.remaining(D.PermitSpent{}), again) == D.Denied{False{}} : D.Outcome}

law delivery_single_use:
  for +first: D.Facts
  for +unused: Bool
  for again: D.Facts
  for rest: List<&2, D.Facts>
  delivery.retry(D.step(unused, first), again, unused) &
  {delivery.account(first <> rest, unused) == delivery.budget(unused) : Nat}

def delivery.frame(count: Nat, input: String) -> Bool:
  match count input:
    case 0n tail:
      String.is_empty(tail)
    case 1n+n SNil{}:
      False{}
    case 1n+n SCon{+c, tail}:
      (Char.is_eq(c, 'T') || Char.is_eq(c, 'F')) && delivery.frame(n, tail)

def delivery.reply(valid: Bool, +reply: String) -> Type:
  Bool.pick(Type, valid, {reply == "T" : String} | {reply == "F" : String},
    {reply == "E delivery: malformed request" : String})

law delivery_wire_domain:
  for +input: String
  delivery.reply(delivery.frame(6n, input), F.ffi(input))
