import Base
import ../../laws/trial_winner.bend as L
import ./trial_winner_entry_refines.bend as Entry
import ./trial_winner_wire_domain.bend as Wire

def skipped(+ids: List<&2, Nat>) -> {L.skip(L.summarize(ids)) == L.summarize(ids) : L.Selection}:
  match ids:
    case Nil{}:
      {==}
    case Con{id, Nil{}}:
      {==}
    case Con{id, Con{other, rest}}:
      {==}

def measured(+ids: List<&2, Nat>, +id: Nat, +order: Cmp) -> {L.advance(L.summarize(ids), id, order) == L.summarize(L.leaders(ids, id, order)) : L.Selection}:
  match ids:
    case Nil{}:
      {==}
    case Con{head, Nil{}}:
      match order:
        case LT{}:
          {==}
        case EQ{}:
          {==}
        case GT{}:
          {==}
    case Con{head, Con{other, rest}}:
      match order:
        case LT{}:
          {==}
        case EQ{}:
          {==}
        case GT{}:
          {==}

def L.trial_winner_unique_maximum(batch):
  match batch:
    case L.StartBatch{}:
      {==}
    case L.Ineligible{+prior}:
      %skipped(L.maxima(prior)) : {L.skip(L.run_batch(prior)) == _ : L.Selection}
      %L.trial_winner_unique_maximum(prior) : {L.skip(L.run_batch(prior)) == L.skip(_) : L.Selection}
      {==}
    case L.Measured{+prior, +id, +order}:
      %measured(L.maxima(prior), id, order) : {L.advance(L.run_batch(prior), id, order) == _ : L.Selection}
      %L.trial_winner_unique_maximum(prior) : {L.advance(L.run_batch(prior), id, order) == L.advance(_, id, order) : L.Selection}
      {==}
