import Base
import ../bend/ffi_gateway_width.bend as FGw
import ../bend/gateway_width.bend as Gw
import ../bend/wire.bend as Wr
import ../bend/wire_flat.bend as Fl
import ./base.bend as LawsBase

law table_aligned:
  for +pre: List<&2, List<&2, List<&2, Nat>>>
  for +row: List<&2, List<&2, Nat>>
  for +post: List<&2, List<&2, List<&2, Nat>>>
  {Gw.line(Nat.sub(Gw.cols(List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post)), 1n), Gw.Display{}, List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post), row, 0n) == List.append(&2, Nat, Gw.widths(Nat.sub(Gw.cols(List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post)), 1n), Gw.Display{}, List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post), 0n), [Gw.get.w(row, Gw.Display{}, Nat.sub(Gw.cols(List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post)), 1n))]) : List<&2, Nat>}

law ascii_unchanged:
  for +rows: List<&2, List<&2, List<&2, Nat>>>
  for +ones: Gw.Ones.rows(rows)
  {Gw.table(Gw.Display{}, rows) == Gw.table(Gw.Chars{}, rows) : List<&2, List<&2, Nat>>}

law gateway_width_ffi_request_round_trip:
  for +rows: List<&2, List<&2, Nat>>
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(rows))), LawsBase.wire_nats_fit(Fl.flat(rows))) == True{} : Bool}
  {FGw.get_req(FGw.put_req(rows, rest)) == Wr.Got{rows, rest} : Wr.Dec<List<&2, List<&2, Nat>>>}

law gateway_width_ffi_answers:
  for +rows: List<&2, List<&2, Nat>>
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(rows))), LawsBase.wire_nats_fit(Fl.flat(rows))) == True{} : Bool}
  {FGw.ffi(FGw.put_req(rows, "")) == FGw.put_lay(Gw.layout(FGw.table(rows)), "") : String}

law gateway_width_ffi_rejects_malformed:
  for +s: String
  for bad: {FGw.get_req(s) == Wr.Bad{} : Wr.Dec<List<&2, List<&2, Nat>>>}
  {LawsBase.wire_opens_err(FGw.ffi(s)) == True{} : Bool}

law gateway_width_ffi_rejects_left_over:
  for +s: String
  for +q: List<&2, List<&2, Nat>>
  for +r: String
  for got: {FGw.get_req(s) == Wr.Got{q, r} : Wr.Dec<List<&2, List<&2, Nat>>>}
  for more: {String.is_empty(r) == False{} : Bool}
  {LawsBase.wire_opens_err(FGw.ffi(s)) == True{} : Bool}

def gw_flat_one(xs: List<&2, Nat>, rest: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      0n <> rest
    case x <> t:
      {1n+x : Nat} <> gw_flat_one(t, rest)

def gw_flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> t:
      gw_flat_one(xs, gw_flat(t))

def gw_spell_req(rows: List<&2, List<&2, Nat>>, rest: String) -> String:
  LawsBase.wire_spell_nats(gw_flat(rows), rest)

def gw_req_fits(rows: List<&2, List<&2, Nat>>) -> Bool:
  +ns = gw_flat(rows)
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ns)), LawsBase.wire_nats_fit(ns))

def gw_cells(ws: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  match ws:
    case Nil{}:
      Nil{}
    case w <> rest:
      [w] <> gw_cells(rest)

def gw_table(rows: List<&2, List<&2, Nat>>) -> List<&2, List<&2, List<&2, Nat>>>:
  match rows:
    case Nil{}:
      Nil{}
    case r <> rest:
      gw_cells(r) <> gw_table(rest)

def gw_spell_lay(l: Gw.Lay) -> String:
  match l:
    case Gw.Lay{w, p}:
      LawsBase.wire_spell_nats(w, LawsBase.wire_spell_nats(gw_flat(p), ""))

def gw_spell_answer(rows: List<&2, List<&2, Nat>>) -> String:
  gw_spell_lay(Gw.layout(gw_table(rows)))

law gateway_width_ffi_answers_spelled:
  for +rows: List<&2, List<&2, Nat>>
  for fits: {gw_req_fits(rows) == True{} : Bool}
  {FGw.ffi(gw_spell_req(rows, "")) == gw_spell_answer(rows) : String}

law gateway_width_ffi_left_over_spelled:
  for +rows: List<&2, List<&2, Nat>>
  for fits: {gw_req_fits(rows) == True{} : Bool}
  for +c: Char
  for +t: String
  {FGw.ffi(gw_spell_req(rows, SCon{c, t})) == Wr.err("gateway_width: input left over") : String}

law gateway_width_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FGw.ffi(s)) == False{} : Bool}
  exs rows: List<&2, List<&2, Nat>>
  {(s, (gw_req_fits(rows), FGw.ffi(s))) == (gw_spell_req(rows, ""), (True{}, gw_spell_answer(rows))) : String & (Bool & String)}

