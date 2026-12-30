import Base
import ../../bend/ffi_screen.bend as FSc
import ../../bend/screen.bend as Sc
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

law tx_gapless:
  for es: List<&2, Sc.Ev>
  for +w: Nat
  {Sc.gapless(Sc.Tx.blocks(Sc.run(es, Sc.Tx{Nil{}, 0n, w}))) == True{} : Bool}

law tx_scrollback_append_only:
  for +pre: List<&2, Sc.Ev>
  for post: List<&2, Sc.Ev>
  for +w: Nat
  {Sc.pre(Sc.scroll(Sc.Tx.blocks(Sc.run(pre, Sc.Tx{Nil{}, 0n, w}))), Sc.scroll(Sc.Tx.blocks(Sc.run(List.append(&2, Sc.Ev, pre, post), Sc.Tx{Nil{}, 0n, w})))) == True{} : Bool}

def tx_no_resize(es: List<&2, Sc.Ev>) -> List<&2, Sc.Ev>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Sc.Open{}:
          Sc.Open{} <> tx_no_resize(rest)
        case Sc.Grow{x, k}:
          Sc.Grow{x, k} <> tx_no_resize(rest)
        case Sc.Fin{x}:
          Sc.Fin{x} <> tx_no_resize(rest)
        case Sc.Flush{}:
          Sc.Flush{} <> tx_no_resize(rest)
        case Sc.Resize{v}:
          tx_no_resize(rest)

law tx_width_never_matters:
  for es: List<&2, Sc.Ev>
  for +bs: List<&2, Sc.Blk>
  for +n: Nat
  for w: Nat
  for v: Nat
  {Sc.Tx.blocks(Sc.run(es, Sc.Tx{bs, n, w})) == Sc.Tx.blocks(Sc.run(tx_no_resize(es), Sc.Tx{bs, n, v})) : List<&2, Sc.Blk>}

law tx_flush_settles:
  for +t: Sc.Tx
  {Sc.flushed(Sc.Tx.blocks(Sc.step(t, Sc.Flush{}))) == True{} : Bool}

law pace_never_ahead:
  for es: List<&2, Sc.PEv>
  for +min: Nat
  for +k: Nat
  {Nat.is_le(Sc.Pace.shown(Sc.pace.run(es, min, k, Sc.Pace{0n, 0n})), Sc.Pace.recv(Sc.pace.run(es, min, k, Sc.Pace{0n, 0n}))) == True{} : Bool}

law pace_never_back:
  for +min: Nat
  for +k: Nat
  for +p: Sc.Pace
  for e: Sc.PEv
  {Nat.is_le(Sc.Pace.shown(p), Sc.Pace.shown(Sc.pace.step(min, k, p, e))) == True{} : Bool}

law pace_drains:
  for +min: Nat
  for +k: Nat
  for +p: Sc.Pace
  for +n: Nat
  for one: {Nat.is_le(1n, min) == True{} : Bool}
  for behind: {Nat.is_le(Sc.Pace.shown(p), Sc.Pace.recv(p)) == True{} : Bool}
  for enough: {Nat.is_le(Nat.sub(Sc.Pace.recv(p), Sc.Pace.shown(p)), n) == True{} : Bool}
  {Sc.Pace.shown(Sc.pace.run(Sc.frames(n), min, k, p)) == Sc.Pace.recv(p) : Nat}

law verify_only_checked:
  for f: Nat
  for g: Nat
  for +ok1: Bool
  for +ok2: Bool
  {Sc.checked(Sc.present(f, g, ok1, ok2), ok1, ok2) == True{} : Bool}

def screen_paint_spec(f: Nat, g: Nat, h: Nat, ok1: Bool, ok2: Bool, ok3: Bool) -> Sc.Paint:
  match ok1:
    case True{}:
      Sc.Put{f, False{}}
    case False{}:
      match ok2:
        case True{}:
          Sc.Put{g, True{}}
        case False{}:
          match ok3:
            case True{}:
              Sc.Fresh{h}
            case False{}:
              Sc.Kept{f}

