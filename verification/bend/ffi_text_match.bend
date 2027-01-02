import Base
import ./wire.bend as W
import ./text_match.bend as T

def answer(choice: T.Choice) -> String:
  match choice:
    case T.Abstain{}:
      W.put_nat(0n, "")
    case T.Exact{}:
      W.put_nat(1n, "")
    case T.Alternate{}:
      W.put_nat(2n, "")

def malformed() -> String:
  W.err("text_match: malformed request")

def count(zero: Bool, one: Bool, many: Bool, rest: String) -> W.Dec<T.Count>:
  match zero one many:
    case True{} _ _:
      W.Got{T.Absent{}, rest}
    case False{} True{} _:
      W.Got{T.Single{}, rest}
    case False{} False{} True{}:
      W.Got{T.Multiple{}, rest}
    case False{} False{} False{}:
      W.Bad{}

def read_count(input: String) -> W.Dec<T.Count>:
  match input:
    case SNil{}:
      W.Bad{}
    case SCon{+c, rest}:
      count(Char.is_eq(c, 'Z'), Char.is_eq(c, 'O'), Char.is_eq(c, 'M'), rest)

def alternate(exact: T.Count, d: W.Dec<T.Count>) -> String:
  match d:
    case W.Got{other, SNil{}}:
      answer(T.choose(exact, other))
    case _:
      malformed()

def exact(d: W.Dec<T.Count>) -> String:
  match d:
    case W.Got{first, rest}:
      alternate(first, read_count(rest))
    case W.Bad{}:
      malformed()

def ffi(input: String) -> String:
  exact(read_count(input))
