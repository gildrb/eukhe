import Base
import ../bend/doc_lines.bend as Dl
import ../bend/ffi_doc_lines.bend as Fdl
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law load_persist_roundtrip:
  for +f: Dl.Doc
  {Dl.persist(Dl.load(f)) == f : Dl.Doc}

law edit_keeps_untouched_bytes:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  for +s: Nat
  for +k: Nat
  for +xs: List<&2, List<&2, Dl.B>>
  for fits: {Nat.is_le(Nat.add(s, k), Dl.lfs(bs)) == True{} : Bool}
  exs x: List<&2, Dl.B>
  {Dl.persist(Dl.edit(Dl.load(Dl.Doc{bom, bs}), s, k, xs)) == Dl.Doc{bom, List.append(&2, Dl.B, Dl.upto(bs, s), List.append(&2, Dl.B, x, Dl.from(bs, Nat.add(s, k))))} : Dl.Doc}

law grep_line_is_read_line:
  for +b: Dl.B
  for +bs: List<&2, Dl.B>
  {Dl.grep_rows(b <> bs) == Dl.read_rows(b <> bs) : List<&2, List<&2, Dl.B>>}

def lines.Push(b: Dl.B, rs: List<&2, List<&2, Dl.B>>) -> List<&2, List<&2, Dl.B>>:
  match rs:
    case Nil{}:
      [[b]]
    case r <> m:
      (b <> r) <> m

def lines.AfterR(c: Dl.B, rs: List<&2, List<&2, Dl.B>>) -> List<&2, List<&2, Dl.B>>:
  match c:
    case Dl.N{}:
      rs
    case Dl.A{}:
      lines.Push(Dl.R{}, rs)
    case Dl.R{}:
      lines.Push(Dl.R{}, rs)

def lines.Rows(t: List<&2, Dl.B>, y: Dl.B) -> List<&2, List<&2, Dl.B>>:
  match t:
    case Nil{}:
      match y:
        case Dl.A{}:
          [[Dl.A{}]]
        case Dl.R{}:
          [[Dl.R{}]]
        case Dl.N{}:
          [[]]
    case +c <> more:
      match y:
        case Dl.A{}:
          lines.Push(Dl.A{}, lines.Rows(more, c))
        case Dl.N{}:
          Nil{} <> lines.Rows(more, c)
        case Dl.R{}:
          lines.AfterR(c, lines.Rows(more, c))

def lines.ReadRows(bs: List<&2, Dl.B>) -> List<&2, List<&2, Dl.B>>:
  match bs:
    case Nil{}:
      [[]]
    case b <> rest:
      lines.Rows(rest, b)

def lines.GrepRows(bs: List<&2, Dl.B>) -> List<&2, List<&2, Dl.B>>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      lines.Rows(rest, b)

law read_rows_exact:
  for +bs: List<&2, Dl.B>
  {Dl.read_rows(bs) == lines.ReadRows(bs) : List<&2, List<&2, Dl.B>>}

law grep_rows_exact:
  for +bs: List<&2, Dl.B>
  {Dl.grep_rows(bs) == lines.GrepRows(bs) : List<&2, List<&2, Dl.B>>}

def lines.Texts(ps: List<&2, Dl.Piece>) -> List<&2, List<&2, Dl.B>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      match p:
        case Dl.Piece{t, en}:
          t <> lines.Texts(rest)

def lines.Rep(-A: Data, n: Nat, +x: A) -> List<&2, A>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      x <> lines.Rep(A, m, x)

def lines.Ends(rs: List<&2, Dl.Run>) -> List<&2, Maybe<&2, Dl.End>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Dl.Run{o, n}:
          List.append(&2, Maybe<&2, Dl.End>, lines.Rep(Maybe<&2, Dl.End>, n, o), lines.Ends(rest))

def lines.Flat(ss: List<&2, Dl.Seps>) -> List<&2, Dl.End>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Dl.Seps{e, n}:
          List.append(&2, Dl.End, lines.Rep(Dl.End, n, e), lines.Flat(rest))

