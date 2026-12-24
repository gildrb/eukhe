import Base
import ../bend/gateway_answer.bend as Ga
import ../bend/gateway_report.bend as Gr
import ../bend/ffi_gateway_report.bend as FGr
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./gateway_answer.bend as GatewayAnswer

def gr_kept(a: Ga.Answer) -> Bool:
  match a:
    case Ga.ANone{}:
      False{}
    case Ga.AText{t}:
      True{}
    case Ga.AFailed{t}:
      True{}
    case Ga.AStopped{}:
      False{}

def gr_no_stop(a: Ga.Answer) -> Bool:
  match a:
    case Ga.ANone{}:
      True{}
    case Ga.AText{t}:
      True{}
    case Ga.AFailed{t}:
      True{}
    case Ga.AStopped{}:
      False{}

def gr_last(h: Ga.Answer, a: Ga.Answer) -> Ga.Answer:
  match a:
    case Ga.ANone{}:
      h
    case Ga.AText{t}:
      Ga.AText{t}
    case Ga.AFailed{t}:
      Ga.AFailed{t}
    case Ga.AStopped{}:
      Ga.AStopped{}

def gr_w_answer(a: Ga.Answer, rest: String) -> String:
  match a:
    case Ga.ANone{}:
      Wr.put_nat(0n, rest)
    case Ga.AText{t}:
      Wr.put_nat(1n, Wr.put_str(t, rest))
    case Ga.AFailed{t}:
      Wr.put_nat(2n, Wr.put_str(t, rest))
    case Ga.AStopped{}:
      Wr.put_nat(3n, rest)

def gr_w_end(e: Gr.End, rest: String) -> String:
  match e:
    case Gr.ENone{}:
      Wr.put_nat(0n, rest)
    case Gr.ERun{w, l}:
      Wr.put_nat(1n, Wr.put_bool(w, GatewayAnswer.ga_w_maybe(l, rest)))

def gr_w_req(q: FGr.Req, rest: String) -> String:
  match q:
    case FGr.Req{h, a, e}:
      gr_w_answer(h, gr_w_answer(a, gr_w_end(e, rest)))

def gr_w_reply(o: Gr.Out) -> String:
  match o:
    case Gr.Out{h, s}:
      gr_w_answer(h, gr_w_answer(s, ""))

def gr_fit_answer(a: Ga.Answer) -> Bool:
  match a:
    case Ga.ANone{}:
      True{}
    case Ga.AText{t}:
      LawsBase.wire_fits(String.length(t))
    case Ga.AFailed{t}:
      LawsBase.wire_fits(String.length(t))
    case Ga.AStopped{}:
      True{}

def gr_fit_end(e: Gr.End) -> Bool:
  match e:
    case Gr.ENone{}:
      True{}
    case Gr.ERun{w, l}:
      GatewayAnswer.ga_fit_maybe(l)

def gr_fit(q: FGr.Req) -> Bool:
  match q:
    case FGr.Req{h, a, e}:
      Bool.and(gr_fit_answer(h), Bool.and(gr_fit_answer(a), gr_fit_end(e)))

def gr_step(q: FGr.Req) -> Gr.Out:
  match q:
    case FGr.Req{h, a, e}:
      Gr.step(h, a, e)

law gateway_report_stop:
  for h: Ga.Answer
  for e: Gr.End
  {Gr.step(h, Ga.AStopped{}, e) == Gr.Out{Ga.ANone{}, Ga.AStopped{}} : Gr.Out}

law gateway_report_holds:
  for h: Ga.Answer
  for +a: Ga.Answer
  for k: {gr_kept(a) == True{} : Bool}
  {Gr.step(h, a, Gr.ENone{}) == Gr.Out{a, Ga.ANone{}} : Gr.Out}

law gateway_report_keeps:
  for +h: Ga.Answer
  {Gr.step(h, Ga.ANone{}, Gr.ENone{}) == Gr.Out{h, Ga.ANone{}} : Gr.Out}

law gateway_report_waits:
  for +h: Ga.Answer
  for +a: Ga.Answer
  for l: Maybe<&2, String>
  for ns: {gr_no_stop(a) == True{} : Bool}
  {Gr.step(h, a, Gr.ERun{True{}, l}) == Gr.Out{gr_last(h, a), Ga.ANone{}} : Gr.Out}

law gateway_report_reports:
  for +h: Ga.Answer
  for +a: Ga.Answer
  for +l: Maybe<&2, String>
  for ns: {gr_no_stop(a) == True{} : Bool}
  for none: {GatewayAnswer.ga_no_reason(l) == True{} : Bool}
  {Gr.step(h, a, Gr.ERun{False{}, l}) == Gr.Out{Ga.ANone{}, gr_last(h, a)} : Gr.Out}

