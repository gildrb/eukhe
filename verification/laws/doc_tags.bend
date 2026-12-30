import Base
import ../bend/doc_tags.bend as Dt
import ../bend/ffi_doc_tags.bend as FDt
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law tag_names_shown_text:
  for +t: List<&2, Nat>
  for +op: Dt.Op
  {Dt.Shown.tag(Dt.show(t, op)) == t : List<&2, Nat>} & {Dt.from_text(t, Dt.Shown.rows(Dt.show(t, op))) == True{} : Bool}

law tag_rows_cut:
  for +ts: List<&2, Nat>
  for +us: List<&2, Nat>
  for +sel: List<&2, Bool>
  for +tel: List<&2, Bool>
  for +n: Nat
  for +x: Nat
  for h: {List.length(&2, Bool, sel) == List.length(&2, Nat, ts) : Nat}
  {Dt.rows(List.append(&2, Nat, ts, us), List.append(&2, Bool, sel, tel), n) == List.append(&2, Dt.Row, Dt.rows(ts, sel, n), Dt.rows(us, tel, Nat.add(n, List.length(&2, Nat, ts)))) : List<&2, Dt.Row>} & {[Dt.rows([x], [True{}], n), Dt.rows([x], [False{}], n), Dt.rows(Nil{}, sel, n), Dt.rows(ts, Nil{}, n)] == [[Dt.Row{n, x}], Nil{}, Nil{}, Nil{}] : List<&2, List<&2, Dt.Row>>}

law tag_show_reads:
  for +t: List<&2, Nat>
  for +sel: List<&2, Bool>
  for later: List<&2, Nat>
  {Dt.show(t, Dt.Grep{sel, later}) == Dt.show(t, Dt.Read{sel}) : Dt.Shown} & {Dt.show(t, Dt.Read{sel}) == Dt.Shown{t, Dt.rows(t, sel, 1n)} : Dt.Shown}

law tag_line_at:
  for +xs: List<&2, Nat>
  for +x: Nat
  for +ys: List<&2, Nat>
  for +y: Nat
  {Dt.is_line(List.append(&2, Nat, xs, x <> ys), 1n+List.length(&2, Nat, xs), y) == Nat.is_eq(x, y) : Bool}

law tag_line_outside:
  for +t: List<&2, Nat>
  for +n: Nat
  for +x: Nat
  for h: {Nat.is_lt(List.length(&2, Nat, t), n) == True{} : Bool}
  {(Dt.is_line(t, 0n, x), Dt.is_line(t, n, x)) == (False{}, False{}) : Bool & Bool}

law tag_from_text_rows:
  for +t: List<&2, Nat>
  for +rs: List<&2, Dt.Row>
  for +qs: List<&2, Dt.Row>
  for +n: Nat
  for +x: Nat
  {Dt.from_text(t, List.append(&2, Dt.Row, rs, qs)) == Bool.and(Dt.from_text(t, rs), Dt.from_text(t, qs)) : Bool} & {(Dt.from_text(t, Nil{}), Dt.from_text(t, [Dt.Row{n, x}])) == (True{}, Dt.is_line(t, n, x)) : Bool & Bool}

def sp_w_scan(s: Dt.Scan, rest: String) -> String:
  match s:
    case Dt.Part{}:
      Wr.put_nat(0n, rest)
    case Dt.Whole{u}:
      Wr.put_nat(1n, Wr.put_bool(u, rest))

def sp_w_req(ss: List<&2, Dt.Scan>, rest: String) -> String:
  Wr.put_list(~Dt.Scan, ~sp_w_scan, ss, rest)

def sp_w_fate(f: Dt.Fate, rest: String) -> String:
  match f:
    case Dt.Tagged{}:
      Wr.put_nat(0n, rest)
    case Dt.OverLimit{}:
      Wr.put_nat(1n, rest)
    case Dt.NotUtf8{}:
      Wr.put_nat(2n, rest)

def sp_w_reply(ss: List<&2, Dt.Scan>) -> String:
  Wr.put_list(~Dt.Fate, ~sp_w_fate, Dt.fates(ss), "")

def sp_fit_req(ss: List<&2, Dt.Scan>) -> Bool:
  LawsBase.wire_fits(List.length(&2, Dt.Scan, ss))

law grep_tag_fates:
  for +ss: List<&2, Dt.Scan>
  for +tt: List<&2, Dt.Scan>
  {Dt.fates(List.append(&2, Dt.Scan, ss, tt)) == List.append(&2, Dt.Fate, Dt.fates(ss), Dt.fates(tt)) : List<&2, Dt.Fate>} & {[Dt.fates(Nil{}), Dt.fates([Dt.Part{}]), Dt.fates([Dt.Whole{True{}}]), Dt.fates([Dt.Whole{False{}}])] == [Nil{}, [Dt.OverLimit{}], [Dt.Tagged{}], [Dt.NotUtf8{}]] : List<&2, List<&2, Dt.Fate>>}

law tags_entry_answers:
  for +ss: List<&2, Dt.Scan>
  for h: {sp_fit_req(ss) == True{} : Bool}
  {FDt.ffi(sp_w_req(ss, "")) == sp_w_reply(ss) : String}

law tags_entry_reads:
  for +ss: List<&2, Dt.Scan>
  for +rest: String
  for h: {sp_fit_req(ss) == True{} : Bool}
  {FDt.get_req(sp_w_req(ss, rest)) == Wr.Got{ss, rest} : Wr.Dec<List<&2, Dt.Scan>>}

law tags_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FDt.ffi(s)) == False{} : Bool}
  exs r: List<&2, Dt.Scan>
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law tags_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FDt.ffi(s)) == True{} : Bool}
  {FDt.ffi(s) == Wr.err("doc_tags: malformed request") : String}

law tags_entry_example:
  {[FDt.ffi("3,1,T0,1,F"), FDt.ffi("0,"), FDt.ffi("1,2,"), FDt.ffi("1,0,0,")] == ["3,0,1,2,", "0,", Wr.err("doc_tags: malformed request"), Wr.err("doc_tags: malformed request")] : List<&2, String>}