def lines.Carry(ens: List<&2, Maybe<&2, Dl.End>>, +c: Dl.End) -> List<&2, Dl.End>:
  match ens:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case None{}:
          c <> lines.Carry(rest, c)
        case Some{+e}:
          e <> lines.Carry(rest, e)

law persist_plan_refines:
  for +rs: List<&2, Dl.Run>
  for +c: Dl.End
  {lines.Flat(Dl.plan(rs, c)) == lines.Carry(lines.Ends(rs), c) : List<&2, Dl.End>}

law persist_plan_example:
  {Dl.plan([Dl.Run{Some{Dl.CrLf{}}, 2n}, Dl.Run{None{}, 3n}, Dl.Run{Some{Dl.Lf{}}, 1n}, Dl.Run{Some{Dl.CrLf{}}, 0n}, Dl.Run{None{}, 1n}], Dl.Lf{}) == [Dl.Seps{Dl.CrLf{}, 2n}, Dl.Seps{Dl.CrLf{}, 3n}, Dl.Seps{Dl.Lf{}, 1n}, Dl.Seps{Dl.Lf{}, 1n}] : List<&2, Dl.Seps>}

def lines.RunFit(r: Dl.Run) -> Bool:
  match r:
    case Dl.Run{o, n}:
      LawsBase.wire_fits(n)

def lines.RunsFit(rs: List<&2, Dl.Run>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> rest:
      Bool.and(lines.RunFit(r), lines.RunsFit(rest))

def lines.WireFits(+rs: List<&2, Dl.Run>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Dl.Run, rs)), lines.RunsFit(rs))

law lines_entry_refines:
  for +rs: List<&2, Dl.Run>
  for +c: Dl.End
  for h: {lines.WireFits(rs) == True{} : Bool}
  {Fdl.ffi(Fdl.put_req(rs, c, "")) == Wr.put_list(~Dl.Seps, ~Fdl.put_seps, Dl.plan(rs, c), "") : String}

law lines_entry_rejects_example:
  {Fdl.ffi("0,2,") == Wr.err("doc_lines: malformed carry") : String}

law lines_wire_fits_example:
  {lines.WireFits([Dl.Run{Some{Dl.CrLf{}}, 3n}, Dl.Run{None{}, 1n}]) == True{} : Bool}

def lines.FirstEnd(bs: List<&2, Dl.B>, r: Bool) -> Maybe<&2, Dl.End>:
  match bs:
    case Nil{}:
      None{}
    case b <> rest:
      match b:
        case Dl.A{}:
          lines.FirstEnd(rest, False{})
        case Dl.R{}:
          lines.FirstEnd(rest, True{})
        case Dl.N{}:
          match r:
            case True{}:
              Some{Dl.CrLf{}}
            case False{}:
              Some{Dl.Lf{}}

def lines.OrLf(m: Maybe<&2, Dl.End>) -> Dl.End:
  match m:
    case None{}:
      Dl.Lf{}
    case Some{e}:
      e

def lines.Warn.two(e: Dl.End, f: Dl.End) -> Bool:
  match e:
    case Dl.Lf{}:
      match f:
        case Dl.Lf{}:
          False{}
        case Dl.CrLf{}:
          True{}
    case Dl.CrLf{}:
      match f:
        case Dl.Lf{}:
          True{}
        case Dl.CrLf{}:
          False{}

def lines.Warn(k: Maybe<&2, Dl.End>, a: Maybe<&2, Dl.End>) -> Bool:
  match k:
    case None{}:
      False{}
    case Some{e}:
      match a:
        case None{}:
          False{}
        case Some{f}:
          lines.Warn.two(e, f)

law lines_carry_is_first:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  {Dl.carry(Dl.proj(Dl.Doc{bom, bs})) == Dl.first(Dl.split(bs)) : Dl.End}

law lines_carry_is_first_end:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  {Dl.carry(Dl.proj(Dl.Doc{bom, bs})) == lines.OrLf(lines.FirstEnd(bs, False{})) : Dl.End}

def lines.EdHead(d: Dl.Ed) -> Bool & Dl.End:
  match d:
    case Dl.Ed{b, c, ps}:
      (b, c)

