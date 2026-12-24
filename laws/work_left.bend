import Base
import ../bend/progress.bend as Pg
import ../bend/work_left.bend as Wl
import ../bend/ffi_work_left.bend as FWl
import ../bend/wire.bend as Wr
import ../spec/agents/work_left.bend as SpL
import ./base.bend as LawsBase

law work_left_continues_iff_left:
  for +f: Wl.Facts
  {SpL.continues(Wl.decide(f)) == SpL.continue_due(f) : Bool}

law work_left_asks_iff_unread:
  for +f: Wl.Facts
  {SpL.asks(Wl.decide(f)) == SpL.ask_due(f) : Bool}

law work_left_continue_costs_one_step:
  for +f: Wl.Facts
  {SpL.steps_before(f, Wl.decide(f)) == SpL.left_of(f) : Nat}

law work_left_example:
  {[Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Go{1n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Go{0n}, 3n, Wl.Unread{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Go{0n}, 3n, Wl.Finished{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Go{0n}, 3n, Wl.Unjudged{}}), Wl.decide(Wl.Facts{True{}, False{}, True{}, True{}, Pg.Go{0n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, True{}, True{}, True{}, Pg.Go{0n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, False{}, False{}, True{}, Pg.Go{0n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, False{}, Pg.Go{0n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Stop{3n}, 3n, Wl.Left{}}), Wl.decide(Wl.Facts{False{}, False{}, True{}, True{}, Pg.Go{0n}, 0n, Wl.Left{}})] == [Wl.Continue{2n}, Wl.Ask{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}, Wl.Yield{}] : List<&2, Wl.Step>}

def wl_fits(f: Wl.Facts) -> Bool:
  match f:
    case Wl.Facts{d, q, a, b, s, n, r}:
      match s:
        case Pg.Go{k}:
          Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(k))
        case Pg.Stop{k}:
          Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(k))
        case Pg.Steer{k}:
          False{}

law work_left_entry_answers:
  for +f: Wl.Facts
  for fits: {wl_fits(f) == True{} : Bool}
  {FWl.ffi(SpL.w_req(f, "")) == SpL.w_step(Wl.decide(f), "") : String}

law work_left_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FWl.ffi(s)) == False{} : Bool}
  exs f: Wl.Facts
  {s == SpL.w_req(f, "") : String} & {wl_fits(f) == True{} : Bool}

law work_left_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FWl.ffi(s)) == True{} : Bool}
  {FWl.ffi(s) == Wr.err("work_left: malformed request") : String}

law work_left_entry_left_over:
  for +f: Wl.Facts
  for fits: {wl_fits(f) == True{} : Bool}
  for +ch: Char
  for +t: String
  {FWl.ffi(SpL.w_req(f, SCon{ch, t})) == Wr.err("work_left: malformed request") : String}

law work_left_entry_steer:
  for +d: Bool
  for +q: Bool
  for +a: Bool
  for +b: Bool
  for +k: Nat
  for +n: Nat
  for +r: Wl.Reading
  for +rest: String
  {FWl.ffi(SpL.w_req(Wl.Facts{d, q, a, b, Pg.Steer{k}, n, r}, rest)) == Wr.err("work_left: malformed request") : String}

law work_left_entry_example:
  {[FWl.ffi("FFTT0,1,3,2,"), FWl.ffi("FFTT0,0,3,0,"), FWl.ffi("FFTT0,0,3,1,"), FWl.ffi("TFTT0,0,3,2,"), FWl.ffi("FFTT1,3,3,2,"), FWl.ffi("FFTT2,0,3,2,"), FWl.ffi("FFTT0,0,3,4,"), FWl.ffi("XFTT0,0,3,2,"), FWl.ffi("FFTT0,0,3,"), FWl.ffi("FFTT0,0,3,2,x")] == ["0,2,", "2,", "1,", "1,", "1,", Wr.err("work_left: malformed request"), Wr.err("work_left: malformed request"), Wr.err("work_left: malformed request"), Wr.err("work_left: malformed request"), Wr.err("work_left: malformed request")] : List<&2, String>}
