import Base
import ../bend/prediction_order.bend as P
import ../bend/ffi_prediction_order.bend as Fp

def order.decisive(+side: Cmp, +context: Cmp, +in_draft: Cmp, +frequency: Cmp, recency: Cmp) -> Type:
  {context == side : Cmp} |
  ({context == EQ{} : Cmp} & ({in_draft == side : Cmp} |
    ({in_draft == EQ{} : Cmp} & ({frequency == side : Cmp} |
      ({frequency == EQ{} : Cmp} & {recency == side : Cmp})))))

def order.priority(+context: Cmp, +in_draft: Cmp, +frequency: Cmp, +recency: Cmp, +result: Maybe<&2, Cmp>) -> Type:
  (({result == Some{LT{}} : Maybe<&2, Cmp>} & order.decisive(LT{}, context, in_draft, frequency, recency)) |
   ({result == Some{GT{}} : Maybe<&2, Cmp>} & order.decisive(GT{}, context, in_draft, frequency, recency))) |
  ({result == Some{EQ{}} : Maybe<&2, Cmp>} & ({context == EQ{} : Cmp} &
    ({in_draft == EQ{} : Cmp} & ({frequency == EQ{} : Cmp} & {recency == EQ{} : Cmp}))))

def order.required(+has_context: Bool, +conflict: Bool, context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp, +result: Maybe<&2, Cmp>) -> Type:
  (({has_context == False{} : Bool} & {conflict == True{} : Bool}) & {result == None{} : Maybe<&2, Cmp>}) |
  (({has_context == True{} : Bool} | {conflict == False{} : Bool}) & order.priority(context, in_draft, frequency, recency, result))

law prediction_order_priority:
  for +has_context: Bool
  for +conflict: Bool
  for +context: Cmp
  for +in_draft: Cmp
  for +frequency: Cmp
  for +recency: Cmp
  order.required(has_context, conflict, context, in_draft, frequency, recency,
    P.order(has_context, conflict, context, in_draft, frequency, recency))

def order.symbol(c: Cmp) -> Char:
  match c:
    case LT{}:
      'L'
    case EQ{}:
      'E'
    case GT{}:
      'G'

def order.request(context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp, has_context: Bool, conflict: Bool) -> String:
  SCon{order.symbol(context), SCon{order.symbol(in_draft), SCon{order.symbol(frequency), SCon{order.symbol(recency),
    SCon{Bool.pick(Char, has_context, 'T', 'F'), SCon{Bool.pick(Char, conflict, 'T', 'F'), SNil{}}}}}}}

def order.represented(+reply: String, +result: Maybe<&2, Cmp>) -> Type:
  (({reply == "0," : String} & {result == Some{LT{}} : Maybe<&2, Cmp>}) |
   ({reply == "1," : String} & {result == Some{EQ{}} : Maybe<&2, Cmp>})) |
  (({reply == "2," : String} & {result == Some{GT{}} : Maybe<&2, Cmp>}) |
   ({reply == "3," : String} & {result == None{} : Maybe<&2, Cmp>}))

law prediction_order_entry_refines:
  for +context: Cmp
  for +in_draft: Cmp
  for +frequency: Cmp
  for +recency: Cmp
  for +has_context: Bool
  for +conflict: Bool
  order.represented(Fp.ffi(order.request(context, in_draft, frequency, recency, has_context, conflict)),
    P.order(has_context, conflict, context, in_draft, frequency, recency))

def order.flags(count: Nat, input: String) -> Bool:
  match count input:
    case 0n rest:
      String.is_empty(rest)
    case 1n+n SNil{}:
      False{}
    case 1n+n SCon{+c, rest}:
      (Char.is_eq(c, 'T') || Char.is_eq(c, 'F')) && order.flags(n, rest)

def order.fields(count: Nat, input: String) -> Bool:
  match count input:
    case 0n rest:
      order.flags(2n, rest)
    case 1n+n SNil{}:
      False{}
    case 1n+n SCon{+c, rest}:
      (Char.is_eq(c, 'L') || Char.is_eq(c, 'E') || Char.is_eq(c, 'G')) && order.fields(n, rest)

def order.response(valid: Bool, +reply: String) -> Type:
  match valid:
    case False{}:
      {reply == "E prediction_order: malformed request" : String}
    case True{}:
      ({reply == "0," : String} | {reply == "1," : String}) | ({reply == "2," : String} | {reply == "3," : String})

law prediction_order_wire_domain:
  for +input: String
  order.response(order.fields(4n, input), Fp.ffi(input))