law gateway_width_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FGw.ffi(s), Wr.err("gateway_width: malformed request")) == False{} : Bool}
  exs rows: List<&2, List<&2, Nat>>
  exs rest: String
  {(s, gw_req_fits(rows)) == (gw_spell_req(rows, rest), True{}) : String & Bool}

law gateway_width_ffi_tags_example:
  {[FGw.ffi("5,2,3,0,4,0,"), FGw.ffi("0,"), FGw.ffi("2,6,0,"), FGw.ffi("5,2,0,3,5,0,"), FGw.ffi("5,1,1,0,1,0,"), FGw.ffi("1,5,"), FGw.ffi("2,1,"), FGw.ffi("0,x")] == ["2,3,2,4,3,0,1,0,", "0,0,", "1,5,1,0,", "2,2,4,4,2,0,1,0,", "2,0,0,4,1,0,1,0,", Wr.err("gateway_width: malformed request"), Wr.err("gateway_width: malformed request"), Wr.err("gateway_width: input left over")] : List<&2, String>}

law layout_cell_fits:
  for +rows: List<&2, List<&2, Nat>>
  for +j: Nat
  for +r: List<&2, Nat>
  for +i: Nat
  for +c: Nat
  for row: {List.get(&2, List<&2, Nat>, rows, j) == Some{r} : Maybe<&2, List<&2, Nat>>}
  for cell: {List.get(&2, Nat, r, i) == Some{c} : Maybe<&2, Nat>}
  exs w: Nat
  {(List.get(&2, Nat, Gw.Lay.widths(Gw.layout(gw_table(rows))), i), Nat.is_le(c, w)) == (Some{w}, True{}) : Maybe<&2, Nat> & Bool}

law layout_column_reached:
  for +rows: List<&2, List<&2, Nat>>
  for +i: Nat
  for +w: Nat
  for col: {List.get(&2, Nat, Gw.Lay.widths(Gw.layout(gw_table(rows))), i) == Some{w} : Maybe<&2, Nat>}
  exs j: Nat
  exs r: List<&2, Nat>
  {(List.get(&2, List<&2, Nat>, rows, j), List.get(&2, Nat, r, i)) == (Some{r}, Some{w}) : Maybe<&2, List<&2, Nat>> & Maybe<&2, Nat>}

law layout_pad_rows:
  for +rows: List<&2, List<&2, Nat>>
  {List.length(&2, List<&2, Nat>, Gw.Lay.pads(Gw.layout(gw_table(rows)))) == List.length(&2, List<&2, Nat>, rows) : Nat}

law layout_pads_but_last:
  for +rows: List<&2, List<&2, Nat>>
  for +j: Nat
  for +ps: List<&2, Nat>
  for got: {List.get(&2, List<&2, Nat>, Gw.Lay.pads(Gw.layout(gw_table(rows))), j) == Some{ps} : Maybe<&2, List<&2, Nat>>}
  {List.length(&2, Nat, ps) == Nat.sub(List.length(&2, Nat, Gw.Lay.widths(Gw.layout(gw_table(rows)))), 1n) : Nat}

law layout_pad_fills:
  for +rows: List<&2, List<&2, Nat>>
  for +j: Nat
  for +r: List<&2, Nat>
  for +ps: List<&2, Nat>
  for +i: Nat
  for +p: Nat
  for row: {List.get(&2, List<&2, Nat>, rows, j) == Some{r} : Maybe<&2, List<&2, Nat>>}
  for pads: {List.get(&2, List<&2, Nat>, Gw.Lay.pads(Gw.layout(gw_table(rows))), j) == Some{ps} : Maybe<&2, List<&2, Nat>>}
  for pad: {List.get(&2, Nat, ps, i) == Some{p} : Maybe<&2, Nat>}
  exs w: Nat
  {(List.get(&2, Nat, Gw.Lay.widths(Gw.layout(gw_table(rows))), i), Nat.add(Maybe.default(&2, Nat, List.get(&2, Nat, r, i), 0n), p)) == (Some{w}, w) : Maybe<&2, Nat> & Nat}