def paint_first_pass(+f: Nat, +g: Nat, +h: Nat, +ok1: Bool, +ok2: Bool, +ok3: Bool, p: Sc.Paint) -> Bool:
  match p:
    case Sc.Put{x, full}:
      match full:
        case False{}:
          Bool.and(Nat.is_eq(x, f), ok1)
        case True{}:
          Bool.and(Nat.is_eq(x, g), Bool.and(Bool.not(ok1), ok2))
    case Sc.Fresh{x}:
      Bool.and(Nat.is_eq(x, h), Bool.and(Bool.not(ok1), Bool.and(Bool.not(ok2), ok3)))
    case Sc.Kept{x}:
      Bool.and(Nat.is_eq(x, f), Bool.and(Bool.not(ok1), Bool.and(Bool.not(ok2), Bool.not(ok3))))

law paint_picks_first_pass:
  for +f: Nat
  for +g: Nat
  for +h: Nat
  for +ok1: Bool
  for +ok2: Bool
  for +ok3: Bool
  {paint_first_pass(f, g, h, ok1, ok2, ok3, Sc.resync(Sc.present(f, g, ok1, ok2), h, ok3)) == True{} : Bool}

law layout_inside:
  for hs: List<&2, Nat>
  for +y: Nat
  for +rows: Nat
  {Sc.inside(Sc.vstack(hs, y, rows), rows) == True{} : Bool}

law layout_apart:
  for hs: List<&2, Nat>
  for +y: Nat
  for +rows: Nat
  {Sc.apart(Sc.vstack(hs, y, rows), y) == True{} : Bool}

law layout_whole_when_room:
  for +hs: List<&2, Nat>
  for +y: Nat
  for +rows: Nat
  for fits: {Nat.is_le(Nat.add(y, Sc.sum(hs)), rows) == True{} : Bool}
  {Sc.heights(Sc.vstack(hs, y, rows)) == hs : List<&2, Nat>}

def layout_rect_at(rs: List<&2, Sc.Rect>, i: Nat) -> Maybe<&2, Sc.Rect>:
  match rs:
    case Nil{}:
      None{}
    case r <> rest:
      match i:
        case 0n:
          Some{r}
        case 1n+j:
          layout_rect_at(rest, j)

def layout_height_at(hs: List<&2, Nat>, i: Nat) -> Maybe<&2, Nat>:
  match hs:
    case Nil{}:
      None{}
    case h <> rest:
      match i:
        case 0n:
          Some{h}
        case 1n+j:
          layout_height_at(rest, j)

def layout_above(hs: List<&2, Nat>, i: Nat) -> Nat:
  match hs:
    case Nil{}:
      0n
    case h <> rest:
      match i:
        case 0n:
          0n
        case 1n+j:
          Nat.add(h, layout_above(rest, j))

def layout_place(m: Maybe<&2, Nat>, +top: Nat, +rows: Nat) -> Maybe<&2, Sc.Rect>:
  match m:
    case None{}:
      None{}
    case Some{h}:
      Some{Sc.Rect{top, Nat.min(h, Nat.sub(rows, top))}}

law layout_child_at:
  for +hs: List<&2, Nat>
  for +y: Nat
  for +rows: Nat
  for +i: Nat
  {layout_rect_at(Sc.vstack(hs, y, rows), i) == layout_place(layout_height_at(hs, i), Nat.add(layout_above(hs, i), y), rows) : Maybe<&2, Sc.Rect>}

law pace_reveal_formula:
  for +min: Nat
  for +k: Nat
  for +b: Nat
  {Sc.reveal(min, k, b) == Nat.min(b, Nat.max(min, Nat.div(b, 1n+k))) : Nat}

