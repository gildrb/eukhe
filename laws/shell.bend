import Base
import ../bend/ffi_shell.bend as FSh
import ../bend/tools.bend as Tl
import ../bend/wire.bend as Wr
import ../bend/wire_flat.bend as Fl
import ./base.bend as LawsBase

def spell_ns(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def spell_flag(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def spell_piece(p: Tl.Piece) -> List<&2, Nat>:
  match p:
    case Tl.Piece{o, s, m}:
      spell_flag(s) <> spell_flag(m) <> o

def spell_pieces(ps: List<&2, Tl.Piece>) -> List<&2, List<&2, Nat>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      spell_piece(p) <> spell_pieces(rest)

def spell_req(q: FSh.Req, rest: String) -> String:
  match q:
    case FSh.QVerdict{ps}:
      Wr.put_nat(3n, spell_ns(Fl.flat(spell_pieces(ps)), rest))

def ns_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def req_fits(q: FSh.Req) -> Bool:
  match q:
    case FSh.QVerdict{ps}:
      ns_fit(Fl.flat(spell_pieces(ps)))

def spell_verdict(v: Tl.Verdict) -> Nat:
  match v:
    case Tl.Runs{}:
      0n
    case Tl.Refused{}:
      1n

def refused(v: Tl.Verdict) -> Bool:
  match v:
    case Tl.Runs{}:
      False{}
    case Tl.Refused{}:
      True{}

def piece_part(p: Tl.Piece) -> Tl.Part:
  match p:
    case Tl.Piece{o, s, m}:
      Tl.Part{o, s}

def pieces_parts(ps: List<&2, Tl.Piece>) -> List<&2, Tl.Part>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      piece_part(p) <> pieces_parts(rest)

def spell_answer(q: FSh.Req) -> String:
  match q:
    case FSh.QVerdict{+ps}:
      spell_ns(Tl.pieces.effs(ps), Wr.put_nat(spell_verdict(Tl.verdict(ps)), ""))

def malformed() -> String:
  SCon{'E', SCon{' ', "shell: malformed request"}}

law shell_ffi_answers:
  for +q: FSh.Req
  for fits: {req_fits(q) == True{} : Bool}
  {FSh.ffi(spell_req(q, "")) == spell_answer(q) : String}

law shell_ffi_reads:
  for +q: FSh.Req
  for +rest: String
  for fits: {req_fits(q) == True{} : Bool}
  {FSh.get_req(spell_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FSh.Req>}

law shell_ffi_left_over:
  for +q: FSh.Req
  for +more: String
  for fits: {req_fits(q) == True{} : Bool}
  for some: {String.is_empty(more) == False{} : Bool}
  {FSh.ffi(spell_req(q, more)) == malformed() : String}

law shell_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSh.ffi(s)) == False{} : Bool}
  exs q: FSh.Req
  {s == spell_req(q, "") : String} & {req_fits(q) == True{} : Bool}

law shell_ffi_req_exact:
  for +s: String
  for +q: FSh.Req
  for +rest: String
  for +h: {FSh.get_req(s) == Wr.Got{q, rest} : Wr.Dec<FSh.Req>}
  {s == spell_req(q, rest) : String} & {req_fits(q) == True{} : Bool}

law shell_ffi_req_example:
  {[FSh.get_req("0,"), FSh.get_req("4,"), FSh.get_req("03,"), FSh.get_req("")] == [Wr.Bad{}, Wr.Bad{}, Wr.Bad{}, Wr.Bad{}] : List<&2, Wr.Dec<FSh.Req>>}

law shell_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FSh.ffi(s)) == True{} : Bool}
  {FSh.ffi(s) == malformed() : String}

law shell_ffi_example:
  {FSh.ffi("0,1,1,7,1,1,3,0,2,1,0,") == malformed() : String} &
  {FSh.ffi("1,1,0,1,0,") == malformed() : String} &
  {FSh.ffi("2,4,T") == malformed() : String} &
  {FSh.ffi("4,") == malformed() : String} &
  {FSh.ffi("3,4,1,1,1,0,") == "1,0,0," : String} &
  {FSh.ffi("3,5,1,2,2,6,0,") == "2,1,5,1," : String} &
  {FSh.ffi("3,3,1,3,0,") == malformed() : String}

law shell_verdict_none:
  {Tl.verdict(Nil{}) == Tl.Runs{} : Tl.Verdict}

law shell_verdict_one:
  for +o: List<&2, Nat>
  for +s: Bool
  for +m: Bool
  {refused(Tl.verdict([Tl.Piece{o, s, m}])) == m : Bool}

law shell_verdict_concat:
  for +ps: List<&2, Tl.Piece>
  for +qs: List<&2, Tl.Piece>
  {refused(Tl.verdict(List.append(&2, Tl.Piece, ps, qs))) == Bool.or(refused(Tl.verdict(ps)), refused(Tl.verdict(qs))) : Bool}

