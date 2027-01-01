import Base
import ../bend/trial_winner.bend as T
import ../bend/ffi_trial_winner.bend as F
import ../bend/wire.bend as W

type Batch is Data:
  StartBatch{}
  Ineligible{prior: Batch}
  Measured{prior: Batch, id: Nat, order: Cmp}

def leaders(ids: List<&2, Nat>, id: Nat, order: Cmp) -> List<&2, Nat>:
  match ids:
    case Nil{}:
      [id]
    case Con{head, tail}:
      match order:
        case LT{}:
          head <> tail
        case EQ{}:
          id <> head <> tail
        case GT{}:
          [id]

def maxima(batch: Batch) -> List<&2, Nat>:
  match batch:
    case StartBatch{}:
      Nil{}
    case Ineligible{prior}:
      maxima(prior)
    case Measured{prior, id, order}:
      leaders(maxima(prior), id, order)

type Selection is Data:
  Vacant{}
  Sole{id: Nat}
  Multiple{}
  InvalidStep{}

def summarize(ids: List<&2, Nat>) -> Selection:
  match ids:
    case Nil{}:
      Vacant{}
    case Con{id, Nil{}}:
      Sole{id}
    case Con{id, Con{other, rest}}:
      Multiple{}

def state(s: Selection) -> T.Standing:
  match s:
    case Vacant{}:
      T.NoGain{}
    case Sole{id}:
      T.UniqueGain{}
    case Multiple{}:
      T.TiedGain{}
    case InvalidStep{}:
      T.NoGain{}

def apply_step(s: Selection, id: Nat, action: T.Action) -> Selection:
  match action:
    case T.KeepGain{}:
      s
    case T.ReplaceGain{}:
      Sole{id}
    case T.TieGain{}:
      Multiple{}
    case _:
      InvalidStep{}

def observe(s: Selection, order: Cmp) -> T.Observation:
  match s:
    case Vacant{}:
      T.FirstGain{}
    case _:
      T.CompareGain{order}

def advance(+s: Selection, id: Nat, order: Cmp) -> Selection:
  apply_step(s, id, T.decide(state(s), observe(s, order)))

def skip(+s: Selection) -> Selection:
  apply_step(s, 0n, T.decide(state(s), T.SkipGain{}))

def run_batch(batch: Batch) -> Selection:
  match batch:
    case StartBatch{}:
      Vacant{}
    case Ineligible{prior}:
      skip(run_batch(prior))
    case Measured{prior, id, order}:
      advance(run_batch(prior), id, order)

law trial_winner_unique_maximum:
  for +batch: Batch
  {run_batch(batch) == summarize(maxima(batch)) : Selection}

def malformed() -> String:
  "E trial_winner: malformed request"

def expected(n: Nat, event: Nat) -> String:
  match event:
    case 0n:
      "0,"
    case 1n:
      Bool.pick(String, Nat.is_eq(n, 0n), "1,", "3,")
    case 2n:
      Bool.pick(String, Nat.is_eq(n, 0n), "3,", "0,")
    case 3n:
      Bool.pick(String, Nat.is_eq(n, 0n), "3,", "2,")
    case 4n:
      Bool.pick(String, Nat.is_eq(n, 0n), "3,", "1,")
    case 5n:
      "3,"
    case 6n:
      Bool.pick(String, Nat.is_eq(n, 1n), "4,", "3,")
    case 7n:
      Bool.pick(String, Nat.is_eq(n, 1n), "5,", "3,")
    case 8n+rest:
      malformed()

law trial_winner_entry_refines:
  for +n: Nat
  for +event: Nat
  {F.dispatch(Nat.min(n, 2n), event) == expected(n, event) : String}

def request(event: W.Dec<Nat>, n: Nat) -> String:
  match event:
    case W.Got{tag, SNil{}}:
      match n:
        case 0n:
          expected(0n, tag)
        case 1n:
          expected(1n, tag)
        case 2n:
          expected(2n, tag)
        case 3n+rest:
          malformed()
    case _:
      malformed()

def wire(first: W.Dec<Nat>) -> String:
  match first:
    case W.Got{n, rest}:
      request(W.get_nat(rest), n)
    case W.Bad{}:
      malformed()

law trial_winner_wire_domain:
  for +input: String
  {F.ffi(input) == wire(W.get_nat(input)) : String}