def all_comm(bs: List<&2, Sc.Blk>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> rest:
      match b:
        case Sc.Blk{i, s, l}:
          match s:
            case Sc.Comm{}:
              all_comm(rest)
            case Sc.Final{}:
              False{}
            case Sc.Active{}:
              False{}

def under(cs: List<&2, Sc.Blk>, t: Sc.Tx) -> Sc.Tx:
  match t:
    case Sc.Tx{bs, n, w}:
      Sc.Tx{List.append(&2, Sc.Blk, cs, bs), n, w}

law tx_committed_inert:
  for es: List<&2, Sc.Ev>
  for +cs: List<&2, Sc.Blk>
  for +bs: List<&2, Sc.Blk>
  for +n: Nat
  for +w: Nat
  for comm: {all_comm(cs) == True{} : Bool}
  {Sc.run(es, Sc.Tx{List.append(&2, Sc.Blk, cs, bs), n, w}) == under(cs, Sc.run(es, Sc.Tx{bs, n, w})) : Sc.Tx}

law all_comm_example:
  {all_comm([Sc.Blk{0n, Sc.Comm{}, 3n}, Sc.Blk{1n, Sc.Comm{}, 0n}]) == True{} : Bool}

law all_comm_rejects_example:
  {Bool.or(all_comm([Sc.Blk{0n, Sc.Final{}, 0n}]), all_comm([Sc.Blk{0n, Sc.Comm{}, 0n}, Sc.Blk{1n, Sc.Active{}, 0n}])) == False{} : Bool}

def blk_fits(b: Sc.Blk) -> Bool:
  match b:
    case Sc.Blk{i, s, l}:
      Bool.and(LawsBase.wire_fits(i), LawsBase.wire_fits(l))

def blks_fit(bs: List<&2, Sc.Blk>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case Con{b, t}:
      Bool.and(blk_fits(b), blks_fit(t))

def ev_fits(e: Sc.Ev) -> Bool:
  match e:
    case Sc.Open{}:
      True{}
    case Sc.Grow{x, n}:
      Bool.and(LawsBase.wire_fits(x), LawsBase.wire_fits(n))
    case Sc.Fin{x}:
      LawsBase.wire_fits(x)
    case Sc.Flush{}:
      True{}
    case Sc.Resize{w}:
      LawsBase.wire_fits(w)

def evs_fit(es: List<&2, Sc.Ev>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Con{e, t}:
      Bool.and(ev_fits(e), evs_fit(t))

def tx_fits(t: Sc.Tx) -> Bool:
  match t:
    case Sc.Tx{+bs, n, w}:
      Bool.and(LawsBase.wire_fits(List.length(&2, Sc.Blk, bs)), Bool.and(blks_fit(bs), Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(w))))

law screen_ffi_run:
  for +t: Sc.Tx
  for +es: List<&2, Sc.Ev>
  for +ft: {tx_fits(t) == True{} : Bool}
  for +fe: {Bool.and(LawsBase.wire_fits(List.length(&2, Sc.Ev, es)), evs_fit(es)) == True{} : Bool}
  {FSc.ffi(FSc.put_req(FSc.ReqRun{t, es}, "")) == FSc.put_tx(Sc.run(es, t), "") : String}

law screen_ffi_example:
  {[FSc.ffi("0,2,5,0,0,6,0,0,7,80,3,0,2,5,3,"), FSc.ffi("1,2,3,0,0,400,"), FSc.ffi("2,3,2,3,4,1,5,")] == ["3,5,2,0,6,0,0,7,0,0,8,80,", "400,100,", "3,1,2,3,2,6,0,"] : List<&2, String>}

law screen_ffi_refuses_example:
  {[FSc.ffi("7,"), FSc.ffi("2,0,0,0,x"), FSc.ffi("1,2,3,0,0,01,")] == [Wr.err("screen: malformed request"), Wr.err("screen: input left over"), Wr.err("screen: malformed request")] : List<&2, String>}

def screen_paint_checks(ok1: Bool, ok2: Bool, ok3: Bool, k: Nat) -> List<&2, Bool>:
  List.take(&2, Bool, [ok1, ok2, ok3], k)

def screen_paint_open.go(n: Nat, ks: List<&2, Bool>) -> Bool:
  match n:
    case 0n:
      False{}
    case 1n+m:
      match ks:
        case Nil{}:
          True{}
        case Con{ok, rest}:
          match ok:
            case True{}:
              False{}
            case False{}:
              screen_paint_open.go(m, rest)

def screen_paint_open(ks: List<&2, Bool>) -> Bool:
  screen_paint_open.go(3n, ks)

def screen_paint_step(open: Bool, p: Sc.Paint) -> Maybe<&2, Sc.Paint>:
  match open:
    case True{}:
      None{}
    case False{}:
      Some{p}

law screen_ffi_paint:
  for +k: Nat
  for +ok1: Bool
  for +ok2: Bool
  for +ok3: Bool
  {FSc.ffi(FSc.put_req(FSc.ReqPaint{screen_paint_checks(ok1, ok2, ok3, k)}, "")) == FSc.put_step(screen_paint_step(screen_paint_open(screen_paint_checks(ok1, ok2, ok3, k)), screen_paint_spec(0n, 1n, 2n, ok1, ok2, ok3)), "") : String}

law screen_ffi_paint_example:
  {[FSc.ffi("3,1,T"), FSc.ffi("3,1,F"), FSc.ffi("3,2,FT"), FSc.ffi("3,3,FFT"), FSc.ffi("3,3,FFF"), FSc.ffi("3,4,FFFF")] == ["1,0,F", "0,", "1,1,T", "2,2,", "3,0,", Wr.err("screen: more than three checks")] : List<&2, String>}

def screen_spell_st(s: Sc.St, rest: String) -> String:
  match s:
    case Sc.Active{}:
      Wr.put_nat(0n, rest)
    case Sc.Final{}:
      Wr.put_nat(1n, rest)
    case Sc.Comm{}:
      Wr.put_nat(2n, rest)

def screen_spell_blk(b: Sc.Blk, rest: String) -> String:
  match b:
    case Sc.Blk{i, s, l}:
      Wr.put_nat(i, screen_spell_st(s, Wr.put_nat(l, rest)))

def screen_spell_blks.items(bs: List<&2, Sc.Blk>, rest: String) -> String:
  match bs:
    case Nil{}:
      rest
    case Con{b, t}:
      screen_spell_blk(b, screen_spell_blks.items(t, rest))

def screen_spell_blks(+bs: List<&2, Sc.Blk>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Sc.Blk, bs), screen_spell_blks.items(bs, rest))

def screen_spell_tx(t: Sc.Tx, rest: String) -> String:
  match t:
    case Sc.Tx{bs, n, w}:
      screen_spell_blks(bs, Wr.put_nat(n, Wr.put_nat(w, rest)))

def screen_spell_ev(e: Sc.Ev, rest: String) -> String:
  match e:
    case Sc.Open{}:
      Wr.put_nat(0n, rest)
    case Sc.Grow{x, n}:
      Wr.put_nat(1n, Wr.put_nat(x, Wr.put_nat(n, rest)))
    case Sc.Fin{x}:
      Wr.put_nat(2n, Wr.put_nat(x, rest))
    case Sc.Flush{}:
      Wr.put_nat(3n, rest)
    case Sc.Resize{w}:
      Wr.put_nat(4n, Wr.put_nat(w, rest))

def screen_spell_evs.items(es: List<&2, Sc.Ev>, rest: String) -> String:
  match es:
    case Nil{}:
      rest
    case Con{e, t}:
      screen_spell_ev(e, screen_spell_evs.items(t, rest))

def screen_spell_evs(+es: List<&2, Sc.Ev>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Sc.Ev, es), screen_spell_evs.items(es, rest))

