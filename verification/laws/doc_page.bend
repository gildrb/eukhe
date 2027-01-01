import Base
import ../bend/doc_lines.bend as Dl
import ../bend/doc_rows.bend as Dr
import ../bend/ffi_doc_page.bend as Fdp
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./doc_rows.bend as DocRows

def page.spell_req(s: Dr.Sel, utf8: Bool, over: Bool, +ls: List<&2, Dl.Line>) -> String:
  +pieces = List.length(&2, Dl.Line, ls)
  ended = Bool.and(Nat.is_le(2n, pieces), DocRows.rows.LastEmpty(ls))
  DocRows.rows.spell_sel(s, Wr.put_bool(utf8, Wr.put_bool(over, Wr.put_nat(pieces, Wr.put_bool(ended, "")))))

law doc_page_entry_refines:
  for +s: Dr.Sel
  for +utf8: Bool
  for +over: Bool
  for +ls: List<&2, Dl.Line>
  for hs: {DocRows.rows.SelFits(s) == True{} : Bool}
  for hn: {LawsBase.wire_fits(List.length(&2, Dl.Line, ls)) == True{} : Bool}
  {Fdp.ffi(page.spell_req(s, utf8, over, ls)) == DocRows.rows.spell_view(DocRows.rows.View(s, utf8, over, ls)) : String}