law load_holds_first_end:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  {lines.EdHead(Dl.load(Dl.Doc{bom, bs})) == (bom, lines.OrLf(lines.FirstEnd(bs, False{}))) : Bool & Dl.End}

law lines_write_keeps:
  for +b1: Bool
  for +bs1: List<&2, Dl.B>
  for +b2: Bool
  for +bs2: List<&2, Dl.B>
  {Dl.write(Dl.proj(Dl.Doc{b1, bs1}), Dl.proj(Dl.Doc{b2, bs2})) == Dl.Kept{b1, lines.OrLf(lines.FirstEnd(bs1, False{})), lines.Warn(lines.FirstEnd(bs1, False{}), lines.FirstEnd(bs2, False{}))} : Dl.Kept}

def lines.EndBytes(e: Dl.End) -> List<&2, Dl.B>:
  match e:
    case Dl.Lf{}:
      [Dl.N{}]
    case Dl.CrLf{}:
      [Dl.R{}, Dl.N{}]

def lines.Each(xs: List<&2, List<&2, Dl.B>>, +e: List<&2, Dl.B>) -> List<&2, Dl.B>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      List.append(&2, Dl.B, x, List.append(&2, Dl.B, e, lines.Each(rest, e)))

def lines.Before(bs: List<&2, Dl.B>, s: Nat) -> Dl.End:
  match s:
    case 0n:
      lines.OrLf(lines.FirstEnd(bs, False{}))
    case 1n+m:
      lines.OrLf(lines.FirstEnd(Dl.from(bs, m), False{}))

law edit_count_is_newlines:
  for +a: List<&2, Dl.B>
  for +b: List<&2, Dl.B>
  {Dl.lfs(List.append(&2, Dl.B, a, b)) == Nat.add(Dl.lfs(a), Dl.lfs(b)) : Nat} & {[Dl.lfs([Dl.N{}]), Dl.lfs([Dl.A{}]), Dl.lfs([Dl.R{}])] == [1n, 0n, 0n] : List<&2, Nat>}

def lines.Closed.go(rest: List<&2, Dl.B>, b: Dl.B) -> Bool:
  match rest:
    case Nil{}:
      match b:
        case Dl.N{}:
          True{}
        case Dl.A{}:
          False{}
        case Dl.R{}:
          False{}
    case c <> more:
      lines.Closed.go(more, c)

def lines.Closed(u: List<&2, Dl.B>) -> Bool:
  match u:
    case Nil{}:
      True{}
    case b <> rest:
      lines.Closed.go(rest, b)

law edit_cut_points_split:
  for +bs: List<&2, Dl.B>
  for +n: Nat
  for fits: {Nat.is_le(n, Dl.lfs(bs)) == True{} : Bool}
  {List.append(&2, Dl.B, Dl.upto(bs, n), Dl.from(bs, n)) == bs : List<&2, Dl.B>} & {Dl.lfs(Dl.upto(bs, n)) == n : Nat} & {lines.Closed(Dl.upto(bs, n)) == True{} : Bool}

law edit_puts_new_lines:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  for +s: Nat
  for +k: Nat
  for +xs: List<&2, List<&2, Dl.B>>
  for fits: {Nat.is_le(Nat.add(s, k), Dl.lfs(bs)) == True{} : Bool}
  {Dl.persist(Dl.edit(Dl.load(Dl.Doc{bom, bs}), s, k, xs)) == Dl.Doc{bom, List.append(&2, Dl.B, Dl.upto(bs, s), List.append(&2, Dl.B, lines.Each(xs, lines.EndBytes(lines.Before(bs, s))), Dl.from(bs, Nat.add(s, k))))} : Dl.Doc}

def lines.SameEnd(a: Dl.End, b: Dl.End) -> Bool:
  match a b:
    case Dl.Lf{} Dl.Lf{}:
      True{}
    case Dl.Lf{} Dl.CrLf{}:
      False{}
    case Dl.CrLf{} Dl.Lf{}:
      False{}
    case Dl.CrLf{} Dl.CrLf{}:
      True{}

