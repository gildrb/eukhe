import Base
import ../bend/text_match.bend as T
import ../bend/ffi_text_match.bend as F

def text_match.not_unique(count: T.Count) -> Type:
  {count == T.Absent{} : T.Count} | {count == T.Multiple{} : T.Count}

def text_match.justified(+exact: T.Count, alternate: T.Count, +reply: String) -> Type:
  {reply == "0," : String} |
  (({reply == "1," : String} & {exact == T.Single{} : T.Count}) |
   ({reply == "2," : String} & ({alternate == T.Single{} : T.Count} & {exact == T.Absent{} : T.Count})))

def text_match.complete(+exact: T.Count, alternate: T.Count, +reply: String) -> Type:
  (text_match.not_unique(exact) | {reply == "1," : String}) &
  (({exact == T.Single{} : T.Count} | {exact == T.Multiple{} : T.Count}) |
   (text_match.not_unique(alternate) | {reply == "2," : String}))

def text_match.unique(+exact: T.Count, +alternate: T.Count, +reply: String) -> Type:
  text_match.justified(exact, alternate, reply) & text_match.complete(exact, alternate, reply)

def text_match.tag(count: T.Count) -> Char:
  match count:
    case T.Absent{}:
      'Z'
    case T.Single{}:
      'O'
    case T.Multiple{}:
      'M'

law text_match_unique:
  for +exact: T.Count
  for +alternate: T.Count
  text_match.unique(exact, alternate, F.ffi(SCon{text_match.tag(exact), SCon{text_match.tag(alternate), ""}}))

def text_match.rejected(reply: String) -> Type:
  {reply == "E text_match: malformed request" : String}

def text_match.field(input: String, next: T.Count -> String -> String -> Type, +reply: String) -> Type:
  match input:
    case SNil{}:
      text_match.rejected(reply)
    case SCon{+c, rest}:
      +zero = Char.is_eq(c, 'Z')
      +one = Char.is_eq(c, 'O')
      count = Bool.pick(T.Count, zero, T.Absent{}, Bool.pick(T.Count, one, T.Single{}, T.Multiple{}))
      Bool.pick(Type, zero || (one || Char.is_eq(c, 'M')), next(count, rest, reply), text_match.rejected(reply))

def text_match.end(exact: T.Count, alternate: T.Count, rest: String, result: String) -> Type:
  +reply = result
  Bool.pick(Type, String.is_empty(rest), text_match.unique(exact, alternate, reply), text_match.rejected(reply))

def text_match.alternate(exact: T.Count, input: String, reply: String) -> Type:
  text_match.field(input, text_match.end(exact), reply)

law text_match_wire_domain:
  for +input: String
  text_match.field(input, text_match.alternate, F.ffi(input))
