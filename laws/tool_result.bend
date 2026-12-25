import Base
import ../bend/tool_result.bend as Tr
import ../bend/ffi_tool_result.bend as FTr
import ../bend/wire.bend as Wr
import ../spec/harness/tool_result.bend as S
import ./base.bend as LawsBase

def sp_w_bools(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      Wr.put_bool(x, sp_w_bools(t, rest))

def sp_w_req(q: FTr.Req, rest: String) -> String:
  match q:
    case FTr.Req{e, +ks}:
      Wr.put_bool(e, Wr.put_nat(List.length(&2, Bool, ks), sp_w_bools(ks, rest)))

def sp_fit_req(q: FTr.Req) -> Bool:
  match q:
    case FTr.Req{e, ks}:
      LawsBase.wire_fits(List.length(&2, Bool, ks))

def sp_w_outs(os: List<&2, Tr.Out>, rest: String) -> String:
  match os:
    case Nil{}:
      rest
    case o <> t:
      match o:
        case Tr.Keep{}:
          Wr.put_nat(0n, sp_w_outs(t, rest))
        case Tr.Omit{l}:
          Wr.put_nat(1n, Wr.put_str(l, sp_w_outs(t, rest)))

def sp_w_reply(q: FTr.Req) -> String:
  match q:
    case FTr.Req{e, ks}:
      +p = Tr.plan(e, ks)
      Wr.put_nat(List.length(&2, Tr.Out, p), sp_w_outs(p, ""))

law tool_result_spec:
  for +err: Bool
  for +bs: List<&2, Tr.Blk>
  {Tr.sent(err, bs) == S.sent(err, bs) : List<&2, Tr.Blk>}

law tool_result_error_text_only:
  for +bs: List<&2, Tr.Blk>
  {S.all_text(Tr.sent(True{}, bs)) == True{} : Bool}

law tool_result_success_keeps:
  for +bs: List<&2, Tr.Blk>
  {Tr.sent(False{}, bs) == bs : List<&2, Tr.Blk>}

law tool_result_error_keeps_text:
  for +pre: List<&2, Tr.Blk>
  for +s: String
  for +post: List<&2, Tr.Blk>
  {Tr.sent(True{}, List.append(&2, Tr.Blk, pre, Tr.Txt{s} <> post)) == List.append(&2, Tr.Blk, Tr.sent(True{}, pre), Tr.Txt{s} <> Tr.sent(True{}, post)) : List<&2, Tr.Blk>}

law tool_result_error_image_line:
  for +pre: List<&2, Tr.Blk>
  for +i: Nat
  for +post: List<&2, Tr.Blk>
  {Tr.sent(True{}, List.append(&2, Tr.Blk, pre, Tr.Pic{i} <> post)) == List.append(&2, Tr.Blk, Tr.sent(True{}, pre), Tr.Txt{S.line()} <> Tr.sent(True{}, post)) : List<&2, Tr.Blk>}

law tool_result_count:
  for +err: Bool
  for +bs: List<&2, Tr.Blk>
  {List.length(&2, Tr.Blk, Tr.sent(err, bs)) == List.length(&2, Tr.Blk, bs) : Nat}

law tool_result_plan_one_each:
  for +err: Bool
  for +ks: List<&2, Bool>
  {List.length(&2, Tr.Out, Tr.plan(err, ks)) == List.length(&2, Bool, ks) : Nat}

law tool_result_example:
  {(Tr.sent(True{}, [Tr.Txt{"failed"}, Tr.Pic{0n}]), Tr.sent(False{}, [Tr.Txt{"failed"}, Tr.Pic{0n}])) == ([Tr.Txt{"failed"}, Tr.Txt{"[image omitted: error result]"}], [Tr.Txt{"failed"}, Tr.Pic{0n}]) : List<&2, Tr.Blk> & List<&2, Tr.Blk>}

law tool_result_entry_is_model:
  for +q: FTr.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FTr.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law tool_result_entry_reads:
  for +q: FTr.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FTr.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FTr.Req>}

law tool_result_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTr.ffi(s)) == False{} : Bool}
  exs r: FTr.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law tool_result_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FTr.ffi(s)) == True{} : Bool}
  {FTr.ffi(s) == Wr.err("tool_result: malformed request") : String}

law tool_result_entry_example:
  {[FTr.ffi("T2,FT"), FTr.ffi("F2,FT"), FTr.ffi("T0,"), FTr.ffi("X0,"), FTr.ffi("T1,Fx")] == ["2,0,1,29,[image omitted: error result]", "2,0,0,", "0,", Wr.err("tool_result: malformed request"), Wr.err("tool_result: malformed request")] : List<&2, String>}

law tool_result_plan_error_image:
  for +pre: List<&2, Bool>
  for +post: List<&2, Bool>
  {Tr.plan(True{}, List.append(&2, Bool, pre, True{} <> post)) == List.append(&2, Tr.Out, Tr.plan(True{}, pre), Tr.Omit{S.line()} <> Tr.plan(True{}, post)) : List<&2, Tr.Out>}

law tool_result_plan_text_keeps:
  for +err: Bool
  for +pre: List<&2, Bool>
  for +post: List<&2, Bool>
  {Tr.plan(err, List.append(&2, Bool, pre, False{} <> post)) == List.append(&2, Tr.Out, Tr.plan(err, pre), Tr.Keep{} <> Tr.plan(err, post)) : List<&2, Tr.Out>}

law tool_result_plan_success_image:
  for +pre: List<&2, Bool>
  for +post: List<&2, Bool>
  {Tr.plan(False{}, List.append(&2, Bool, pre, True{} <> post)) == List.append(&2, Tr.Out, Tr.plan(False{}, pre), Tr.Keep{} <> Tr.plan(False{}, post)) : List<&2, Tr.Out>}

law tool_result_entry_images_example:
  {[FTr.ffi("T2,TT"), FTr.ffi("T3,FTT"), FTr.ffi("F2,TT")] == ["2,1,29,[image omitted: error result]1,29,[image omitted: error result]", "3,0,1,29,[image omitted: error result]1,29,[image omitted: error result]", "2,0,0,"] : List<&2, String>}
