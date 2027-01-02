import Base
import ./wire.bend as W
import ./prediction_order.bend as P

def answer(result: Maybe<&2, Cmp>) -> String:
  match result:
    case Some{LT{}}:
      W.put_nat(0n, "")
    case Some{EQ{}}:
      W.put_nat(1n, "")
    case Some{GT{}}:
      W.put_nat(2n, "")
    case None{}:
      W.put_nat(3n, "")

def malformed() -> String:
  W.err("prediction_order: malformed request")

def get_cmp.pick(lt: Bool, eq: Bool, gt: Bool, rest: String) -> W.Dec<Cmp>:
  match lt eq gt:
    case True{} _ _:
      W.Got{LT{}, rest}
    case False{} True{} _:
      W.Got{EQ{}, rest}
    case False{} False{} True{}:
      W.Got{GT{}, rest}
    case False{} False{} False{}:
      W.Bad{}

def get_cmp(input: String) -> W.Dec<Cmp>:
  match input:
    case SNil{}:
      W.Bad{}
    case SCon{+c, rest}:
      get_cmp.pick(Char.is_eq(c, 'L'), Char.is_eq(c, 'E'), Char.is_eq(c, 'G'), rest)

def conflict(context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp, has_context: Bool, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{disagree, SNil{}}:
      answer(P.order(has_context, disagree, context, in_draft, frequency, recency))
    case _:
      malformed()

def has_context(context: Cmp, in_draft: Cmp, frequency: Cmp, recency: Cmp, d: W.Dec<Bool>) -> String:
  match d:
    case W.Got{matched, rest}:
      conflict(context, in_draft, frequency, recency, matched, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def recency(context: Cmp, in_draft: Cmp, frequency: Cmp, d: W.Dec<Cmp>) -> String:
  match d:
    case W.Got{recent, rest}:
      has_context(context, in_draft, frequency, recent, W.get_bool(rest))
    case W.Bad{}:
      malformed()

def frequency(context: Cmp, in_draft: Cmp, d: W.Dec<Cmp>) -> String:
  match d:
    case W.Got{count, rest}:
      recency(context, in_draft, count, get_cmp(rest))
    case W.Bad{}:
      malformed()

def in_draft(context: Cmp, d: W.Dec<Cmp>) -> String:
  match d:
    case W.Got{present, rest}:
      frequency(context, present, get_cmp(rest))
    case W.Bad{}:
      malformed()

def context(d: W.Dec<Cmp>) -> String:
  match d:
    case W.Got{matched, rest}:
      in_draft(matched, get_cmp(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  context(get_cmp(input))