def screen_spell_bools.items(ks: List<&2, Bool>, rest: String) -> String:
  match ks:
    case Nil{}:
      rest
    case Con{k, t}:
      Wr.put_bool(k, screen_spell_bools.items(t, rest))

def screen_spell_bools(+ks: List<&2, Bool>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Bool, ks), screen_spell_bools.items(ks, rest))

def screen_spell_pace(p: Sc.Pace, rest: String) -> String:
  match p:
    case Sc.Pace{r, s}:
      Wr.put_nat(r, Wr.put_nat(s, rest))

def screen_spell_rect(r: Sc.Rect, rest: String) -> String:
  match r:
    case Sc.Rect{y, h}:
      Wr.put_nat(y, Wr.put_nat(h, rest))

def screen_spell_rects.items(rs: List<&2, Sc.Rect>, rest: String) -> String:
  match rs:
    case Nil{}:
      rest
    case Con{r, t}:
      screen_spell_rect(r, screen_spell_rects.items(t, rest))

def screen_spell_rects(+rs: List<&2, Sc.Rect>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Sc.Rect, rs), screen_spell_rects.items(rs, rest))

def screen_spell_req(q: FSc.Req, rest: String) -> String:
  match q:
    case FSc.ReqRun{t, es}:
      Wr.put_nat(0n, screen_spell_tx(t, screen_spell_evs(es, rest)))
    case FSc.ReqPace{min, k, p, n}:
      Wr.put_nat(1n, Wr.put_nat(min, Wr.put_nat(k, screen_spell_pace(p, Wr.put_nat(n, rest)))))
    case FSc.ReqStack{hs, y, rows}:
      Wr.put_nat(2n, LawsBase.wire_spell_nats(hs, Wr.put_nat(y, Wr.put_nat(rows, rest))))
    case FSc.ReqPaint{ks}:
      Wr.put_nat(3n, screen_spell_bools(ks, rest))

