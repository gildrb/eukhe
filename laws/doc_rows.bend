import Base
import ../bend/doc_lines.bend as Dl
import ../bend/doc_rows.bend as Dr
import ../bend/ffi_doc_rows.bend as Fdr
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def rows.Lens(ls: List<&2, Dl.Line>) -> List<&2, Nat>:
  match ls:
    case Nil{}:
      Nil{}
    case l <> rest:
      match l:
        case Dl.Line{n, en}:
          n <> rows.Lens(rest)

def rows.LensB(xs: List<&2, List<&2, Dl.B>>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      List.length(&2, Dl.B, x) <> rows.LensB(rest)

def rows.Empty(l: Dl.Line) -> Bool:
  match l:
    case Dl.Line{n, en}:
      Nat.is_eq(n, 0n)

def rows.LastEmpty(ls: List<&2, Dl.Line>) -> Bool:
  match ls:
    case Nil{}:
      False{}
    case l <> rest:
      match rest:
        case Nil{}:
          rows.Empty(l)
        case m <> more:
          rows.LastEmpty(m <> more)

def rows.If(-A: Data, b: Bool, x: A, y: A) -> A:
  match b:
    case True{}:
      x
    case False{}:
      y

def rows.Pick(-A: Type, b: Bool, x: A, y: A) -> A:
  match b:
    case True{}:
      x
    case False{}:
      y

def rows.Count(+ls: List<&2, Dl.Line>) -> Nat:
  +n = List.length(&2, Dl.Line, ls)
  rows.If(Nat, Bool.and(Nat.is_le(2n, n), rows.LastEmpty(ls)), Nat.sub(n, 1n), n)

def rows.Pieces(bs: List<&2, Dl.B>) -> List<&2, Dl.Line>:
  Dl.proj.lines(Dl.pieces(Dl.split(bs)))

law rows_lines_are_read_rows:
  for +bs: List<&2, Dl.B>
  {rows.Lens(List.take(&2, Dl.Line, rows.Pieces(bs), rows.Count(rows.Pieces(bs)))) == rows.LensB(Dl.read_rows(bs)) : List<&2, Nat>}

law rows_raw_lines_are_pieces:
  for +bs: List<&2, Dl.B>
  {rows.Lens(rows.Pieces(bs)) == rows.LensB(Dl.splitN(Dl.norm(bs))) : List<&2, Nat>}

def rows.Goes(g: Dr.Gate) -> Bool:
  match g:
    case Dr.Go{}:
      True{}
    case Dr.NotUtf8{}:
      False{}
    case Dr.Binary{}:
      False{}

def rows.IsBinary(g: Dr.Gate) -> Bool:
  match g:
    case Dr.Go{}:
      False{}
    case Dr.NotUtf8{}:
      False{}
    case Dr.Binary{}:
      True{}

law rows_gate_goes_as_required:
  for +raw: Bool
  for +utf8: Bool
  for +utf16: Bool
  for +nul: Bool
  {rows.Goes(Dr.gate(raw, utf8, utf16, nul)) == Bool.or(raw, Bool.and(utf8, Bool.not(nul))) : Bool}

law rows_gate_names_the_refusal:
  for +raw: Bool
  for +utf8: Bool
  for +utf16: Bool
  for +nul: Bool
  for refused: {rows.Goes(Dr.gate(raw, utf8, utf16, nul)) == False{} : Bool}
  {rows.IsBinary(Dr.gate(raw, utf8, utf16, nul)) == Bool.and(nul, Bool.not(Bool.and(utf16, Bool.not(utf8)))) : Bool}

def rows.Span(+f: Nat, +l: Nat) -> List<&2, Dr.Span>:
  rows.If(List<&2, Dr.Span>, Nat.is_le(f, l), [Dr.Span{f, l, False{}}], Nil{})

def rows.Window.first(+raw: Bool, +f: Nat) -> Nat:
  rows.If(Nat, Bool.and(Bool.not(raw), Nat.is_lt(1n, f)), Nat.sub(f, 1n), f)

def rows.Window.ends(raw: Bool, +sf: Nat, +want: Nat, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match raw:
    case True{}:
      (rows.Span(sf, want), Nil{})
    case False{}:
      +sl = Nat.min(Nat.add(want, 3n), t)
      (rows.Span(sf, sl), rows.If(List<&2, Dr.Note>, Nat.is_lt(sl, t), [Dr.Remain{Nat.sub(t, sl), Nat.add(sl, 1n)}], Nil{}))

def rows.Window.in(+raw: Bool, +f: Nat, m: Maybe<&2, Nat>, +st: Nat, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match m:
    case None{}:
      (rows.Span(rows.Window.first(raw, f), t), Nil{})
    case Some{+en}:
      rows.Window.ends(raw, rows.Window.first(raw, f), Nat.min(Nat.add(f, Nat.sub(en, st)), t), t)

def rows.Window(+raw: Bool, +st: Nat, +m: Maybe<&2, Nat>, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  +f = Nat.max(st, 1n)
  rows.Pick(List<&2, Dr.Span> & List<&2, Dr.Note>, Nat.is_lt(t, f), (Nil{}, [Dr.Beyond{f}]), rows.Window.in(raw, f, m, st, t))

def rows.Ranges.step(+raw: Bool, +prev: Maybe<&2, Nat>, +st: Nat, +m: Maybe<&2, Nat>, +t: Nat, r: List<&2, Dr.Span> & List<&2, Dr.Note>) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match r:
    case (+sp, +ns):
      +en = Maybe.default(&2, Nat, m, t)
      +last = Nat.min(en, t)
      +gap = Bool.and(Maybe.is_some(&2, Nat, prev), Bool.or(raw, Bool.not(Nat.is_eq(Nat.add(Maybe.default(&2, Nat, prev, 0n), 1n), st))))
      rows.Pick(List<&2, Dr.Span> & List<&2, Dr.Note>, Nat.is_lt(t, st), (sp, Dr.RangeBeyond{st, m} <> ns), (Dr.Span{st, last, gap} <> sp, ns))

def rows.Ranges.end(+st: Nat, m: Maybe<&2, Nat>, +t: Nat) -> Maybe<&2, Nat>:
  rows.If(Maybe<&2, Nat>, Nat.is_lt(t, st), None{}, Some{Nat.min(Maybe.default(&2, Nat, m, t), t)})

def rows.Ranges(xs: List<&2, Dr.Range>, +raw: Bool, +prev: Maybe<&2, Nat>, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match xs:
    case Nil{}:
      (Nil{}, Nil{})
    case x <> rest:
      match x:
        case Dr.Range{+st, +m}:
          rows.Ranges.step(raw, prev, st, m, t, rows.Ranges(rest, raw, Maybe.or(&2, Nat, rows.Ranges.end(st, m, t), prev), t))

def rows.Window.of(+raw: Bool, x: Dr.Range, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match x:
    case Dr.Range{st, m}:
      rows.Window(raw, st, m, t)

def rows.Shown(s: Dr.Sel, +t: Nat) -> List<&2, Dr.Span> & List<&2, Dr.Note>:
  match s:
    case Dr.Whole{}:
      rows.Window(False{}, 1n, None{}, t)
    case Dr.Raw{}:
      (rows.Span(1n, t), Nil{})
    case Dr.Lines{xs, raw}:
      match xs:
        case Nil{}:
          rows.Window(raw, 1n, None{}, t)
        case x <> rest:
          match rest:
            case Nil{}:
              rows.Window.of(raw, x, t)
            case y <> more:
              rows.Ranges(x <> y <> more, raw, None{}, t)

def rows.Raw(s: Dr.Sel) -> Bool:
  match s:
    case Dr.Whole{}:
      False{}
    case Dr.Raw{}:
      True{}
    case Dr.Lines{xs, raw}:
      raw

def rows.View.fin(+t: Nat, raw: Bool, utf8: Bool, +over: Bool, r: List<&2, Dr.Span> & List<&2, Dr.Note>) -> Dr.View:
  match r:
    case (sp, +ns):
      Dr.View{t, raw, sp, rows.If(List<&2, Dr.Note>, over, List.append(&2, Dr.Note, ns, [Dr.TooBig{}]), ns), Bool.and(Bool.not(over), utf8)}

def rows.View(+s: Dr.Sel, utf8: Bool, over: Bool, +ls: List<&2, Dl.Line>) -> Dr.View:
  +raw = rows.Raw(s)
  +t = rows.If(Nat, raw, List.length(&2, Dl.Line, ls), rows.Count(ls))
  rows.View.fin(t, raw, utf8, over, rows.Shown(s, t))

law rows_view_shows:
  for +s: Dr.Sel
  for +utf8: Bool
  for +over: Bool
  for b: Bool
  for +ls: List<&2, Dl.Line>
  {Dr.view(s, utf8, over, Dl.Proj{b, ls}) == rows.View(s, utf8, over, ls) : Dr.View}

law rows_view_example:
  for b: Bool
  {[Dr.view(Dr.Lines{[Dr.Range{4n, Some{5n}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]}), Dr.view(Dr.Lines{[Dr.Range{12n, None{}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]}), Dr.view(Dr.Lines{[Dr.Range{2n, Some{3n}}, Dr.Range{5n, None{}}, Dr.Range{20n, Some{30n}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]})] == [Dr.View{9n, False{}, [Dr.Span{3n, 8n, False{}}], [Dr.Remain{1n, 9n}], True{}}, Dr.View{1n, False{}, Nil{}, [Dr.Beyond{12n}], True{}}, Dr.View{9n, False{}, [Dr.Span{2n, 3n, False{}}, Dr.Span{5n, 9n, True{}}], [Dr.RangeBeyond{20n, Some{30n}}], True{}}] : List<&2, Dr.View>}

def rows.Marked(raw: Bool, prev: Maybe<&2, Nat>, s: Nat) -> Bool:
  match prev:
    case None{}:
      False{}
    case Some{pe}:
      Bool.or(raw, Bool.not(Nat.is_eq(Nat.add(pe, 1n), s)))

def rows.Same(a: Bool, b: Bool) -> Bool:
  match a:
    case True{}:
      b
    case False{}:
      Bool.not(b)

def rows.Marks(sps: List<&2, Dr.Span>, +raw: Bool, prev: Maybe<&2, Nat>) -> Bool:
  match sps:
    case Nil{}:
      True{}
    case x <> rest:
      match x:
        case Dr.Span{s, e, g}:
          Bool.and(rows.Same(g, rows.Marked(raw, prev, s)), rows.Marks(rest, raw, Some{e}))

def rows.Spans(v: Dr.View) -> List<&2, Dr.Span>:
  match v:
    case Dr.View{t, raw, sp, ns, tag}:
      sp

law rows_gap_marks_every_jump:
  for +s: Dr.Sel
  for +utf8: Bool
  for +over: Bool
  for +p: Dl.Proj
  {rows.Marks(rows.Spans(Dr.view(s, utf8, over, p)), rows.Raw(s), None{}) == True{} : Bool}

law rows_gap_example:
  for b: Bool
  {[rows.Spans(Dr.view(Dr.Lines{[Dr.Range{5n, Some{6n}}, Dr.Range{1n, Some{2n}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]})), rows.Spans(Dr.view(Dr.Lines{[Dr.Range{1n, Some{5n}}, Dr.Range{3n, Some{6n}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]})), rows.Spans(Dr.view(Dr.Lines{[Dr.Range{1n, Some{2n}}, Dr.Range{3n, Some{4n}}], False{}}, True{}, False{}, Dl.Proj{b, [Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{1n, Some{Dl.Lf{}}}, Dl.Line{0n, None{}}]}))] == [[Dr.Span{5n, 6n, False{}}, Dr.Span{1n, 2n, True{}}], [Dr.Span{1n, 5n, False{}}, Dr.Span{3n, 6n, True{}}], [Dr.Span{1n, 2n, False{}}, Dr.Span{3n, 4n, False{}}]] : List<&2, List<&2, Dr.Span>>}

def rows.spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def rows.spell_range(r: Dr.Range, rest: String) -> String:
  match r:
    case Dr.Range{st, m}:
      Wr.put_nat(st, rows.spell_mnat(m, rest))

def rows.spell_sel(s: Dr.Sel, rest: String) -> String:
  match s:
    case Dr.Whole{}:
      Wr.put_nat(0n, rest)
    case Dr.Raw{}:
      Wr.put_nat(1n, rest)
    case Dr.Lines{xs, raw}:
      Wr.put_nat(2n, Wr.put_list(~Dr.Range, ~rows.spell_range, xs, Wr.put_bool(raw, rest)))

def rows.spell_span(x: Dr.Span, rest: String) -> String:
  match x:
    case Dr.Span{s, e, g}:
      Wr.put_nat(s, Wr.put_nat(e, Wr.put_bool(g, rest)))

def rows.spell_note(n: Dr.Note, rest: String) -> String:
  match n:
    case Dr.Beyond{l}:
      Wr.put_nat(0n, Wr.put_nat(l, rest))
    case Dr.Remain{c, x}:
      Wr.put_nat(1n, Wr.put_nat(c, Wr.put_nat(x, rest)))
    case Dr.RangeBeyond{s, m}:
      Wr.put_nat(2n, Wr.put_nat(s, rows.spell_mnat(m, rest)))
    case Dr.TooBig{}:
      Wr.put_nat(3n, rest)

def rows.spell_view(v: Dr.View) -> String:
  match v:
    case Dr.View{t, raw, sp, ns, tag}:
      Wr.put_nat(t, Wr.put_bool(raw, Wr.put_list(~Dr.Span, ~rows.spell_span, sp, Wr.put_list(~Dr.Note, ~rows.spell_note, ns, Wr.put_bool(tag, "")))))

def rows.spell_gate(g: Dr.Gate) -> String:
  match g:
    case Dr.Go{}:
      Wr.put_nat(0n, "")
    case Dr.NotUtf8{}:
      Wr.put_nat(1n, "")
    case Dr.Binary{}:
      Wr.put_nat(2n, "")

type rows.Req is Data:
  rows.GateReq{raw: Bool, utf8: Bool, utf16: Bool, nul: Bool}
  rows.ViewReq{sel: Dr.Sel, utf8: Bool, over: Bool, p: Dl.Proj}

def rows.spell_req(r: rows.Req) -> String:
  match r:
    case rows.GateReq{raw, u8, u16, nul}:
      Wr.put_nat(0n, Wr.put_bool(raw, Wr.put_bool(u8, Wr.put_bool(u16, Wr.put_bool(nul, "")))))
    case rows.ViewReq{sel, u8, over, p}:
      Wr.put_nat(1n, rows.spell_sel(sel, Wr.put_bool(u8, Wr.put_bool(over, LawsBase.proj_spell(p, "")))))

def rows.answer(r: rows.Req) -> String:
  match r:
    case rows.GateReq{raw, u8, u16, nul}:
      rows.spell_gate(Dr.gate(raw, u8, u16, nul))
    case rows.ViewReq{sel, u8, over, p}:
      rows.spell_view(Dr.view(sel, u8, over, p))

def rows.RangesFit(xs: List<&2, Dr.Range>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      match x:
        case Dr.Range{+st, m}:
          Bool.and(Bool.and(LawsBase.wire_fits(st), LawsBase.wire_mfits(m)), rows.RangesFit(rest))

def rows.SelFits(s: Dr.Sel) -> Bool:
  match s:
    case Dr.Whole{}:
      True{}
    case Dr.Raw{}:
      True{}
    case Dr.Lines{+xs, raw}:
      Bool.and(LawsBase.wire_fits(List.length(&2, Dr.Range, xs)), rows.RangesFit(xs))

def rows.ReqFits(r: rows.Req) -> Bool:
  match r:
    case rows.GateReq{raw, u8, u16, nul}:
      True{}
    case rows.ViewReq{sel, u8, over, p}:
      Bool.and(rows.SelFits(sel), LawsBase.proj_fits(p))

law rows_entry_answers:
  for +r: rows.Req
  for h: {rows.ReqFits(r) == True{} : Bool}
  {Fdr.ffi(rows.spell_req(r)) == rows.answer(r) : String}

law rows_entry_exact:
  for +s: String
  for h: {LawsBase.wire_opens_err(Fdr.ffi(s)) == False{} : Bool}
  exs r: rows.Req
  {s == rows.spell_req(r) : String} & {rows.ReqFits(r) == True{} : Bool}

def rows.spell_req_then(r: rows.Req, rest: String) -> String:
  match r:
    case rows.GateReq{raw, u8, u16, nul}:
      Wr.put_nat(0n, Wr.put_bool(raw, Wr.put_bool(u8, Wr.put_bool(u16, Wr.put_bool(nul, rest)))))
    case rows.ViewReq{sel, u8, over, p}:
      Wr.put_nat(1n, rows.spell_sel(sel, Wr.put_bool(u8, Wr.put_bool(over, LawsBase.proj_spell(p, rest)))))

law rows_entry_left_over_spelled:
  for +r: rows.Req
  for h: {rows.ReqFits(r) == True{} : Bool}
  for +c: Char
  for +t: String
  {Fdr.ffi(rows.spell_req_then(r, SCon{c, t})) == Wr.err("doc_rows: input left over") : String}

law rows_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(Fdr.ffi(s), Wr.err("doc_rows: malformed request")) == False{} : Bool}
  exs r: rows.Req
  exs rest: String
  {(s, rows.ReqFits(r)) == (rows.spell_req_then(r, rest), True{}) : String & Bool}

law rows_entry_errors_example_spec:
  {[Fdr.ffi("9,"), Fdr.ffi("0,FFTFx"), Fdr.ffi("1,0,TFF3,1,1,0,1,1,0,0,0,x")] == [Wr.err("doc_rows: malformed request"), Wr.err("doc_rows: input left over"), Wr.err("doc_rows: input left over")] : List<&2, String>}

law rows_entry_example:
  {[Fdr.ffi("0,FFTF"), Fdr.ffi("1,0,TFF3,1,1,0,1,1,0,0,0,"), Fdr.ffi("1,2,1,4,1,5,FTFF3,1,1,0,1,1,0,0,0,"), Fdr.ffi("1,0,TTF1,0,0,"), Fdr.ffi("9,")] == ["1,", "2,F1,1,2,F0,T", "2,F0,1,0,4,T", "1,F1,1,1,F1,3,F", Wr.err("doc_rows: malformed request")] : List<&2, String>}

law rows_req_fits_example:
  {[rows.ReqFits(rows.GateReq{False{}, True{}, False{}, False{}}), rows.ReqFits(rows.ViewReq{Dr.Lines{[Dr.Range{4n, Some{5n}}], False{}}, True{}, False{}, Dl.Proj{False{}, [Dl.Line{1n, None{}}]}})] == [True{}, True{}] : List<&2, Bool>}

def rows.spell_req_on(r: rows.Req, rest: String) -> String:
  match r:
    case rows.GateReq{raw, u8, u16, nul}:
      Wr.put_nat(0n, Wr.put_bool(raw, Wr.put_bool(u8, Wr.put_bool(u16, Wr.put_bool(nul, rest)))))
    case rows.ViewReq{sel, u8, over, p}:
      Wr.put_nat(1n, rows.spell_sel(sel, Wr.put_bool(u8, Wr.put_bool(over, LawsBase.proj_spell(p, rest)))))

type rows.LeftOver is Data:
  rows.LeftOver{req: rows.Req, head: Char, tail: String}

def rows.left_req(w: rows.LeftOver) -> rows.Req:
  match w:
    case rows.LeftOver{q, h, t}:
      q

def rows.spell_left_over(w: rows.LeftOver) -> String:
  match w:
    case rows.LeftOver{q, h, t}:
      rows.spell_req_on(q, SCon{h, t})

law rows_entry_left_over:
  for +r: rows.Req
  for +h: Char
  for +t: String
  for fit: {rows.ReqFits(r) == True{} : Bool}
  {Fdr.ffi(rows.spell_req_on(r, SCon{h, t})) == Wr.err("doc_rows: input left over") : String}

law rows_entry_left_over_exact:
  for +s: String
  for e: {Fdr.ffi(s) == Wr.err("doc_rows: input left over") : String}
  exs w: rows.LeftOver
  {s == rows.spell_left_over(w) : String} & {rows.ReqFits(rows.left_req(w)) == True{} : Bool}

law rows_entry_errors:
  for +s: String
  for e: {LawsBase.wire_opens_err(Fdr.ffi(s)) == True{} : Bool}
  {Bool.or(LawsBase.text_same(Fdr.ffi(s), Wr.err("doc_rows: malformed request")), LawsBase.text_same(Fdr.ffi(s), Wr.err("doc_rows: input left over"))) == True{} : Bool}

law rows_entry_errors_example:
  {[Fdr.ffi("0,FFTFx"), Fdr.ffi("1,0,TFF0,x"), Fdr.ffi("0,FFT"), Fdr.ffi("1,3,TFF0,")] == [Wr.err("doc_rows: input left over"), Wr.err("doc_rows: input left over"), Wr.err("doc_rows: malformed request"), Wr.err("doc_rows: malformed request")] : List<&2, String>}
