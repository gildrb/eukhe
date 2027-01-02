import Base
import ./wire.bend as W
import ./prediction.bend as P

def malformed() -> String:
  W.err("prediction: malformed request")

def answer(followup: P.FollowUp<Nat>, phrase: Maybe<&2, Nat>, word: P.WordHint<Nat>) -> String:
  W.put_nat(Maybe.default(&2, Nat, P.select(Nat, followup, phrase, word), 0n), "")

def word(n: Bool, h: Bool, d: Bool, followup: P.FollowUp<Nat>, phrase: Maybe<&2, Nat>) -> String:
  match n h d:
    case True{} _ _:
      answer(followup, phrase, P.NoWord{})
    case False{} True{} _:
      answer(followup, phrase, P.HistoryWord{4n})
    case False{} False{} True{}:
      answer(followup, phrase, P.DraftWord{5n})
    case False{} False{} False{}:
      malformed()

def phrase(t: Bool, f: Bool, followup: P.FollowUp<Nat>, +w: Char) -> String:
  match t f:
    case True{} _:
      word(Char.is_eq(w, 'N'), Char.is_eq(w, 'H'), Char.is_eq(w, 'D'), followup, Some{3n})
    case False{} True{}:
      word(Char.is_eq(w, 'N'), Char.is_eq(w, 'H'), Char.is_eq(w, 'D'), followup, None{})
    case False{} False{}:
      malformed()

def followup(n: Bool, b: Bool, a: Bool, m: Bool, +p: Char, w: Char) -> String:
  match n b a m:
    case True{} _ _ _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.NoFollowUp{}, w)
    case False{} True{} _ _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Blocked{}, w)
    case False{} False{} True{} _:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Adjacent{1n}, w)
    case False{} False{} False{} True{}:
      phrase(Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), P.Model{2n}, w)
    case False{} False{} False{} False{}:
      malformed()

def ffi(input: String) -> String:
  match input:
    case SCon{+c, SCon{p, SCon{w, SNil{}}}}:
      followup(Char.is_eq(c, 'N'), Char.is_eq(c, 'B'), Char.is_eq(c, 'A'), Char.is_eq(c, 'M'), p, w)
    case _:
      malformed()