def gw_sp_cell(row: List<&2, Nat>, i: Nat) -> Nat:
  match row:
    case Nil{}:
      0n
    case w <> rest:
      match i:
        case 0n:
          w
        case 1n+p:
          gw_sp_cell(rest, p)

def gw_sp_colw(rows: List<&2, List<&2, Nat>>, +i: Nat) -> Nat:
  match rows:
    case Nil{}:
      0n
    case r <> rest:
      Nat.max(gw_sp_cell(r, i), gw_sp_colw(rest, i))

def gw_sp_cols(rows: List<&2, List<&2, Nat>>) -> Nat:
  match rows:
    case Nil{}:
      0n
    case r <> rest:
      Nat.max(List.length(&2, Nat, r), gw_sp_cols(rest))

def gw_sp_widths(k: Nat, +rows: List<&2, List<&2, Nat>>, +i: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      Nil{}
    case 1n+p:
      gw_sp_colw(rows, i) <> gw_sp_widths(p, rows, 1n+i)

def gw_sp_pads(k: Nat, +rows: List<&2, List<&2, Nat>>, +row: List<&2, Nat>, +i: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      Nil{}
    case 1n+p:
      Nat.sub(gw_sp_colw(rows, i), gw_sp_cell(row, i)) <> gw_sp_pads(p, rows, row, 1n+i)

def gw_sp_pads_all(rs: List<&2, List<&2, Nat>>, +k: Nat, +rows: List<&2, List<&2, Nat>>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      gw_sp_pads(k, rows, r, 0n) <> gw_sp_pads_all(rest, k, rows)

def gw_sp_marked(xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      [0n]
    case x <> rest:
      {1n+x : Nat} <> gw_sp_marked(rest)

def gw_sp_flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> rest:
      List.append(&2, Nat, gw_sp_marked(xs), gw_sp_flat(rest))

def gw_sp_rows.cons(row: List<&2, Nat>, m: Maybe<&2, List<&2, List<&2, Nat>>>) -> Maybe<&2, List<&2, List<&2, Nat>>>:
  match m:
    case None{}:
      None{}
    case Some{rows}:
      Some{row <> rows}

def gw_sp_rows(ns: List<&2, Nat>, cur: List<&2, Nat>) -> Maybe<&2, List<&2, List<&2, Nat>>>:
  match ns:
    case Nil{}:
      match cur:
        case Nil{}:
          Some{Nil{}}
        case c <> t:
          None{}
    case n <> rest:
      match n:
        case 0n:
          gw_sp_rows.cons(cur, gw_sp_rows(rest, Nil{}))
        case 1n+x:
          gw_sp_rows(rest, List.append(&2, Nat, cur, [x]))

def gw_sp_read.of(m: Maybe<&2, List<&2, List<&2, Nat>>>, s: String) -> Wr.Dec<List<&2, List<&2, Nat>>>:
  match m:
    case Some{rows}:
      Wr.Got{rows, s}
    case None{}:
      Wr.Bad{}

def gw_sp_read.ns(r: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<List<&2, List<&2, Nat>>>:
  match r:
    case Wr.Got{ns, s}:
      gw_sp_read.of(gw_sp_rows(ns, Nil{}), s)
    case Wr.Bad{}:
      Wr.Bad{}

def gw_sp_read(s: String) -> Wr.Dec<List<&2, List<&2, Nat>>>:
  gw_sp_read.ns(Wr.get_list(~Nat, ~Wr.get_nat, s))

def gw_sp_reply(+rows: List<&2, List<&2, Nat>>) -> String:
  +k = gw_sp_cols(rows)
  Wr.put_list(~Nat, ~Wr.put_nat, gw_sp_widths(k, rows, 0n), Wr.put_list(~Nat, ~Wr.put_nat, gw_sp_flat(gw_sp_pads_all(rows, Nat.sub(k, 1n), rows)), ""))

def gw_sp.end(whole: Bool, rows: List<&2, List<&2, Nat>>) -> String:
  match whole:
    case True{}:
      gw_sp_reply(rows)
    case False{}:
      Wr.err("gateway_width: input left over")

def gw_sp.run(r: Wr.Dec<List<&2, List<&2, Nat>>>) -> String:
  match r:
    case Wr.Got{rows, s}:
      gw_sp.end(Wr.end(s), rows)
    case Wr.Bad{}:
      Wr.err("gateway_width: malformed request")

def gw_spec(s: String) -> String:
  gw_sp.run(gw_sp_read(s))

law gateway_width_ffi_exact:
  for +s: String
  {FGw.ffi(s) == gw_spec(s) : String}

def gw_sp_sum(c: List<&2, Nat>) -> Nat:
  match c:
    case Nil{}:
      0n
    case w <> rest:
      Nat.add(w, gw_sp_sum(rest))

def gw_sp_glyphs(m: Gw.Measure, c: List<&2, Nat>) -> Nat:
  match m:
    case Gw.Display{}:
      gw_sp_sum(c)
    case Gw.Chars{}:
      List.length(&2, Nat, c)

def gw_sp_mrow(+m: Gw.Measure, row: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match row:
    case Nil{}:
      Nil{}
    case c <> rest:
      gw_sp_glyphs(m, c) <> gw_sp_mrow(m, rest)

def gw_sp_measure(+m: Gw.Measure, rows: List<&2, List<&2, List<&2, Nat>>>) -> List<&2, List<&2, Nat>>:
  match rows:
    case Nil{}:
      Nil{}
    case r <> rest:
      gw_sp_mrow(m, r) <> gw_sp_measure(m, rest)

def gw_sp_layout(+rows: List<&2, List<&2, Nat>>) -> Gw.Lay:
  +k = gw_sp_cols(rows)
  Gw.Lay{gw_sp_widths(k, rows, 0n), gw_sp_pads_all(rows, Nat.sub(k, 1n), rows)}

law layout_exact:
  for +rows: List<&2, List<&2, List<&2, Nat>>>
  {Gw.layout(rows) == gw_sp_layout(gw_sp_measure(Gw.Display{}, rows)) : Gw.Lay}

law table_line_per_row:
  for +m: Gw.Measure
  for +rows: List<&2, List<&2, List<&2, Nat>>>
  {List.length(&2, List<&2, Nat>, Gw.table(m, rows)) == List.length(&2, List<&2, List<&2, Nat>>, rows) : Nat}

def gw_row_line(+ws: List<&2, Nat>, row: List<&2, Nat>) -> List<&2, Nat>:
  List.append(&2, Nat, List.take(&2, Nat, ws, Nat.sub(List.length(&2, Nat, ws), 1n)), [gw_sp_cell(row, Nat.sub(List.length(&2, Nat, ws), 1n))])

law table_row_aligned:
  for +pre: List<&2, List<&2, List<&2, Nat>>>
  for +row: List<&2, List<&2, Nat>>
  for +post: List<&2, List<&2, List<&2, Nat>>>
  {List.get(&2, List<&2, Nat>, Gw.table(Gw.Display{}, List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post)), List.length(&2, List<&2, List<&2, Nat>>, pre)) == Some{gw_row_line(Gw.Lay.widths(Gw.layout(List.append(&2, List<&2, List<&2, Nat>>, pre, row <> post))), gw_sp_mrow(Gw.Display{}, row))} : Maybe<&2, List<&2, Nat>>}

def gw_ones_cell(c: List<&2, Nat>) -> List<&2, Nat>:
  match c:
    case Nil{}:
      Nil{}
    case w <> rest:
      1n <> gw_ones_cell(rest)

def gw_ones_row(row: List<&2, List<&2, Nat>>) -> List<&2, List<&2, Nat>>:
  match row:
    case Nil{}:
      Nil{}
    case c <> rest:
      gw_ones_cell(c) <> gw_ones_row(rest)

def gw_ones(rows: List<&2, List<&2, List<&2, Nat>>>) -> List<&2, List<&2, List<&2, Nat>>>:
  match rows:
    case Nil{}:
      Nil{}
    case r <> rest:
      gw_ones_row(r) <> gw_ones(rest)

law table_chars_counts_glyphs:
  for +rows: List<&2, List<&2, List<&2, Nat>>>
  {Gw.table(Gw.Chars{}, rows) == Gw.table(Gw.Display{}, gw_ones(rows)) : List<&2, List<&2, Nat>>}
