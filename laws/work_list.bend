import Base
import ../bend/work_list.bend as Wl
import ../bend/ffi_work_list.bend as FWl
import ../bend/wire.bend as Wr
import ../spec/agents/work_list.bend as S
import ./base.bend as LawsBase

def sp_w_bools(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      Wr.put_bool(x, sp_w_bools(t, rest))

def sp_w_req(+done: List<&2, Bool>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Bool, done), sp_w_bools(done, rest))

def sp_fit_req(done: List<&2, Bool>) -> Bool:
  LawsBase.wire_fits(List.length(&2, Bool, done))

def sp_w_reply(o: Wl.Outcome) -> String:
  match o:
    case Wl.Finished{}:
      Wr.put_nat(0n, "")
    case Wl.Stopped{xs}:
      Wr.put_nat(1n, Wr.put_list(~Nat, ~Wr.put_nat, xs, ""))

law work_list_finished_exactly_all_done:
  for +done: List<&2, Bool>
  {S.finished(Wl.outcome(done)) == S.all_done(done) : Bool}

law work_list_left_exactly_open:
  for +done: List<&2, Bool>
  for +k: Nat
  {S.member(k, S.left(Wl.outcome(done))) == S.open_at(done, k) : Bool}

law work_list_left_in_order:
  for +done: List<&2, Bool>
  {S.ascending(S.left(Wl.outcome(done))) == True{} : Bool}

law work_list_example:
  {[Wl.outcome([]), Wl.outcome([True{}, True{}]), Wl.outcome([True{}, False{}, True{}, False{}])] == [Wl.Finished{}, Wl.Finished{}, Wl.Stopped{[1n, 3n]}] : List<&2, Wl.Outcome>}

law work_list_entry_is_model:
  for +done: List<&2, Bool>
  for h: {sp_fit_req(done) == True{} : Bool}
  {FWl.ffi(sp_w_req(done, "")) == sp_w_reply(Wl.outcome(done)) : String}

law work_list_entry_reads:
  for +done: List<&2, Bool>
  for +rest: String
  for h: {sp_fit_req(done) == True{} : Bool}
  {FWl.get_req(sp_w_req(done, rest)) == Wr.Got{done, rest} : Wr.Dec<List<&2, Bool>>}

law work_list_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FWl.ffi(s)) == False{} : Bool}
  exs done: List<&2, Bool>
  {s == sp_w_req(done, "") : String} & {sp_fit_req(done) == True{} : Bool}

law work_list_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FWl.ffi(s)) == True{} : Bool}
  {FWl.ffi(s) == Wr.err("work_list: malformed request") : String}

law work_list_entry_example:
  {[FWl.ffi("0,"), FWl.ffi("2,TT"), FWl.ffi("4,TFTF"), FWl.ffi("1,X"), FWl.ffi("1,TT")] == ["0,", "0,", "1,2,1,3,", Wr.err("work_list: malformed request"), Wr.err("work_list: malformed request")] : List<&2, String>}
