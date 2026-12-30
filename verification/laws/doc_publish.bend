import Base
import ../bend/doc_publish.bend as Dp
import ../bend/ffi_doc_publish.bend as FDp
import ../bend/wire.bend as Wr
import ../spec/harness/doc_publish.bend as S
import ./base.bend as LawsBase

type At is Data:
  Going{base: Nat, with: Nat}
  Ended{run: S.Run}

def sp_next(p: Dp.Step, +b: Nat, +c: Nat, d: Maybe<&2, Nat>, r: Maybe<&2, Nat>) -> At:
  match p:
    case Dp.Place{}:
      Ended{S.Wrote{d, b, c}}
    case Dp.Rebase{}:
      match d:
        case None{}:
          Ended{S.Refused{}}
        case Some{v}:
          match r:
            case None{}:
              Ended{S.Refused{}}
            case Some{x}:
              Going{v, x}
    case Dp.Refuse{}:
      Ended{S.Refused{}}

def sp_run(ls: List<&2, S.Reread>, +n: Nat, a: At) -> S.Run:
  match ls:
    case Nil{}:
      match a:
        case Going{b, c}:
          S.Refused{}
        case Ended{r}:
          r
    case l <> rest:
      match l:
        case S.Reread{+d, r}:
          match a:
            case Going{+b, +c}:
              sp_run(rest, 1n+n, sp_next(Dp.step(n, S.seen(b, d)), b, c, d, r))
            case Ended{e}:
              e

def sp_tag(s: Dp.Seen) -> Nat:
  match s:
    case Dp.Same{}:
      0n
    case Dp.Gone{}:
      1n
    case Dp.Moved{}:
      2n

def sp_w_req(+n: Nat, s: Dp.Seen, rest: String) -> String:
  Wr.put_nat(n, Wr.put_nat(sp_tag(s), rest))

def sp_w_reply(p: Dp.Step) -> String:
  match p:
    case Dp.Place{}:
      Wr.put_nat(0n, "")
    case Dp.Rebase{}:
      Wr.put_nat(1n, "")
    case Dp.Refuse{}:
      Wr.put_nat(2n, "")

law doc_publish_never_overwrites_unread:
  for ls: List<&2, S.Reread>
  for +n: Nat
  for +b: Nat
  for +c: Nat
  {S.safe(sp_run(ls, n, Going{b, c})) == True{} : Bool}

law doc_publish_places_over_base:
  for +n: Nat
  for +b: Nat
  for +c: Nat
  for r: Maybe<&2, Nat>
  for ls: List<&2, S.Reread>
  {sp_run(S.Reread{Some{b}, r} <> ls, n, Going{b, c}) == S.Wrote{Some{b}, b, c} : S.Run}

law doc_publish_rebases_onto_other_bytes:
  for +n: Nat
  for +b: Nat
  for +c: Nat
  for +v: Nat
  for +x: Nat
  for ls: List<&2, S.Reread>
  for left: {Nat.is_lt(n, S.bound()) == True{} : Bool}
  for other: {Nat.is_eq(v, b) == False{} : Bool}
  {sp_run(S.Reread{Some{v}, Some{x}} <> ls, n, Going{b, c}) == sp_run(ls, 1n+n, Going{v, x}) : S.Run}

law doc_publish_rebases_bounded:
  for +n: Nat
  for +b: Nat
  for +c: Nat
  for +v: Nat
  for r: Maybe<&2, Nat>
  for ls: List<&2, S.Reread>
  for spent: {Nat.is_lt(n, S.bound()) == False{} : Bool}
  for other: {Nat.is_eq(v, b) == False{} : Bool}
  {sp_run(S.Reread{Some{v}, r} <> ls, n, Going{b, c}) == S.Refused{} : S.Run}

law doc_publish_refuses_gone:
  for +n: Nat
  for +b: Nat
  for +c: Nat
  for r: Maybe<&2, Nat>
  for ls: List<&2, S.Reread>
  {sp_run(S.Reread{None{}, r} <> ls, n, Going{b, c}) == S.Refused{} : S.Run}

law doc_publish_entry_is_spec:
  for +n: Nat
  for +s: Dp.Seen
  for h: {LawsBase.wire_fits(n) == True{} : Bool}
  {FDp.ffi(sp_w_req(n, s, "")) == sp_w_reply(S.step(n, s)) : String}

law doc_publish_entry_reads:
  for +n: Nat
  for +s: Dp.Seen
  for +rest: String
  for h: {LawsBase.wire_fits(n) == True{} : Bool}
  {FDp.get_req(sp_w_req(n, s, rest)) == Wr.Got{FDp.Req{n, s}, rest} : Wr.Dec<FDp.Req>}

law doc_publish_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FDp.ffi(s)) == False{} : Bool}
  exs n: Nat
  exs seen: Dp.Seen
  {s == sp_w_req(n, seen, "") : String} & {LawsBase.wire_fits(n) == True{} : Bool}

law doc_publish_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FDp.ffi(s)) == True{} : Bool}
  {FDp.ffi(s) == Wr.err("doc_publish: malformed request") : String}

law doc_publish_entry_example:
  {[FDp.ffi("0,0,"), FDp.ffi("0,1,"), FDp.ffi("0,2,"), FDp.ffi("2,2,"), FDp.ffi("3,2,"), FDp.ffi("7,0,")] == ["0,", "2,", "1,", "1,", "2,", "0,"] : List<&2, String>} &
  {[FDp.ffi("0,3,"), FDp.ffi("1,"), FDp.ffi("01,0,"), FDp.ffi("0,0,x")] == [Wr.err("doc_publish: malformed request"), Wr.err("doc_publish: malformed request"), Wr.err("doc_publish: malformed request"), Wr.err("doc_publish: malformed request")] : List<&2, String>}
