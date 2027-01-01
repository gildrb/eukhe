import Base
import ../../laws/prediction.bend as Prediction
import ../../bend/ffi_prediction.bend as Fp
import ../../bend/prediction.bend as P
import ./prediction_entry_optimal.bend as Entry

def word(+n: Bool, +h: Bool, +d: Bool, +f: P.FollowUp<String>, +p: Maybe<&2, String>) ->
  Prediction.prediction.wire.word(f, p, n, h, d, Fp.word(n, h, d, Entry.first(f), Entry.middle(p))):
  match n h d:
    case True{} _ _:
      Entry.optimal(f, p, P.NoWord{})
    case False{} True{} _:
      Entry.optimal(f, p, P.HistoryWord{""})
    case False{} False{} True{}:
      Entry.optimal(f, p, P.DraftWord{""})
    case False{} False{} False{}:
      {==}

def phrase(+t: Bool, +b: Bool, +f: P.FollowUp<String>, +w: Char) ->
  Prediction.prediction.wire.phrase(f, t, b, w, Fp.phrase(t, b, Entry.first(f), w)):
  match t b:
    case True{} _:
      word(Char.is_eq(w, 'N'), Char.is_eq(w, 'H'), Char.is_eq(w, 'D'), f, Some{""})
    case False{} True{}:
      word(Char.is_eq(w, 'N'), Char.is_eq(w, 'H'), Char.is_eq(w, 'D'), f, None{})
    case False{} False{}:
      {==}

def followup(+n: Bool, +b: Bool, +a: Bool, +m: Bool, +p: Char, +w: Char) ->
  Prediction.prediction.wire.followup(n, b, a, m, p, w, Fp.followup(n, b, a, m, p, w)):
  match n b a m:
    case True{} _ _ _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.NoFollowUp{}, w)
    case False{} True{} _ _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Blocked{}, w)
    case False{} False{} True{} _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Adjacent{""}, w)
    case False{} False{} False{} True{}:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Model{""}, w)
    case False{} False{} False{} False{}:
      {==}

def Prediction.prediction_wire_domain(input):
  match input:
    case SCon{+c, SCon{p, SCon{w, SNil{}}}}:
      followup(Char.is_eq(c, 'N'), Char.is_eq(c, 'B'), Char.is_eq(c, 'A'), Char.is_eq(c, 'M'), p, w)
    case SNil{}:
      {==}
    case SCon{_, SNil{}}:
      {==}
    case SCon{_, SCon{_, SNil{}}}:
      {==}
    case SCon{_, SCon{_, SCon{_, SCon{_, _}}}}:
      {==}
