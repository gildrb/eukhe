import Base
import ../bend/ffi_work.bend as FW
import ../bend/progress.bend as Pr
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def pe_spell_req(m: Maybe<&2, Pr.Last>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      match x:
        case Pr.Last{r, s, w}:
          Wr.put_nat(1n, Wr.put_bool(r, Wr.put_nat(s, Wr.put_nat(w, ""))))

def pe_answer(m: Maybe<&2, Pr.Last>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      match x:
        case Pr.Last{r, s, w}:
          match r:
            case True{}:
              Wr.put_nat(1n, Wr.put_nat(s, Wr.put_nat(w, "")))
            case False{}:
              Wr.put_nat(0n, "")

def pe_fits(m: Maybe<&2, Pr.Last>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      match x:
        case Pr.Last{r, s, w}:
          Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(w))

def wk_pick(b: Bool, x: Maybe<&2, Nat>, y: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      x
    case False{}:
      y

def wk_look(past: List<&2, Pr.Blk>, +k: Nat) -> Maybe<&2, Nat>:
  match past:
    case Nil{}:
      None{}
    case b <> t:
      match b:
        case Pr.Call{j, f}:
          wk_pick(Nat.is_eq(j, k), Some{f}, wk_look(t, k))
        case Pr.Res{j, x}:
          wk_pick(Nat.is_eq(j, k), None{}, wk_look(t, k))
        case Pr.Txt{}:
          wk_look(t, k)
        case Pr.Think{}:
          wk_look(t, k)
        case Pr.User{}:
          wk_look(t, k)
        case Pr.Sys{}:
          wk_look(t, k)

def wk_new(+past: List<&2, Pr.Blk>, b: Pr.Blk) -> List<&2, Pr.Act>:
  match b:
    case Pr.Call{k, f}:
      Nil{}
    case Pr.Res{k, x}:
      [Pr.ARes{wk_look(past, k), x}]
    case Pr.Txt{}:
      Nil{}
    case Pr.Think{}:
      Nil{}
    case Pr.User{}:
      Nil{}
    case Pr.Sys{}:
      Nil{}

type wk.S is Data:
  wk.S{acts: List<&2, Pr.Act>, past: List<&2, Pr.Blk>, read: Nat, last: Maybe<&2, Nat>}

def wk_start() -> wk.S:
  wk.S{Nil{}, Nil{}, 0n, None{}}

def wk_blk(st: wk.S, +b: Pr.Blk) -> wk.S:
  match st:
    case wk.S{a, +p, r, z}:
      wk.S{List.append(&2, Pr.Act, a, wk_new(p, b)), b <> p, r, z}

def wk_blks(bs: List<&2, Pr.Blk>, st: wk.S) -> wk.S:
  match bs:
    case Nil{}:
      st
    case b <> t:
      wk_blks(t, wk_blk(st, b))

def wk_flat(es: List<&2, Pr.Ent>) -> List<&2, Pr.Blk>:
  match es:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case Pr.Ent{i, bs}:
          List.append(&2, Pr.Blk, bs, wk_flat(t))

def wk_final(es: List<&2, Pr.Ent>, z: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      z
    case e <> t:
      match e:
        case Pr.Ent{i, bs}:
          wk_final(t, Some{i})

def wk_last(st: wk.S) -> Maybe<&2, Nat>:
  match st:
    case wk.S{a, p, r, z}:
      z

def wk_mark(st: wk.S, z: Maybe<&2, Nat>) -> wk.S:
  match st:
    case wk.S{a, p, r, y}:
      wk.S{a, p, r, z}

def wk_reads(+es: List<&2, Pr.Ent>, +st: wk.S) -> wk.S:
  wk_mark(wk_blks(wk_flat(es), st), wk_final(es, wk_last(st)))

def wk_after(z: Maybe<&2, Nat>, +i: Nat) -> Bool:
  match z:
    case None{}:
      True{}
    case Some{x}:
      Nat.is_lt(x, i)

def wk_id(e: Pr.Ent) -> Nat:
  match e:
    case Pr.Ent{i, bs}:
      i

def wk_below(xs: List<&2, Nat>, +i: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(Nat.is_lt(x, i), wk_below(t, i))

def wk_fresh.at(b: Bool, e: Pr.Ent, rest: List<&2, Pr.Ent>) -> List<&2, Pr.Ent>:
  match b:
    case True{}:
      e <> rest
    case False{}:
      rest

def wk_fresh(es: List<&2, Pr.Ent>, +z: Maybe<&2, Nat>, +ids: List<&2, Nat>) -> List<&2, Pr.Ent>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> t:
      +i = wk_id(e)
      wk_fresh.at(Bool.and(wk_after(z, i), wk_below(ids, i)), e, wk_fresh(t, z, i <> ids))

def wk_same(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a:
    case None{}:
      match b:
        case None{}:
          True{}
        case Some{y}:
          False{}
    case Some{x}:
      match b:
        case None{}:
          False{}
        case Some{y}:
          Nat.is_eq(x, y)

def wk_holds(r: Nat, at: Maybe<&2, Nat>, z: Maybe<&2, Nat>) -> Bool:
  Bool.or(Nat.is_eq(r, 0n), wk_same(at, z))

def wk_spell_at(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def wk_spell_out(o: Pr.Out) -> String:
  match o:
    case Pr.Read{w, r, z}:
      Wr.put_nat(0n, Wr.put_nat(w, Wr.put_nat(r, wk_spell_at(z, ""))))
    case Pr.Again{}:
      Wr.put_nat(1n, "")

def wk_num(x: Pr.Act) -> Nat:
  match x:
    case Pr.ARes{m, r}:
      Pr.act(m, r)
    case Pr.ANote{f}:
      Pr.note(f)

def wk_nums(xs: List<&2, Pr.Act>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      wk_num(x) <> wk_nums(t)

def wk_done(st: wk.S) -> wk.S & String:
  match st:
    case wk.S{+a, p, +r, +z}:
      (wk.S{a, p, r, z}, wk_spell_out(Pr.Read{Pr.work(wk_nums(a)), r, z}))

def wk_seen(st: wk.S, n: Nat) -> wk.S:
  match st:
    case wk.S{a, p, r, z}:
      wk.S{a, p, Nat.add(r, n), z}

def wk_view(b: Bool, +es: List<&2, Pr.Ent>, st: wk.S) -> wk.S & String:
  match b:
    case True{}:
      wk_done(wk_seen(wk_reads(es, st), List.length(&2, Pr.Ent, es)))
    case False{}:
      (wk_start(), wk_spell_out(Pr.Again{}))

def wk_next(st: wk.S, e: Pr.Ev) -> wk.S & String:
  match st:
    case wk.S{a, p, +r, +z}:
      match e:
        case Pr.View{at, es}:
          wk_view(wk_holds(r, at, z), es, wk.S{a, p, r, z})
        case Pr.Page{es}:
          wk_done(wk_reads(wk_fresh(es, z, Nil{}), wk.S{a, p, r, z}))
        case Pr.Note{x}:
          wk_done(wk.S{List.append(&2, Pr.Act, a, [Pr.ANote{x}]), p, r, z})

def wk_spec(evs: List<&2, Pr.Ev>, r: wk.S & String) -> List<&2, String>:
  match evs:
    case Nil{}:
      (st, out) = r
      [out]
    case e <> t:
      (st, out) = r
      out <> wk_spec(t, wk_next(st, e))

def wk_spell_blk(b: Pr.Blk, rest: String) -> String:
  match b:
    case Pr.Call{k, f}:
      Wr.put_nat(0n, Wr.put_nat(k, Wr.put_nat(f, rest)))
    case Pr.Res{k, f}:
      Wr.put_nat(1n, Wr.put_nat(k, Wr.put_nat(f, rest)))
    case Pr.Txt{}:
      Wr.put_nat(2n, rest)
    case Pr.Think{}:
      Wr.put_nat(3n, rest)
    case Pr.User{}:
      Wr.put_nat(4n, rest)
    case Pr.Sys{}:
      Wr.put_nat(5n, rest)

def wk_spell_ent(e: Pr.Ent, rest: String) -> String:
  match e:
    case Pr.Ent{i, bs}:
      Wr.put_nat(i, Wr.put_list(~Pr.Blk, ~wk_spell_blk, bs, rest))

def wk_spell_ev(e: Pr.Ev, rest: String) -> String:
  match e:
    case Pr.View{at, es}:
      Wr.put_nat(0n, wk_spell_at(at, Wr.put_list(~Pr.Ent, ~wk_spell_ent, es, rest)))
    case Pr.Page{es}:
      Wr.put_nat(1n, Wr.put_list(~Pr.Ent, ~wk_spell_ent, es, rest))
    case Pr.Note{x}:
      Wr.put_nat(2n, Wr.put_nat(x, rest))

def wk_spell_step(r: Pr.Led & Pr.Out) -> FW.St & String:
  (l, o) = r
  (FW.Live{l}, wk_spell_out(o))

def wk_reply(r: FW.St & String) -> String:
  (st, out) = r
  out

def wk_blk_fits(b: Pr.Blk) -> Bool:
  match b:
    case Pr.Call{k, f}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(f))
    case Pr.Res{k, f}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(f))
    case Pr.Txt{}:
      True{}
    case Pr.Think{}:
      True{}
    case Pr.User{}:
      True{}
    case Pr.Sys{}:
      True{}

def wk_blks_fit(bs: List<&2, Pr.Blk>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> t:
      Bool.and(wk_blk_fits(b), wk_blks_fit(t))

def wk_ent_fits(e: Pr.Ent) -> Bool:
  match e:
    case Pr.Ent{i, +bs}:
      Bool.and(LawsBase.wire_fits(i), Bool.and(LawsBase.wire_fits(List.length(&2, Pr.Blk, bs)), wk_blks_fit(bs)))

def wk_ents_fit(es: List<&2, Pr.Ent>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(wk_ent_fits(e), wk_ents_fit(t))

def wk_ev_fits(e: Pr.Ev) -> Bool:
  match e:
    case Pr.View{at, +es}:
      Bool.and(LawsBase.core_mfits(at), Bool.and(LawsBase.wire_fits(List.length(&2, Pr.Ent, es)), wk_ents_fit(es)))
    case Pr.Page{+es}:
      Bool.and(LawsBase.wire_fits(List.length(&2, Pr.Ent, es)), wk_ents_fit(es))
    case Pr.Note{x}:
      LawsBase.wire_fits(x)

def wk_evs_fit(evs: List<&2, Pr.Ev>) -> Bool:
  match evs:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(wk_ev_fits(e), wk_evs_fit(t))

def wk_run(evs: List<&2, Pr.Ev>, r: FW.St & String) -> List<&2, String>:
  match evs:
    case Nil{}:
      (st, out) = r
      [out]
    case e <> t:
      (st, out) = r
      out <> wk_run(t, FW.step(st, wk_spell_ev(e, "")))

def wk_feed(ins: List<&2, String>, r: FW.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> wk_feed(t, FW.step(st, i))

law prior_entry_answers:
  for +m: Maybe<&2, Pr.Last>
  for h: {pe_fits(m) == True{} : Bool}
  {FW.ffi(pe_spell_req(m)) == pe_answer(m) : String}

law prior_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FW.ffi(s)) == False{} : Bool}
  exs m: Maybe<&2, Pr.Last>
  {(s, pe_fits(m)) == (pe_spell_req(m), True{}) : String & Bool}

law prior_entry_refuses_malformed:
  for +s: String
  for err: {LawsBase.wire_opens_err(FW.ffi(s)) == True{} : Bool}
  {FW.ffi(s) == Wr.err("work: malformed request") : String}

law prior_entry_example:
  {[FW.ffi("0,"), FW.ffi("1,T2,5,"), FW.ffi("1,F2,5,"), FW.ffi("1,TT2,5,"), FW.ffi("1,T2,5,x")] == ["0,", "1,2,5,", "0,", Wr.err("work: malformed request"), Wr.err("work: malformed request")] : List<&2, String>}

law prior_req_fits_example:
  {[pe_fits(None{}), pe_fits(Some{Pr.Last{True{}, 2n, 5n}})] == [True{}, True{}] : List<&2, Bool>}

law work_entry_open:
  {FW.open("") == (FW.Live{Pr.Led{Nil{}, Nil{}, 0n, None{}}}, "") : FW.St & String}

law work_entry_open_refused:
  for +s: String
  for h: {String.is_empty(s) == False{} : Bool}
  {FW.open(s) == (FW.Shut{}, Wr.err("work: the open takes no input")) : FW.St & String}

law work_entry_shut:
  for +s: String
  {FW.step(FW.Shut{}, s) == (FW.Shut{}, Wr.err("work: the open was refused")) : FW.St & String}

law work_entry_answers:
  for +l: Pr.Led
  for +e: Pr.Ev
  for h: {wk_ev_fits(e) == True{} : Bool}
  {FW.step(FW.Live{l}, wk_spell_ev(e, "")) == wk_spell_step(Pr.next(l, e)) : FW.St & String}

law work_entry_reads_only_events:
  for +l: Pr.Led
  for +s: String
  for ok: {LawsBase.wire_opens_err(wk_reply(FW.step(FW.Live{l}, s))) == False{} : Bool}
  exs e: Pr.Ev
  {(s, wk_ev_fits(e)) == (wk_spell_ev(e, ""), True{}) : String & Bool}

law work_entry_refused_keeps:
  for +l: Pr.Led
  for +s: String
  for err: {LawsBase.wire_opens_err(wk_reply(FW.step(FW.Live{l}, s))) == True{} : Bool}
  {FW.step(FW.Live{l}, s) == (FW.Live{l}, Wr.err("work: malformed event")) : FW.St & String}

law work_entry_history:
  for +evs: List<&2, Pr.Ev>
  for h: {wk_evs_fit(evs) == True{} : Bool}
  {wk_run(evs, FW.open("")) == wk_spec(evs, (wk_start(), "")) : List<&2, String>}

law work_act_apart:
  for +m: Maybe<&2, Nat>
  for +c: Nat
  for +d: Nat
  for +r: Nat
  for +x: Nat
  {Nat.is_eq(Pr.act(m, r), Pr.act(m, x)) == Nat.is_eq(r, x) : Bool} & {Nat.is_eq(Pr.act(Some{c}, r), Pr.act(Some{d}, r)) == Nat.is_eq(c, d) : Bool} & {Nat.is_eq(Pr.act(None{}, r), Pr.act(Some{c}, r)) == False{} : Bool}

law work_act_one:
  for +a: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +x: Nat
  for +y: Nat
  {Nat.is_eq(Pr.act(a, x), Pr.act(b, y)) == Bool.and(wk_same(a, b), Nat.is_eq(x, y)) : Bool}

law work_note_apart:
  for +m: Maybe<&2, Nat>
  for +r: Nat
  for +x: Nat
  for +y: Nat
  {Nat.is_eq(Pr.note(x), Pr.note(y)) == Nat.is_eq(x, y) : Bool} & {Nat.is_eq(Pr.note(x), Pr.act(m, r)) == False{} : Bool}

law work_entry_example:
  {wk_feed(["0,0,1,1,3,0,7,11,2,1,7,13,", "2,99,", "2,99,", "0,1,1,1,2,2,0,8,11,1,8,13,", "0,1,2,1,3,2,0,9,11,1,9,14,", "0,1,7,0,", "0,0,1,1,3,0,7,11,2,1,7,13,", "1,2,1,0,13,2,0,7,12,1,7,14,", "3,", "2,5,x"], FW.open("")) == ["", "0,1,1,1,1,", "0,2,1,1,1,", "0,2,1,1,1,", "0,2,2,1,2,", "0,3,3,1,3,", "1,", "0,1,1,1,1,", "0,2,1,1,13,", Wr.err("work: malformed event"), Wr.err("work: malformed event")] : List<&2, String>}

law work_spell_example:
  {[wk_spell_ev(Pr.View{None{}, [Pr.Ent{1n, [Pr.Call{7n, 11n}, Pr.Txt{}, Pr.Res{7n, 13n}]}]}, ""), wk_spell_ev(Pr.Page{[Pr.Ent{4n, [Pr.User{}, Pr.Sys{}, Pr.Think{}]}]}, ""), wk_spell_ev(Pr.Note{99n}, "")] == ["0,0,1,1,3,0,7,11,2,1,7,13,", "1,1,4,3,4,5,3,", "2,99,"] : List<&2, String>}

law work_ev_fits_example:
  {wk_evs_fit([Pr.View{Some{1n}, [Pr.Ent{2n, [Pr.Call{7n, 11n}, Pr.Res{7n, 13n}]}]}, Pr.Page{Nil{}}, Pr.Note{99n}]) == True{} : Bool}