def screen_pace_fits(p: Sc.Pace) -> Bool:
  match p:
    case Sc.Pace{r, s}:
      Bool.and(LawsBase.wire_fits(r), LawsBase.wire_fits(s))

def screen_req_fits(q: FSc.Req) -> Bool:
  match q:
    case FSc.ReqRun{t, +es}:
      Bool.and(tx_fits(t), Bool.and(LawsBase.wire_fits(List.length(&2, Sc.Ev, es)), evs_fit(es)))
    case FSc.ReqPace{min, k, p, n}:
      Bool.and(Bool.and(LawsBase.wire_fits(min), LawsBase.wire_fits(k)), Bool.and(screen_pace_fits(p), LawsBase.wire_fits(n)))
    case FSc.ReqStack{+hs, y, rows}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs)), Bool.and(LawsBase.wire_fits(y), LawsBase.wire_fits(rows)))
    case FSc.ReqPaint{ks}:
      LawsBase.wire_fits(List.length(&2, Bool, ks))

def screen_spell_step(m: Maybe<&2, Sc.Paint>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{p}:
      match p:
        case Sc.Put{f, full}:
          Wr.put_nat(1n, Wr.put_nat(f, Wr.put_bool(full, rest)))
        case Sc.Fresh{f}:
          Wr.put_nat(2n, Wr.put_nat(f, rest))
        case Sc.Kept{f}:
          Wr.put_nat(3n, Wr.put_nat(f, rest))

def screen_paint_at(ks: List<&2, Bool>, i: Nat) -> Bool:
  match ks:
    case Nil{}:
      False{}
    case Con{k, rest}:
      match i:
        case 0n:
          k
        case 1n+j:
          screen_paint_at(rest, j)

def screen_paint_reply.fit(fits: Bool, +ks: List<&2, Bool>) -> String:
  match fits:
    case True{}:
      screen_spell_step(screen_paint_step(screen_paint_open(ks), screen_paint_spec(0n, 1n, 2n, screen_paint_at(ks, 0n), screen_paint_at(ks, 1n), screen_paint_at(ks, 2n))), "")
    case False{}:
      Wr.err("screen: more than three checks")

def screen_paint_reply(+ks: List<&2, Bool>) -> String:
  screen_paint_reply.fit(Nat.is_le(List.length(&2, Bool, ks), 3n), ks)

def screen_spell_answer(q: FSc.Req) -> String:
  match q:
    case FSc.ReqRun{t, es}:
      screen_spell_tx(Sc.run(es, t), "")
    case FSc.ReqPace{min, k, p, n}:
      screen_spell_pace(Sc.pace.run([Sc.Chunk{n}, Sc.Frame{}], min, k, p), "")
    case FSc.ReqStack{hs, y, rows}:
      screen_spell_rects(Sc.vstack(hs, y, rows), "")
    case FSc.ReqPaint{ks}:
      screen_paint_reply(ks)

law screen_ffi_answers_spelled:
  for +q: FSc.Req
  for fits: {screen_req_fits(q) == True{} : Bool}
  {FSc.ffi(screen_spell_req(q, "")) == screen_spell_answer(q) : String}

law screen_ffi_left_over_spelled:
  for +q: FSc.Req
  for fits: {screen_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FSc.ffi(screen_spell_req(q, SCon{c, t})) == Wr.err("screen: input left over") : String}

law screen_ffi_unknown_request:
  for +n: Nat
  for +rest: String
  {FSc.ffi(Wr.put_nat(4n+n, rest)) == Wr.err("screen: malformed request") : String}

law screen_ffi_unknown_state:
  for +m: Nat
  for +i: Nat
  for +n: Nat
  for +rest: String
  {FSc.ffi(Wr.put_nat(0n, Wr.put_nat(1n+m, Wr.put_nat(i, Wr.put_nat(3n+n, rest))))) == Wr.err("screen: malformed request") : String}

law screen_ffi_unknown_event:
  for +t: Sc.Tx
  for ft: {tx_fits(t) == True{} : Bool}
  for +m: Nat
  for +n: Nat
  for +rest: String
  {FSc.ffi(Wr.put_nat(0n, screen_spell_tx(t, Wr.put_nat(1n+m, Wr.put_nat(5n+n, rest))))) == Wr.err("screen: malformed request") : String}

law screen_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSc.ffi(s)) == False{} : Bool}
  exs q: FSc.Req
  {(s, (screen_req_fits(q), FSc.ffi(s))) == (screen_spell_req(q, ""), (True{}, screen_spell_answer(q))) : String & (Bool & String)}