def lines.Owned(ps: List<&2, Dl.Piece>, +e: Dl.End) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case p <> rest:
      match p:
        case Dl.Piece{t, en}:
          match en:
            case None{}:
              lines.Owned(rest, e)
            case Some{f}:
              Bool.and(lines.SameEnd(f, e), lines.Owned(rest, e))

law persist_keeps_one_ending:
  for +p: Dl.Piece
  for +ps: List<&2, Dl.Piece>
  for +e: Dl.End
  for one: {lines.Owned(p <> ps, e) == True{} : Bool}
  {List.append(&2, Dl.B, Dl.start(p <> ps, e), lines.EndBytes(e)) == lines.Each(lines.Texts(p <> ps), lines.EndBytes(e)) : List<&2, Dl.B>}

type lines.Req is Data:
  lines.Plan{runs: List<&2, Dl.Run>, carry: Dl.End}
  lines.Load{p: Dl.Proj}
  lines.Write{prev: Dl.Proj, next: Dl.Proj}

def lines.spell_run(r: Dl.Run, rest: String) -> String:
  match r:
    case Dl.Run{o, n}:
      LawsBase.proj_spell_mend(o, Wr.put_nat(n, rest))

def lines.spell_seps(x: Dl.Seps, rest: String) -> String:
  match x:
    case Dl.Seps{e, n}:
      LawsBase.proj_spell_end(e, Wr.put_nat(n, rest))

def lines.spell_req(r: lines.Req) -> String:
  match r:
    case lines.Plan{rs, c}:
      Wr.put_list(~Dl.Run, ~lines.spell_run, rs, LawsBase.proj_spell_end(c, ""))
    case lines.Load{p}:
      SCon{'L', LawsBase.proj_spell(p, "")}
    case lines.Write{p, q}:
      SCon{'W', LawsBase.proj_spell(p, LawsBase.proj_spell(q, ""))}

def lines.spell_kept(k: Dl.Kept) -> String:
  match k:
    case Dl.Kept{b, e, w}:
      Wr.put_bool(b, LawsBase.proj_spell_end(e, Wr.put_bool(w, "")))

def lines.answer(r: lines.Req) -> String:
  match r:
    case lines.Plan{rs, c}:
      Wr.put_list(~Dl.Seps, ~lines.spell_seps, Dl.plan(rs, c), "")
    case lines.Load{p}:
      LawsBase.proj_spell_end(Dl.carry(p), "")
    case lines.Write{p, q}:
      lines.spell_kept(Dl.write(p, q))

def lines.ReqFits(r: lines.Req) -> Bool:
  match r:
    case lines.Plan{rs, c}:
      lines.WireFits(rs)
    case lines.Load{p}:
      LawsBase.proj_fits(p)
    case lines.Write{p, q}:
      Bool.and(LawsBase.proj_fits(p), LawsBase.proj_fits(q))

law lines_entry_answers:
  for +r: lines.Req
  for h: {lines.ReqFits(r) == True{} : Bool}
  {Fdl.ffi(lines.spell_req(r)) == lines.answer(r) : String}

law lines_entry_exact:
  for +s: String
  for h: {LawsBase.wire_opens_err(Fdl.ffi(s)) == False{} : Bool}
  exs r: lines.Req
  {s == lines.spell_req(r) : String} & {lines.ReqFits(r) == True{} : Bool}

law lines_entry_example:
  {[Fdl.ffi("LF2,3,1,1,0,0,"), Fdl.ffi("WT2,3,1,1,0,0,F2,1,1,0,0,0,"), Fdl.ffi("2,1,1,2,0,1,0,"), Fdl.ffi("X")] == ["1,", "T1,T", "2,1,2,1,1,", Wr.err("doc_lines: malformed runs")] : List<&2, String>}

law lines_req_fits_example:
  {[lines.ReqFits(lines.Load{Dl.Proj{False{}, [Dl.Line{3n, Some{Dl.CrLf{}}}, Dl.Line{0n, None{}}]}}), lines.ReqFits(lines.Write{Dl.Proj{True{}, Nil{}}, Dl.Proj{False{}, [Dl.Line{1n, None{}}]}}), lines.ReqFits(lines.Plan{[Dl.Run{None{}, 2n}], Dl.Lf{}})] == [True{}, True{}, True{}] : List<&2, Bool>}

