import Base
import ../bend/ffi_review.bend as F

def review.request(same_input: Bool, settled: Bool) -> String:
  SCon{Bool.pick(Char, same_input, 'T', 'F'), SCon{Bool.pick(Char, settled, 'T', 'F'), SNil{}}}

def review.retained(+reply: String) -> Bool:
  String.eq(reply, "0,") || String.eq(reply, "1,")

def review.disposition(+same_input: Bool, settled: Bool, +reply: String) -> Type:
  Bool.pick(Type, same_input, {reply == "0," : String}, {reply == "1," : String} | {reply == "2," : String}) &
  {review.retained(reply) == (same_input || Bool.not(settled)) : Bool}

law review_entry_disposition:
  for +same_input: Bool
  for +settled: Bool
  review.disposition(same_input, settled, F.ffi(review.request(same_input, settled)))

def review.pending(~entry: String -> String, inputs: List<&2, Bool>, -A: Data, capture: Maybe<&2, A>) -> Maybe<&2, A>:
  match inputs:
    case Nil{}:
      capture
    case Con{same, rest}:
      retained = review.retained(entry(review.request(same, False{})))
      review.pending(~entry, rest, A, Bool.pick(Maybe<&2, A>, retained, capture, None{}))

law review_interjections:
  for inputs: List<&2, Bool>
  for -A: Data
  for +capture: A
  {review.pending(~F.ffi, inputs, A, Some{capture}) == Some{capture} : Maybe<&2, A>}

def review.flag(+c: Char) -> Bool:
  Char.is_eq(c, 'T') || Char.is_eq(c, 'F')

def review.frame(input: String) -> Bool:
  match input:
    case SCon{a, SCon{b, SNil{}}}:
      review.flag(a) && review.flag(b)
    case _:
      False{}

law review_wire_domain:
  for +input: String
  for malformed: {review.frame(input) == False{} : Bool}
  {F.ffi(input) == "E review: malformed request" : String}
