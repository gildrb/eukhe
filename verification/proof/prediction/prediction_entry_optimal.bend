import Base
import ../../laws/prediction.bend as Prediction
import ../../bend/ffi_prediction.bend as Fp
import ../../bend/prediction.bend as P

def first(f: P.FollowUp<String>) -> P.FollowUp<Nat>:
  match f:
    case P.NoFollowUp{}:
      P.NoFollowUp{}
    case P.Blocked{}:
      P.Blocked{}
    case P.Adjacent{_}:
      P.Adjacent{1n}
    case P.Model{_}:
      P.Model{2n}

def middle(p: Maybe<&2, String>) -> Maybe<&2, Nat>:
  match p:
    case Some{_}:
      Some{3n}
    case None{}:
      None{}

def last(w: P.WordHint<String>) -> P.WordHint<Nat>:
  match w:
    case P.NoWord{}:
      P.NoWord{}
    case P.HistoryWord{_}:
      P.HistoryWord{4n}
    case P.DraftWord{_}:
      P.DraftWord{5n}

def optimal(+f: P.FollowUp<String>, +p: Maybe<&2, String>, +w: P.WordHint<String>) ->
  Prediction.prediction.valid(f, p, w, Fp.answer(first(f), middle(p), last(w))):
  match f p w:
    case P.NoFollowUp{} None{} P.NoWord{}:
      ({==}, {==})
    case P.NoFollowUp{} None{} P.HistoryWord{_}:
      ({==}, {==})
    case P.NoFollowUp{} None{} P.DraftWord{_}:
      ({==}, {==})
    case P.NoFollowUp{} Some{_} _:
      ({==}, {==})
    case P.Blocked{} _ _:
      ({==}, {==})
    case P.Adjacent{_} _ _:
      ({==}, {==})
    case P.Model{_} _ _:
      ({==}, {==})

def word(+w: P.WordHint<String>, +f: P.FollowUp<String>, +p: Maybe<&2, String>) ->
  Prediction.prediction.valid(f, p, w, Fp.word(Char.is_eq(Prediction.prediction.last(w), 'N'), Char.is_eq(Prediction.prediction.last(w), 'H'), Char.is_eq(Prediction.prediction.last(w), 'D'), first(f), middle(p))):
  match w:
    case P.NoWord{}:
      optimal(f, p, P.NoWord{})
    case P.HistoryWord{x}:
      optimal(f, p, P.HistoryWord{x})
    case P.DraftWord{x}:
      optimal(f, p, P.DraftWord{x})

def phrase(+p: Maybe<&2, String>, +f: P.FollowUp<String>, +w: P.WordHint<String>) ->
  Prediction.prediction.valid(f, p, w, Fp.phrase(Char.is_eq(Bool.pick(Char, Maybe.is_some(&2, String, p), 'T', 'F'), 'T'), Char.is_eq(Bool.pick(Char, Maybe.is_some(&2, String, p), 'T', 'F'), 'F'), first(f), Prediction.prediction.last(w))):
  match p:
    case None{}:
      word(w, f, None{})
    case Some{x}:
      word(w, f, Some{x})

def Prediction.prediction_entry_optimal(followup, p, w):
  match followup:
    case P.NoFollowUp{}:
      phrase(p, P.NoFollowUp{}, w)
    case P.Blocked{}:
      phrase(p, P.Blocked{}, w)
    case P.Adjacent{x}:
      phrase(p, P.Adjacent{x}, w)
    case P.Model{x}:
      phrase(p, P.Model{x}, w)