def lines.spell_req_on(r: lines.Req, rest: String) -> String:
  match r:
    case lines.Plan{rs, c}:
      Wr.put_list(~Dl.Run, ~lines.spell_run, rs, LawsBase.proj_spell_end(c, rest))
    case lines.Load{p}:
      SCon{'L', LawsBase.proj_spell(p, rest)}
    case lines.Write{p, q}:
      SCon{'W', LawsBase.proj_spell(p, LawsBase.proj_spell(q, rest))}

def lines.Marked(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, t}:
      Bool.or(Char.is_eq(c, 'L'), Char.is_eq(c, 'W'))

law lines_entry_left_over_spelled:
  for +r: lines.Req
  for fits: {lines.ReqFits(r) == True{} : Bool}
  for +c: Char
  for +rest: String
  {Fdl.ffi(lines.spell_req_on(r, SCon{c, rest})) == Wr.err("doc_lines: input left over") : String}

law lines_entry_malformed_unless_carry:
  for +rs: List<&2, Dl.Run>
  for fits: {lines.WireFits(rs) == True{} : Bool}
  for +t: String
  for other: {String.eq(Fdl.ffi(Wr.put_list(~Dl.Run, ~lines.spell_run, rs, t)), Wr.err("doc_lines: malformed carry")) == False{} : Bool}
  exs c: Dl.End
  exs rest: String
  {t == LawsBase.proj_spell_end(c, rest) : String}

law lines_entry_malformed_unless_load:
  for +t: String
  for other: {String.eq(Fdl.ffi(SCon{'L', t}), Wr.err("doc_lines: malformed projection")) == False{} : Bool}
  exs p: Dl.Proj
  exs rest: String
  {t == LawsBase.proj_spell(p, rest) : String} & {LawsBase.proj_fits(p) == True{} : Bool}

law lines_entry_malformed_unless_write:
  for +t: String
  for other: {String.eq(Fdl.ffi(SCon{'W', t}), Wr.err("doc_lines: malformed projection")) == False{} : Bool}
  exs p: Dl.Proj
  exs q: Dl.Proj
  exs rest: String
  {t == LawsBase.proj_spell(p, LawsBase.proj_spell(q, rest)) : String} & {Bool.and(LawsBase.proj_fits(p), LawsBase.proj_fits(q)) == True{} : Bool}

law lines_entry_malformed_unless_runs:
  for +s: String
  for plain: {lines.Marked(s) == False{} : Bool}
  for other: {String.eq(Fdl.ffi(s), Wr.err("doc_lines: malformed runs")) == False{} : Bool}
  exs rs: List<&2, Dl.Run>
  exs t: String
  {s == Wr.put_list(~Dl.Run, ~lines.spell_run, rs, t) : String} & {lines.WireFits(rs) == True{} : Bool}

law lines_entry_errors_example:
  {[Fdl.ffi(""), Fdl.ffi("1,2,0,0,"), Fdl.ffi("0,"), Fdl.ffi("0,0,x"), Fdl.ffi("LF0,0,"), Fdl.ffi("WF0,F0,T"), Fdl.ffi("L"), Fdl.ffi("LF1,0,2,"), Fdl.ffi("WF0,")] == [Wr.err("doc_lines: malformed runs"), Wr.err("doc_lines: malformed runs"), Wr.err("doc_lines: malformed carry"), Wr.err("doc_lines: input left over"), Wr.err("doc_lines: input left over"), Wr.err("doc_lines: input left over"), Wr.err("doc_lines: malformed projection"), Wr.err("doc_lines: malformed projection"), Wr.err("doc_lines: malformed projection")] : List<&2, String>}

def lines.From(bs: List<&2, Dl.B>, n: Nat) -> List<&2, Dl.B>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case Dl.N{}:
          match n:
            case 0n:
              Dl.N{} <> rest
            case 1n+m:
              lines.From(rest, m)
        case Dl.A{}:
          match n:
            case 0n:
              Dl.A{} <> rest
            case 1n+m:
              lines.From(rest, 1n+m)
        case Dl.R{}:
          match n:
            case 0n:
              Dl.R{} <> rest
            case 1n+m:
              lines.From(rest, 1n+m)

