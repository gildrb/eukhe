import Base
import ../bend/submission.bend as Sb
import ../bend/ffi_submission.bend as FSb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def settled_spec(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      False{}
    case Sb.InPlaced{e}:
      False{}
    case Sb.InAnswered{e, a}:
      True{}
    case Sb.InDropped{m}:
      True{}
    case Sb.WrQueued{}:
      False{}
    case Sb.WrPlaced{e}:
      True{}
    case Sb.WrDropped{}:
      True{}

def queued_spec(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      True{}
    case Sb.InPlaced{e}:
      False{}
    case Sb.InAnswered{e, a}:
      False{}
    case Sb.InDropped{m}:
      False{}
    case Sb.WrQueued{}:
      True{}
    case Sb.WrPlaced{e}:
      False{}
    case Sb.WrDropped{}:
      False{}

def placed_input_spec(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      False{}
    case Sb.InPlaced{e}:
      True{}
    case Sb.InAnswered{e, a}:
      False{}
    case Sb.InDropped{m}:
      False{}
    case Sb.WrQueued{}:
      False{}
    case Sb.WrPlaced{e}:
      False{}
    case Sb.WrDropped{}:
      False{}

def unanswered_spec(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      False{}
    case Sb.InPlaced{e}:
      False{}
    case Sb.InAnswered{e, a}:
      False{}
    case Sb.InDropped{m}:
      True{}
    case Sb.WrQueued{}:
      False{}
    case Sb.WrPlaced{e}:
      False{}
    case Sb.WrDropped{}:
      True{}

def entry_spec(s: Sb.Sub) -> Maybe<&2, Nat>:
  match s:
    case Sb.InQueued{}:
      None{}
    case Sb.InPlaced{e}:
      Some{e}
    case Sb.InAnswered{e, a}:
      Some{e}
    case Sb.InDropped{m}:
      m
    case Sb.WrQueued{}:
      None{}
    case Sb.WrPlaced{e}:
      Some{e}
    case Sb.WrDropped{}:
      None{}

def input_spec(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      True{}
    case Sb.InPlaced{e}:
      True{}
    case Sb.InAnswered{e, a}:
      True{}
    case Sb.InDropped{m}:
      True{}
    case Sb.WrQueued{}:
      False{}
    case Sb.WrPlaced{e}:
      False{}
    case Sb.WrDropped{}:
      False{}

def rank_spec(s: Sb.Sub) -> Nat:
  match s:
    case Sb.InQueued{}:
      0n
    case Sb.InPlaced{e}:
      1n
    case Sb.InAnswered{e, a}:
      2n
    case Sb.InDropped{m}:
      2n
    case Sb.WrQueued{}:
      0n
    case Sb.WrPlaced{e}:
      2n
    case Sb.WrDropped{}:
      2n

def kept_entry(m: Maybe<&2, Nat>, k: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{e}:
      match k:
        case None{}:
          False{}
        case Some{f}:
          Nat.is_eq(e, f)

def moves_ok.to(+s: Sb.Sub, +n: Sb.Sub) -> Bool:
  Bool.and(Bool.not(Bool.xor(input_spec(s), input_spec(n))), Bool.and(Nat.is_lt(rank_spec(s), rank_spec(n)), kept_entry(entry_spec(s), entry_spec(n))))

def moves_ok(+s: Sb.Sub, o: Sb.Out) -> Bool:
  match o:
    case Sb.Stays{}:
      True{}
    case Sb.Moves{n}:
      moves_ok.to(s, n)
    case Sb.Refused{y}:
      True{}

law submission_place:
  for e: Nat
  {Sb.step(Sb.InQueued{}, Sb.Place{e}) == Sb.Moves{Sb.InPlaced{e}} : Sb.Out} & {Sb.step(Sb.WrQueued{}, Sb.Place{e}) == Sb.Moves{Sb.WrPlaced{e}} : Sb.Out}

law submission_place_refused:
  for +s: Sb.Sub
  for e: Nat
  for open: {settled_spec(s) == False{} : Bool}
  for nq: {queued_spec(s) == False{} : Bool}
  {Sb.step(s, Sb.Place{e}) == Sb.Refused{Sb.NotQueued{}} : Sb.Out}

law submission_answer:
  for e: Nat
  for a: Nat
  {Sb.step(Sb.InPlaced{e}, Sb.Answer{a}) == Sb.Moves{Sb.InAnswered{e, a}} : Sb.Out}

law submission_answer_refused:
  for +s: Sb.Sub
  for a: Nat
  for open: {settled_spec(s) == False{} : Bool}
  for np: {placed_input_spec(s) == False{} : Bool}
  {Sb.step(s, Sb.Answer{a}) == Sb.Refused{Sb.NotPlacedInput{}} : Sb.Out}

law submission_drop:
  for +s: Sb.Sub
  for open: {settled_spec(s) == False{} : Bool}
  exs n: Sb.Sub
  {Sb.step(s, Sb.Drop{}) == Sb.Moves{n} : Sb.Out} & {unanswered_spec(n) == True{} : Bool} & {input_spec(n) == input_spec(s) : Bool} & {entry_spec(n) == entry_spec(s) : Maybe<&2, Nat>}

law submission_settled_stays:
  for +s: Sb.Sub
  for c: Sb.Change
  for done: {settled_spec(s) == True{} : Bool}
  {Sb.step(s, c) == Sb.Stays{} : Sb.Out}

law submission_moves_forward:
  for +s: Sb.Sub
  for c: Sb.Change
  {moves_ok(s, Sb.step(s, c)) == True{} : Bool}

law submission_example:
  {Sb.step(Sb.InQueued{}, Sb.Place{7n}) == Sb.Moves{Sb.InPlaced{7n}} : Sb.Out} &
  {Sb.step(Sb.InPlaced{7n}, Sb.Answer{9n}) == Sb.Moves{Sb.InAnswered{7n, 9n}} : Sb.Out} &
  {Sb.step(Sb.WrQueued{}, Sb.Place{3n}) == Sb.Moves{Sb.WrPlaced{3n}} : Sb.Out} &
  {Sb.step(Sb.WrPlaced{3n}, Sb.Answer{9n}) == Sb.Stays{} : Sb.Out} &
  {Sb.step(Sb.InQueued{}, Sb.Answer{9n}) == Sb.Refused{Sb.NotPlacedInput{}} : Sb.Out} &
  {Sb.step(Sb.InPlaced{7n}, Sb.Drop{}) == Sb.Moves{Sb.InDropped{Some{7n}}} : Sb.Out}

def spell_sub(s: Sb.Sub, rest: String) -> String:
  match s:
    case Sb.InQueued{}:
      Wr.put_nat(0n, rest)
    case Sb.InPlaced{e}:
      Wr.put_nat(1n, Wr.put_nat(e, rest))
    case Sb.InAnswered{e, a}:
      Wr.put_nat(2n, Wr.put_nat(e, Wr.put_nat(a, rest)))
    case Sb.InDropped{m}:
      match m:
        case None{}:
          Wr.put_nat(3n, rest)
        case Some{e}:
          Wr.put_nat(4n, Wr.put_nat(e, rest))
    case Sb.WrQueued{}:
      Wr.put_nat(5n, rest)
    case Sb.WrPlaced{e}:
      Wr.put_nat(6n, Wr.put_nat(e, rest))
    case Sb.WrDropped{}:
      Wr.put_nat(7n, rest)

def spell_change(c: Sb.Change, rest: String) -> String:
  match c:
    case Sb.Place{e}:
      Wr.put_nat(0n, Wr.put_nat(e, rest))
    case Sb.Answer{a}:
      Wr.put_nat(1n, Wr.put_nat(a, rest))
    case Sb.Drop{}:
      Wr.put_nat(2n, rest)

def spell_req(s: Sb.Sub, c: Sb.Change, rest: String) -> String:
  spell_sub(s, spell_change(c, rest))

def spell_out(o: Sb.Out) -> String:
  match o:
    case Sb.Stays{}:
      Wr.put_nat(0n, "")
    case Sb.Moves{n}:
      Wr.put_nat(1n, spell_sub(n, ""))
    case Sb.Refused{y}:
      match y:
        case Sb.NotQueued{}:
          Wr.put_nat(2n, Wr.put_nat(0n, ""))
        case Sb.NotPlacedInput{}:
          Wr.put_nat(2n, Wr.put_nat(1n, ""))

def fst(q: Sb.Sub & Sb.Change) -> Sb.Sub:
  (s, c) = q
  s

def snd(q: Sb.Sub & Sb.Change) -> Sb.Change:
  (s, c) = q
  c

def sub_fits(s: Sb.Sub) -> Bool:
  match s:
    case Sb.InQueued{}:
      True{}
    case Sb.InPlaced{e}:
      LawsBase.wire_fits(e)
    case Sb.InAnswered{e, a}:
      Bool.and(LawsBase.wire_fits(e), LawsBase.wire_fits(a))
    case Sb.InDropped{m}:
      LawsBase.wire_mfits(m)
    case Sb.WrQueued{}:
      True{}
    case Sb.WrPlaced{e}:
      LawsBase.wire_fits(e)
    case Sb.WrDropped{}:
      True{}

def change_fits(c: Sb.Change) -> Bool:
  match c:
    case Sb.Place{e}:
      LawsBase.wire_fits(e)
    case Sb.Answer{a}:
      LawsBase.wire_fits(a)
    case Sb.Drop{}:
      True{}

law submission_ffi_answers:
  for +s: Sb.Sub
  for +c: Sb.Change
  for sf: {sub_fits(s) == True{} : Bool}
  for cf: {change_fits(c) == True{} : Bool}
  {FSb.ffi(spell_req(s, c, "")) == spell_out(Sb.step(s, c)) : String}

law submission_ffi_exact:
  for +x: String
  for ok: {LawsBase.wire_opens_err(FSb.ffi(x)) == False{} : Bool}
  exs q: Sb.Sub & Sb.Change
  {x == spell_req(fst(q), snd(q), "") : String}

law submission_ffi_left_over:
  for +s: Sb.Sub
  for +c: Sb.Change
  for +h: Char
  for +t: String
  for sf: {sub_fits(s) == True{} : Bool}
  for cf: {change_fits(c) == True{} : Bool}
  {FSb.ffi(spell_req(s, c, SCon{h, t})) == Wr.err("submission: input left after the request") : String}

law submission_ffi_example:
  {FSb.ffi("1,7,1,9,") == "1,2,7,9," : String} &
  {FSb.ffi("0,1,9,") == "2,1," : String} &
  {FSb.ffi("8,2,") == Wr.err("submission: malformed request") : String} &
  {FSb.ffi("0,3,") == Wr.err("submission: malformed request") : String} &
  {FSb.ffi("0,") == Wr.err("submission: malformed request") : String}

law submission_ffi_bad_submission:
  for +k: Nat
  for +x: String
  for fit: {LawsBase.wire_fits(8n+k) == True{} : Bool}
  {FSb.ffi(Wr.put_nat(8n+k, x)) == Wr.err("submission: malformed request") : String}

law submission_ffi_bad_change:
  for +s: Sb.Sub
  for +k: Nat
  for +x: String
  for sf: {sub_fits(s) == True{} : Bool}
  for fit: {LawsBase.wire_fits(3n+k) == True{} : Bool}
  {FSb.ffi(spell_sub(s, Wr.put_nat(3n+k, x))) == Wr.err("submission: malformed request") : String}

law submission_ffi_no_change:
  for +s: Sb.Sub
  for sf: {sub_fits(s) == True{} : Bool}
  {FSb.ffi(spell_sub(s, "")) == Wr.err("submission: malformed request") : String}

type SpecReq is Data:
  SpecReq{sub: Sb.Sub, change: Sb.Change}

def read_change.one(r: Wr.Dec<Nat>, k: Nat) -> Wr.Dec<Sb.Change>:
  match r:
    case Wr.Got{n, s}:
      match k:
        case 0n:
          Wr.Got{Sb.Place{n}, s}
        case 1n+u:
          Wr.Got{Sb.Answer{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_change(r: Wr.Dec<Nat>) -> Wr.Dec<Sb.Change>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          read_change.one(Wr.get_nat(s), 0n)
        case 1n:
          read_change.one(Wr.get_nat(s), 1n)
        case 2n:
          Wr.Got{Sb.Drop{}, s}
        case 3n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def read_req.change(x: Sb.Sub, r: Wr.Dec<Sb.Change>) -> Wr.Dec<SpecReq>:
  match r:
    case Wr.Got{c, s}:
      Wr.Got{SpecReq{x, c}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_req(r: Wr.Dec<Sb.Sub>) -> Wr.Dec<SpecReq>:
  match r:
    case Wr.Got{x, s}:
      read_req.change(x, read_change(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def read_sub.one(r: Wr.Dec<Nat>, k: Nat) -> Wr.Dec<Sb.Sub>:
  match r:
    case Wr.Got{e, s}:
      match k:
        case 0n:
          Wr.Got{Sb.InPlaced{e}, s}
        case 1n:
          Wr.Got{Sb.InDropped{Some{e}}, s}
        case 2n+u:
          Wr.Got{Sb.WrPlaced{e}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_sub.answer(e: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Sb.Sub>:
  match r:
    case Wr.Got{a, s}:
      Wr.Got{Sb.InAnswered{e, a}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_sub.two(r: Wr.Dec<Nat>) -> Wr.Dec<Sb.Sub>:
  match r:
    case Wr.Got{e, s}:
      read_sub.answer(e, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_sub(r: Wr.Dec<Nat>) -> Wr.Dec<Sb.Sub>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{Sb.InQueued{}, s}
        case 1n:
          read_sub.one(Wr.get_nat(s), 0n)
        case 2n:
          read_sub.two(Wr.get_nat(s))
        case 3n:
          Wr.Got{Sb.InDropped{None{}}, s}
        case 4n:
          read_sub.one(Wr.get_nat(s), 1n)
        case 5n:
          Wr.Got{Sb.WrQueued{}, s}
        case 6n:
          read_sub.one(Wr.get_nat(s), 2n)
        case 7n:
          Wr.Got{Sb.WrDropped{}, s}
        case 8n+u:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def read_spec(s: String) -> Wr.Dec<SpecReq>:
  read_req(read_sub(Wr.get_nat(s)))

law submission_ffi_malformed_exact:
  for +x: String
  for no: {read_spec(x) == Wr.Bad{} : Wr.Dec<SpecReq>}
  {FSb.ffi(x) == Wr.err("submission: malformed request") : String}