law gateway_report_text_left:
  for +h: Ga.Answer
  for +a: Ga.Answer
  for +t: String
  for +g: GatewayAnswer.GaText
  for last: {gr_last(h, a) == Ga.AText{t} : Ga.Answer}
  for well: {GatewayAnswer.ga_well(g, True{}) == True{} : Bool}
  for some: {GatewayAnswer.ga_has_word(g) == True{} : Bool}
  {Gr.step(h, a, Gr.ERun{False{}, Some{GatewayAnswer.ga_spell(g)}}) == Gr.Out{Ga.ANone{}, Ga.AText{String.append(t, String.append("\n\nLeft: ", String.join(GatewayAnswer.ga_words_of(g), " ")))}} : Gr.Out}

law gateway_report_failed_left:
  for +h: Ga.Answer
  for +a: Ga.Answer
  for +r: String
  for +g: GatewayAnswer.GaText
  for last: {gr_last(h, a) == Ga.AFailed{r} : Ga.Answer}
  for well: {GatewayAnswer.ga_well(g, True{}) == True{} : Bool}
  for some: {GatewayAnswer.ga_has_word(g) == True{} : Bool}
  {Gr.step(h, a, Gr.ERun{False{}, Some{GatewayAnswer.ga_spell(g)}}) == Gr.Out{Ga.ANone{}, Ga.AFailed{String.append(r, String.append("\nLeft: ", String.join(GatewayAnswer.ga_words_of(g), " ")))}} : Gr.Out}

law gateway_report_silent:
  for l: Maybe<&2, String>
  for l2: Maybe<&2, String>
  {[Gr.step(Ga.ANone{}, Ga.ANone{}, Gr.ERun{False{}, l}), Gr.step(Ga.AStopped{}, Ga.ANone{}, Gr.ERun{False{}, l2})] == [Gr.Out{Ga.ANone{}, Ga.ANone{}}, Gr.Out{Ga.ANone{}, Ga.AStopped{}}] : List<&2, Gr.Out>}

law gateway_report_example:
  {[Gr.step(Ga.ANone{}, Ga.AText{"Started the build."}, Gr.ENone{}), Gr.step(Ga.AText{"Started the build."}, Ga.AFailed{"overloaded"}, Gr.ENone{}), Gr.step(Ga.AFailed{"overloaded"}, Ga.ANone{}, Gr.ENone{}), Gr.step(Ga.AFailed{"overloaded"}, Ga.ANone{}, Gr.ERun{True{}, None{}}), Gr.step(Ga.AFailed{"overloaded"}, Ga.AText{"Built and pushed."}, Gr.ENone{}), Gr.step(Ga.AText{"Built and pushed."}, Ga.ANone{}, Gr.ERun{False{}, Some{" the\n release  notes "}}), Gr.step(Ga.AText{"x"}, Ga.AStopped{}, Gr.ERun{True{}, None{}}), Gr.step(Ga.AFailed{"down"}, Ga.ANone{}, Gr.ERun{False{}, Some{" \t"}}), Gr.step(Ga.AFailed{"down"}, Ga.ANone{}, Gr.ERun{False{}, Some{"docs"}})] == [Gr.Out{Ga.AText{"Started the build."}, Ga.ANone{}}, Gr.Out{Ga.AFailed{"overloaded"}, Ga.ANone{}}, Gr.Out{Ga.AFailed{"overloaded"}, Ga.ANone{}}, Gr.Out{Ga.AFailed{"overloaded"}, Ga.ANone{}}, Gr.Out{Ga.AText{"Built and pushed."}, Ga.ANone{}}, Gr.Out{Ga.ANone{}, Ga.AText{"Built and pushed.\n\nLeft: the release notes"}}, Gr.Out{Ga.ANone{}, Ga.AStopped{}}, Gr.Out{Ga.ANone{}, Ga.AFailed{"down"}}, Gr.Out{Ga.ANone{}, Ga.AFailed{"down\nLeft: docs"}}] : List<&2, Gr.Out>}

law gateway_report_entry_answers:
  for +q: FGr.Req
  for h: {gr_fit(q) == True{} : Bool}
  {FGr.ffi(gr_w_req(q, "")) == gr_w_reply(gr_step(q)) : String}

law gateway_report_entry_reads:
  for +q: FGr.Req
  for +rest: String
  for h: {gr_fit(q) == True{} : Bool}
  {FGr.get_req(gr_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FGr.Req>}

law gateway_report_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FGr.ffi(s)) == False{} : Bool}
  exs q: FGr.Req
  {s == gr_w_req(q, "") : String} & {gr_fit(q) == True{} : Bool}

law gateway_report_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FGr.ffi(s)) == True{} : Bool}
  {FGr.ffi(s) == Wr.err("gateway_report: malformed request") : String}

law gateway_report_entry_example:
  {[FGr.ffi("0,1,2,hi0,"), FGr.ffi("1,2,hi0,1,T0,"), FGr.ffi("1,2,hi0,1,F1,4,todo"), FGr.ffi("2,4,down3,0,"), FGr.ffi("4,0,0,"), FGr.ffi("0,0,2,"), FGr.ffi("0,0,0,x")] == ["1,2,hi0,", "1,2,hi0,", "0,1,14,hi\n\nLeft: todo", "0,3,", Wr.err("gateway_report: malformed request"), Wr.err("gateway_report: malformed request"), Wr.err("gateway_report: malformed request")] : List<&2, String>}