def lines.Lfs(bs: List<&2, Dl.B>) -> Nat:
  match bs:
    case Nil{}:
      0n
    case b <> rest:
      match b:
        case Dl.N{}:
          Nat.add(1n, lines.Lfs(rest))
        case Dl.A{}:
          lines.Lfs(rest)
        case Dl.R{}:
          lines.Lfs(rest)

def lines.Upto(bs: List<&2, Dl.B>, n: Nat) -> List<&2, Dl.B>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case Dl.N{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              Dl.N{} <> lines.Upto(rest, m)
        case Dl.A{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              Dl.A{} <> lines.Upto(rest, 1n+m)
        case Dl.R{}:
          match n:
            case 0n:
              Nil{}
            case 1n+m:
              Dl.R{} <> lines.Upto(rest, 1n+m)

law edit_cut_points_exact:
  for +bs: List<&2, Dl.B>
  for +n: Nat
  {Dl.lfs(bs) == lines.Lfs(bs) : Nat} & {Dl.upto(bs, n) == lines.Upto(bs, n) : List<&2, Dl.B>} & {Dl.from(bs, n) == lines.From(bs, n) : List<&2, Dl.B>}

def lines.EdTexts(d: Dl.Ed) -> List<&2, List<&2, Dl.B>>:
  match d:
    case Dl.Ed{b, c, ps}:
      lines.Texts(ps)

law edit_writes_new_lines:
  for +bom: Bool
  for +bs: List<&2, Dl.B>
  for +s: Nat
  for +k: Nat
  for +xs: List<&2, List<&2, Dl.B>>
  {lines.EdTexts(Dl.edit(Dl.load(Dl.Doc{bom, bs}), s, k, xs)) == List.append(&2, List<&2, Dl.B>, List.take(&2, List<&2, Dl.B>, lines.Texts(Dl.pieces(Dl.split(bs))), s), List.append(&2, List<&2, Dl.B>, xs, List.drop(&2, List<&2, Dl.B>, lines.Texts(Dl.pieces(Dl.split(bs))), Nat.add(s, k)))) : List<&2, List<&2, Dl.B>>}

def lines.Owns.go(rest: List<&2, Dl.Piece>, p: Dl.Piece) -> List<&2, Maybe<&2, Dl.End>>:
  match rest:
    case Nil{}:
      Nil{}
    case q <> more:
      match p:
        case Dl.Piece{t, en}:
          en <> lines.Owns.go(more, q)

def lines.Owns(ps: List<&2, Dl.Piece>) -> List<&2, Maybe<&2, Dl.End>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      lines.Owns.go(rest, p)

def lines.Weave.go(rest: List<&2, Dl.Piece>, p: Dl.Piece, ss: List<&2, Dl.End>) -> List<&2, Dl.B>:
  match rest:
    case Nil{}:
      match p:
        case Dl.Piece{t, en}:
          t
    case q <> more:
      match p:
        case Dl.Piece{t, en}:
          match ss:
            case Nil{}:
              List.append(&2, Dl.B, t, lines.Weave.go(more, q, Nil{}))
            case s <> st:
              List.append(&2, Dl.B, t, List.append(&2, Dl.B, Dl.ebytes(s), lines.Weave.go(more, q, st)))

def lines.Weave(ps: List<&2, Dl.Piece>, ss: List<&2, Dl.End>) -> List<&2, Dl.B>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      lines.Weave.go(rest, p, ss)

law persist_weaves_carry:
  for +ps: List<&2, Dl.Piece>
  for +c: Dl.End
  {Dl.start(ps, c) == lines.Weave(ps, lines.Carry(lines.Owns(ps), c)) : List<&2, Dl.B>}

law persist_writes_with_carry:
  for +b: Bool
  for +c: Dl.End
  for +ps: List<&2, Dl.Piece>
  {Dl.persist(Dl.Ed{b, c, ps}) == Dl.Doc{b, lines.Weave(ps, lines.Carry(lines.Owns(ps), c))} : Dl.Doc}

def lines.Fresh(xs: List<&2, List<&2, Dl.B>>) -> List<&2, Dl.Piece>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      Dl.Piece{x, None{}} <> lines.Fresh(rest)

law edit_exact:
  for +b: Bool
  for +c: Dl.End
  for +ps: List<&2, Dl.Piece>
  for +s: Nat
  for +k: Nat
  for +xs: List<&2, List<&2, Dl.B>>
  {Dl.edit(Dl.Ed{b, c, ps}, s, k, xs) == Dl.Ed{b, c, List.append(&2, Dl.Piece, List.take(&2, Dl.Piece, ps, s), List.append(&2, Dl.Piece, lines.Fresh(xs), List.drop(&2, Dl.Piece, ps, Nat.add(s, k))))} : Dl.Ed}

def lines.sp_end.tag(r: Wr.Dec<Nat>) -> Wr.Dec<Dl.End>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{Dl.Lf{}, s}
        case 1n:
          Wr.Got{Dl.CrLf{}, s}
        case 2n+p:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_end(s: String) -> Wr.Dec<Dl.End>:
  lines.sp_end.tag(Wr.get_nat(s))

def lines.sp_mend.some(r: Wr.Dec<Dl.End>) -> Wr.Dec<Maybe<&2, Dl.End>>:
  match r:
    case Wr.Got{e, s}:
      Wr.Got{Some{e}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_mend.tag(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Dl.End>>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{None{}, s}
        case 1n:
          lines.sp_mend.some(lines.sp_end(s))
        case 2n+p:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_mend(s: String) -> Wr.Dec<Maybe<&2, Dl.End>>:
  lines.sp_mend.tag(Wr.get_nat(s))

def lines.sp_run.n(o: Maybe<&2, Dl.End>, r: Wr.Dec<Nat>) -> Wr.Dec<Dl.Run>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Dl.Run{o, n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_run.end(r: Wr.Dec<Maybe<&2, Dl.End>>) -> Wr.Dec<Dl.Run>:
  match r:
    case Wr.Got{o, s}:
      lines.sp_run.n(o, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_run(s: String) -> Wr.Dec<Dl.Run>:
  lines.sp_run.end(lines.sp_mend(s))

def lines.sp_first(ls: List<&2, Dl.Line>) -> Maybe<&2, Dl.End>:
  match ls:
    case Nil{}:
      None{}
    case l <> rest:
      match l:
        case Dl.Line{n, en}:
          match en:
            case None{}:
              lines.sp_first(rest)
            case Some{e}:
              Some{e}

def lines.sp_carry(p: Dl.Proj) -> Dl.End:
  match p:
    case Dl.Proj{b, ls}:
      lines.OrLf(lines.sp_first(ls))

def lines.sp_load_done(p: Dl.Proj, whole: Bool) -> String:
  match whole:
    case True{}:
      LawsBase.proj_spell_end(lines.sp_carry(p), "")
    case False{}:
      Wr.err("doc_lines: input left over")

def lines.sp_load(r: Wr.Dec<Dl.Proj>) -> String:
  match r:
    case Wr.Got{p, s}:
      lines.sp_load_done(p, Wr.end(s))
    case Wr.Bad{}:
      Wr.err("doc_lines: malformed projection")

def lines.sp_line.end(n: Nat, r: Wr.Dec<Maybe<&2, Dl.End>>) -> Wr.Dec<Dl.Line>:
  match r:
    case Wr.Got{o, s}:
      Wr.Got{Dl.Line{n, o}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_line.len(r: Wr.Dec<Nat>) -> Wr.Dec<Dl.Line>:
  match r:
    case Wr.Got{n, s}:
      lines.sp_line.end(n, lines.sp_mend(s))
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_line(s: String) -> Wr.Dec<Dl.Line>:
  lines.sp_line.len(Wr.get_nat(s))

def lines.sp_proj.lines(b: Bool, r: Wr.Dec<List<&2, Dl.Line>>) -> Wr.Dec<Dl.Proj>:
  match r:
    case Wr.Got{ls, s}:
      Wr.Got{Dl.Proj{b, ls}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_proj.bom(r: Wr.Dec<Bool>) -> Wr.Dec<Dl.Proj>:
  match r:
    case Wr.Got{b, s}:
      lines.sp_proj.lines(b, Wr.get_list(~Dl.Line, ~lines.sp_line, s))
    case Wr.Bad{}:
      Wr.Bad{}

def lines.sp_proj(s: String) -> Wr.Dec<Dl.Proj>:
  lines.sp_proj.bom(Wr.get_bool(s))

def lines.sp_kept(p: Dl.Proj, q: Dl.Proj) -> Dl.Kept:
  match p q:
    case Dl.Proj{b, +ls} Dl.Proj{c, ms}:
      Dl.Kept{b, lines.OrLf(lines.sp_first(ls)), lines.Warn(lines.sp_first(ls), lines.sp_first(ms))}

def lines.sp_write_done(p: Dl.Proj, q: Dl.Proj, whole: Bool) -> String:
  match whole:
    case True{}:
      lines.spell_kept(lines.sp_kept(p, q))
    case False{}:
      Wr.err("doc_lines: input left over")

def lines.sp_write_next(p: Dl.Proj, r: Wr.Dec<Dl.Proj>) -> String:
  match r:
    case Wr.Got{q, s}:
      lines.sp_write_done(p, q, Wr.end(s))
    case Wr.Bad{}:
      Wr.err("doc_lines: malformed projection")

def lines.sp_write(r: Wr.Dec<Dl.Proj>) -> String:
  match r:
    case Wr.Got{p, s}:
      lines.sp_write_next(p, lines.sp_proj(s))
    case Wr.Bad{}:
      Wr.err("doc_lines: malformed projection")

def lines.sp_kind.pick(l: Bool, w: Bool, t: String) -> String:
  match l:
    case True{}:
      lines.sp_load(lines.sp_proj(t))
    case False{}:
      match w:
        case True{}:
          lines.sp_write(lines.sp_proj(t))
        case False{}:
          Wr.err("doc_lines: malformed runs")

def lines.sp_kind(s: String) -> String:
  match s:
    case SNil{}:
      Wr.err("doc_lines: malformed runs")
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          lines.sp_kind.pick(U32.is_eq(x, 76), U32.is_eq(x, 87), t)

def lines.sp_sep(o: Maybe<&2, Dl.End>, c: Dl.End) -> Dl.End:
  match o:
    case None{}:
      c
    case Some{e}:
      e

def lines.sp_plan(rs: List<&2, Dl.Run>, c: Dl.End) -> List<&2, Dl.Seps>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Dl.Run{o, n}:
          match n:
            case 0n:
              lines.sp_plan(rest, c)
            case 1n+m:
              +s = lines.sp_sep(o, c)
              Dl.Seps{s, 1n+m} <> lines.sp_plan(rest, s)

def lines.sp_plan_done(rs: List<&2, Dl.Run>, c: Dl.End, whole: Bool) -> String:
  match whole:
    case True{}:
      Wr.put_list(~Dl.Seps, ~lines.spell_seps, lines.sp_plan(rs, c), "")
    case False{}:
      Wr.err("doc_lines: input left over")

def lines.sp_plan_carry(rs: List<&2, Dl.Run>, r: Wr.Dec<Dl.End>) -> String:
  match r:
    case Wr.Got{c, s}:
      lines.sp_plan_done(rs, c, Wr.end(s))
    case Wr.Bad{}:
      Wr.err("doc_lines: malformed carry")

def lines.sp_runs(r: Wr.Dec<List<&2, Dl.Run>>, s: String) -> String:
  match r:
    case Wr.Got{rs, t}:
      lines.sp_plan_carry(rs, lines.sp_end(t))
    case Wr.Bad{}:
      lines.sp_kind(s)

def lines.sp_entry(+s: String) -> String:
  lines.sp_runs(Wr.get_list(~Dl.Run, ~lines.sp_run, s), s)

law doc_lines_ffi_exact:
  for +s: String
  {Fdl.ffi(s) == lines.sp_entry(s) : String}