law screen_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FSc.ffi(s), Wr.err("screen: malformed request")) == False{} : Bool}
  exs q: FSc.Req
  exs rest: String
  {(s, screen_req_fits(q)) == (screen_spell_req(q, rest), True{}) : String & Bool}

law screen_ffi_tags_example:
  {[FSc.ffi("0,2,5,1,0,6,0,0,7,4,5,0,1,5,2,2,6,3,4,9,"), FSc.ffi("1,1,2,5,1,3,"), FSc.ffi("2,2,1,3,1,3,"), FSc.ffi("3,1,T"), FSc.ffi("3,1,F"), FSc.ffi("3,3,FFT"), FSc.ffi("3,3,FFF"), FSc.ffi("4,"), FSc.ffi("0,1,0,3,0,0,0,0,"), FSc.ffi("0,0,0,0,1,5,"), FSc.ffi("3,4,FFFF"), FSc.ffi("1,1,2,5,1,3,x")] == ["3,5,2,0,6,2,0,7,0,0,8,9,", "8,3,", "2,1,1,2,1,", "1,0,F", "0,", "2,2,", "3,0,", Wr.err("screen: malformed request"), Wr.err("screen: malformed request"), Wr.err("screen: malformed request"), Wr.err("screen: more than three checks"), Wr.err("screen: input left over")] : List<&2, String>}

law screen_ffi_pace:
  for +min: Nat
  for +k: Nat
  for +r: Nat
  for +s: Nat
  for +n: Nat
  for +f: {Bool.and(Bool.and(LawsBase.wire_fits(min), LawsBase.wire_fits(k)), Bool.and(Bool.and(LawsBase.wire_fits(r), LawsBase.wire_fits(s)), LawsBase.wire_fits(n))) == True{} : Bool}
  {FSc.ffi(FSc.put_req(FSc.ReqPace{min, k, Sc.Pace{r, s}, n}, "")) == FSc.put_pace(Sc.pace.run([Sc.Chunk{n}, Sc.Frame{}], min, k, Sc.Pace{r, s}), "") : String}

law screen_ffi_stack:
  for +hs: List<&2, Nat>
  for +y: Nat
  for +rows: Nat
  for +f: {Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs)), Bool.and(LawsBase.wire_fits(y), LawsBase.wire_fits(rows))) == True{} : Bool}
  {FSc.ffi(FSc.put_req(FSc.ReqStack{hs, y, rows}, "")) == Wr.put_list(~Sc.Rect, ~FSc.put_rect, Sc.vstack(hs, y, rows), "") : String}
