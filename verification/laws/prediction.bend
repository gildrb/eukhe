import Base
import ../bend/ffi_prediction.bend as Fp
import ../bend/prediction.bend as P

def prediction.first(followup: P.FollowUp<String>) -> Char:
  match followup:
    case P.NoFollowUp{}:
      'N'
    case P.Blocked{}:
      'B'
    case P.Adjacent{_}:
      'A'
    case P.Model{_}:
      'M'

def prediction.last(word: P.WordHint<String>) -> Char:
  match word:
    case P.NoWord{}:
      'N'
    case P.HistoryWord{_}:
      'H'
    case P.DraftWord{_}:
      'D'

def prediction.request(followup: P.FollowUp<String>, phrase: Maybe<&2, String>, word: P.WordHint<String>) -> String:
  SCon{prediction.first(followup), SCon{Bool.pick(Char, Maybe.is_some(&2, String, phrase), 'T', 'F'), SCon{prediction.last(word), SNil{}}}}

def prediction.optimal(followup: P.FollowUp<String>, phrase: Maybe<&2, String>, word: P.WordHint<String>, reply: String, result: Maybe<&2, String>) -> Type:
  match followup phrase word:
    case P.Blocked{} _ _:
      {reply == "0," : String} & {result == None{} : Maybe<&2, String>}
    case P.Adjacent{x} _ _:
      {reply == "1," : String} & {result == Some{x} : Maybe<&2, String>}
    case P.Model{x} _ _:
      {reply == "2," : String} & {result == Some{x} : Maybe<&2, String>}
    case P.NoFollowUp{} Some{x} _:
      {reply == "3," : String} & {result == Some{x} : Maybe<&2, String>}
    case P.NoFollowUp{} None{} P.NoWord{}:
      {reply == "0," : String} & {result == None{} : Maybe<&2, String>}
    case P.NoFollowUp{} None{} P.HistoryWord{x}:
      {reply == "4," : String} & {result == Some{x} : Maybe<&2, String>}
    case P.NoFollowUp{} None{} P.DraftWord{x}:
      {reply == "5," : String} & {result == Some{x} : Maybe<&2, String>}

law prediction_entry_optimal:
  for +followup: P.FollowUp<String>
  for +phrase: Maybe<&2, String>
  for +word: P.WordHint<String>
  prediction.optimal(followup, phrase, word, Fp.ffi(prediction.request(followup, phrase, word)), P.select(String, followup, phrase, word))

def prediction.rejected(reply: String) -> Type:
  {reply == "E prediction: malformed request" : String}

def prediction.valid(+followup: P.FollowUp<String>, +phrase: Maybe<&2, String>, +word: P.WordHint<String>, reply: String) -> Type:
  prediction.optimal(followup, phrase, word, reply, P.select(String, followup, phrase, word))

def prediction.wire.word(followup: P.FollowUp<String>, phrase: Maybe<&2, String>, +n: Bool, +h: Bool, d: Bool, +reply: String) -> Type:
  word = Bool.pick(P.WordHint<String>, n, P.NoWord{}, Bool.pick(P.WordHint<String>, h, P.HistoryWord{""}, P.DraftWord{""}))
  Bool.pick(Type, n || h || d, prediction.valid(followup, phrase, word, reply), prediction.rejected(reply))

def prediction.wire.phrase(followup: P.FollowUp<String>, +t: Bool, f: Bool, +w: Char, +reply: String) -> Type:
  phrase = Bool.pick(Maybe<&2, String>, t, Some{""}, None{})
  valid = prediction.wire.word(followup, phrase, Char.is_eq(w, 'N'), Char.is_eq(w, 'H'), Char.is_eq(w, 'D'), reply)
  Bool.pick(Type, t || f, valid, prediction.rejected(reply))

def prediction.wire.followup(+n: Bool, +b: Bool, +a: Bool, m: Bool, +p: Char, w: Char, +reply: String) -> Type:
  followup = Bool.pick(P.FollowUp<String>, n, P.NoFollowUp{},
    Bool.pick(P.FollowUp<String>, b, P.Blocked{}, Bool.pick(P.FollowUp<String>, a, P.Adjacent{""}, P.Model{""})))
  valid = prediction.wire.phrase(followup, Char.is_eq(p, 'T'), Char.is_eq(p, 'F'), w, reply)
  Bool.pick(Type, n || b || a || m, valid, prediction.rejected(reply))

def prediction.wire(input: String, +reply: String) -> Type:
  match input:
    case SCon{+c, SCon{p, SCon{w, SNil{}}}}:
      prediction.wire.followup(Char.is_eq(c, 'N'), Char.is_eq(c, 'B'), Char.is_eq(c, 'A'), Char.is_eq(c, 'M'), p, w, reply)
    case _:
      prediction.rejected(reply)

law prediction_wire_domain:
  for +input: String
  prediction.wire(input, Fp.ffi(input))
