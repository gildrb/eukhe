import Base
import ../../bend/doc_lines.bend as Dl
import ../../bend/doc_rows.bend as Dr
import ../../bend/ffi_doc_page.bend as Fdp
import ../../bend/ffi_doc_rows.bend as Fdr
import ../../bend/wire.bend as Wr
import ../../laws/doc_page.bend as DocPage
import ../../laws/doc_rows.bend as DocRows
import ../../laws/wire.bend as Wire
import ../doc_rows/rows_entry_answers.bend as Rea
import ../doc_rows/rows_view_shows.bend as Rvs

def page.total(+raw: Bool, +n: Nat, +ended: Bool) -> {Fdp.total(raw, n, ended) == DocRows.rows.If(Nat, raw, n, DocRows.rows.If(Nat, ended, Nat.sub(n, 1n), n)) : Nat}:
  match raw:
    case True{}:
      {==}
    case False{}:
      match n ended:
        case 0n True{}:
          {==}
        case 0n False{}:
          {==}
        case 1n True{}:
          {==}
        case 2n+p True{}:
          {==}
        case 1n+p False{}:
          {==}

def page.view(+s: Dr.Sel, +utf8: Bool, +over: Bool, +ls: List<&2, Dl.Line>) -> {Fdp.answer(s, utf8, over, List.length(&2, Dl.Line, ls), Bool.and(Nat.is_le(2n, List.length(&2, Dl.Line, ls)), DocRows.rows.LastEmpty(ls)), True{}) == DocRows.rows.spell_view(DocRows.rows.View(s, utf8, over, ls)) : String}:
  +n = List.length(&2, Dl.Line, ls)
  +ended = Bool.and(Nat.is_le(2n, n), DocRows.rows.LastEmpty(ls))
  +raw = DocRows.rows.Raw(s)
  +t = DocRows.rows.If(Nat, raw, n, DocRows.rows.Count(ls))
  +ans = DocRows.rows.spell_view(DocRows.rows.View(s, utf8, over, ls))
  %Equal.sym(Bool, Dr.Sel.raw(s), raw, Rvs.rvs.raw(s)) : {Fdr.put_view(Dr.view.fin(Fdp.total(_, n, ended), _, Dr.view.sel(s, Fdp.total(_, n, ended)), utf8, over)) == ans : String}
  %Equal.sym(Nat, Fdp.total(raw, n, ended), t, page.total(raw, n, ended)) : {Fdr.put_view(Dr.view.fin(_, raw, Dr.view.sel(s, _), utf8, over)) == ans : String}
  %Equal.sym(Dr.View, Dr.view.fin(t, raw, Dr.view.sel(s, t), utf8, over), DocRows.rows.View(s, utf8, over, ls), Rvs.rvs.fin_sel(s, t, raw, utf8, over)) : {Fdr.put_view(_) == ans : String}
  Rea.rea_view(DocRows.rows.View(s, utf8, over, ls))

def DocPage.doc_page_entry_refines(s, utf8, over, ls, hs, hn):
  +n = List.length(&2, Dl.Line, ls)
  +ended = Bool.and(Nat.is_le(2n, n), DocRows.rows.LastEmpty(ls))
  +s4 = Wr.put_bool(ended, "")
  +s3 = Wr.put_nat(n, s4)
  +s2 = Wr.put_bool(over, s3)
  +s1 = Wr.put_bool(utf8, s2)
  +ans = DocRows.rows.spell_view(DocRows.rows.View(s, utf8, over, ls))
  %Equal.sym(Wr.Dec<Dr.Sel>, Fdr.get_sel(DocRows.rows.spell_sel(s, s1)), Wr.Got{s, s1}, Rea.rea_sel_rt(s, s1, hs)) : {Fdp.selection(_) == ans : String}
  %Equal.sym(Wr.Dec<Bool>, Wr.get_bool(s1), Wr.Got{utf8, s2}, Wire.wire_bool_round_trip(utf8, s2)) : {Fdp.encoding(s, _) == ans : String}
  %Equal.sym(Wr.Dec<Bool>, Wr.get_bool(s2), Wr.Got{over, s3}, Wire.wire_bool_round_trip(over, s3)) : {Fdp.size(s, utf8, _) == ans : String}
  %Equal.sym(Wr.Dec<Nat>, Wr.get_nat(s3), Wr.Got{n, s4}, Wire.wire_nat_round_trip(n, s4, hn)) : {Fdp.count(s, utf8, over, _) == ans : String}
  %Equal.sym(Wr.Dec<Bool>, Wr.get_bool(s4), Wr.Got{ended, ""}, Wire.wire_bool_round_trip(ended, "")) : {Fdp.ending(s, utf8, over, n, _) == ans : String}
  page.view(s, utf8, over, ls)
