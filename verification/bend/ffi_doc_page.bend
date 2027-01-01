import Base
import ./wire.bend as W
import ./doc_lines.bend as Dl
import ./doc_rows.bend as M
import ./ffi_doc_rows.bend as F

def total(raw: Bool, +pieces: Nat, ended: Bool) -> Nat:
  match raw:
    case True{}:
      pieces
    case False{}:
      match pieces:
        case 0n:
          0n
        case 1n+p:
          M.count.last(Dl.Line{Bool.pick(Nat, ended, 0n, 1n), None{}}, p)

def answer(+sel: M.Sel, utf8: Bool, over: Bool, pieces: Nat, ended: Bool, done: Bool) -> String:
  match done:
    case True{}:
      +raw = M.Sel.raw(sel)
      +t = total(raw, pieces, ended)
      F.put_view(M.view.fin(t, raw, M.view.sel(sel, t), utf8, over))
    case False{}:
      W.err("doc_page: input left over")

def ending(sel: M.Sel, utf8: Bool, over: Bool, pieces: Nat, r: W.Dec<Bool>) -> String:
  match r:
    case W.Got{ended, s}:
      answer(sel, utf8, over, pieces, ended, W.end(s))
    case W.Bad{}:
      W.err("doc_page: malformed request")

def count(sel: M.Sel, utf8: Bool, over: Bool, r: W.Dec<Nat>) -> String:
  match r:
    case W.Got{pieces, s}:
      ending(sel, utf8, over, pieces, W.get_bool(s))
    case W.Bad{}:
      W.err("doc_page: malformed request")

def size(sel: M.Sel, utf8: Bool, r: W.Dec<Bool>) -> String:
  match r:
    case W.Got{over, s}:
      count(sel, utf8, over, W.get_nat(s))
    case W.Bad{}:
      W.err("doc_page: malformed request")

def encoding(sel: M.Sel, r: W.Dec<Bool>) -> String:
  match r:
    case W.Got{utf8, s}:
      size(sel, utf8, W.get_bool(s))
    case W.Bad{}:
      W.err("doc_page: malformed request")

def selection(r: W.Dec<M.Sel>) -> String:
  match r:
    case W.Got{sel, s}:
      encoding(sel, W.get_bool(s))
    case W.Bad{}:
      W.err("doc_page: malformed request")

def ffi(input: String) -> String:
  selection(F.get_sel(input))