law shell_verdict_effects:
  for +ps: List<&2, Tl.Piece>
  {Tl.pieces.effs(ps) == Tl.join(Tl.parts.effs(pieces_parts(ps))) : List<&2, Nat>}

def sh_steps(ss: List<&2, Tl.Planned>) -> List<&2, Tl.Step>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Tl.Planned{i, e, m}:
          Tl.Step{i, e} <> sh_steps(rest)

def sh_none_own(ss: List<&2, Tl.Planned>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case s <> rest:
      match s:
        case Tl.Planned{i, e, m}:
          Bool.and(Bool.not(m), sh_none_own(rest))

law shell_plan:
  for +i: Nat
  for +ps: List<&2, Tl.Piece>
  {Tl.plan(i, ps) == Tl.Planned{i, Tl.pieces.effs(ps), refused(Tl.verdict(ps))} : Tl.Planned}

law shell_script_runs_all:
  for +ss: List<&2, Tl.Planned>
  for free: {sh_none_own(ss) == True{} : Bool}
  {Tl.script(ss) == Tl.Did{sh_steps(ss), Tl.AllRan{}} : Tl.Did}

law shell_script_stops:
  for +pre: List<&2, Tl.Planned>
  for +i: Nat
  for +e: List<&2, Nat>
  for +post: List<&2, Tl.Planned>
  for free: {sh_none_own(pre) == True{} : Bool}
  {Tl.script(List.append(&2, Tl.Planned, pre, Tl.Planned{i, e, True{}} <> post)) == Tl.Did{sh_steps(pre), Tl.StoppedAt{i}} : Tl.Did}

law shell_effects_concat:
  for +ps: List<&2, Tl.Part>
  for +qs: List<&2, Tl.Part>
  {Tl.join(Tl.parts.effs(List.append(&2, Tl.Part, ps, qs))) == List.append(&2, Nat, Tl.join(Tl.parts.effs(ps)), Tl.join(Tl.parts.effs(qs))) : List<&2, Nat>}

law shell_effects_secret_first:
  for +o: List<&2, Nat>
  {Tl.join(Tl.parts.effs([Tl.Part{o, True{}}])) == 6n <> Tl.join(Tl.parts.effs([Tl.Part{o, False{}}])) : List<&2, Nat>}

law shell_effects_own_split:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  {Tl.join(Tl.parts.effs([Tl.Part{List.append(&2, Nat, xs, ys), False{}}])) == List.append(&2, Nat, Tl.join(Tl.parts.effs([Tl.Part{xs, False{}}])), Tl.join(Tl.parts.effs([Tl.Part{ys, False{}}]))) : List<&2, Nat>}

law shell_effects_own_code:
  for +c: Nat
  for not6: {Nat.is_eq(c, 6n) == False{} : Bool}
  {Tl.join(Tl.parts.effs([Tl.Part{[c], False{}}])) == [c] : List<&2, Nat>}

law shell_effects_own_six:
  {Tl.join(Tl.parts.effs([Tl.Part{[6n], False{}}])) == Nil{} : List<&2, Nat>} &
  {Tl.join(Tl.parts.effs([Tl.Part{Nil{}, False{}}])) == Nil{} : List<&2, Nat>}

law shell_flat_concat:
  for +xss: List<&2, List<&2, Nat>>
  for +yss: List<&2, List<&2, Nat>>
  {Fl.flat(List.append(&2, List<&2, Nat>, xss, yss)) == List.append(&2, Nat, Fl.flat(xss), Fl.flat(yss)) : List<&2, Nat>}

law shell_flat_one_items:
  for +xs: List<&2, Nat>
  for +i: Nat
  for +x: Nat
  for at: {List.get(&2, Nat, xs, i) == Some{x} : Maybe<&2, Nat>}
  {List.get(&2, Nat, Fl.flat([xs]), i) == Some{1n+x} : Maybe<&2, Nat>}

law shell_flat_one_end:
  for +xs: List<&2, Nat>
  {List.length(&2, Nat, Fl.flat([xs])) == 1n+List.length(&2, Nat, xs) : Nat} &
  {List.get(&2, Nat, Fl.flat([xs]), List.length(&2, Nat, xs)) == Some{0n} : Maybe<&2, Nat>}

law shell_flat_example:
  {Fl.flat([[4n], Nil{}, [0n, 7n]]) == [5n, 0n, 0n, 1n, 8n, 0n] : List<&2, Nat>}

law shell_unflat_reads:
  for +xss: List<&2, List<&2, Nat>>
  {Fl.unflat(Fl.flat(xss)) == Some{xss} : Maybe<&2, List<&2, List<&2, Nat>>>}

law shell_unflat_exact:
  for +ns: List<&2, Nat>
  for +xss: List<&2, List<&2, Nat>>
  for h: {Fl.unflat(ns) == Some{xss} : Maybe<&2, List<&2, List<&2, Nat>>>}
  {ns == Fl.flat(xss) : List<&2, Nat>}
