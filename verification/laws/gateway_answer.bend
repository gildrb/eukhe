import Base
import ../bend/gateway_answer.bend as Ga
import ../bend/ffi_gateway_answer.bend as FGa
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ga_ws() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def ga_ws_in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), ga_ws_in(x, rest))

def ga_white(c: Char) -> Bool:
  ga_ws_in(Char.to_u32(c), ga_ws())

def ga_empty(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ga_white(c), ga_empty(t))

def ga_dense(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(ga_white(c)), ga_dense(t))

def ga_word(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      ga_dense(SCon{c, t})

def ga_filled(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      True{}

type GaText is Data:
  GaEnd{gap: String}
  GaWord{gap: String, word: String, more: GaText}

def ga_spell(t: GaText) -> String:
  match t:
    case GaEnd{g}:
      g
    case GaWord{g, w, m}:
      String.append(g, String.append(w, ga_spell(m)))

def ga_words_of(t: GaText) -> List<&2, String>:
  match t:
    case GaEnd{g}:
      Nil{}
    case GaWord{g, w, m}:
      w <> ga_words_of(m)

def ga_has_word(t: GaText) -> Bool:
  match t:
    case GaEnd{g}:
      False{}
    case GaWord{g, w, m}:
      True{}

def ga_gap(first: Bool, +g: String) -> Bool:
  match first:
    case True{}:
      ga_empty(g)
    case False{}:
      Bool.and(ga_empty(g), ga_filled(g))

def ga_well(t: GaText, first: Bool) -> Bool:
  match t:
    case GaEnd{g}:
      ga_empty(g)
    case GaWord{g, w, m}:
      Bool.and(ga_gap(first, g), Bool.and(ga_word(w), ga_well(m, False{})))

def ga_settled(s: Ga.Stop) -> Bool:
  match s:
    case Ga.SStop{}:
      True{}
    case Ga.SLength{}:
      True{}
    case Ga.SError{}:
      False{}
    case Ga.SAborted{}:
      False{}
    case Ga.SToolUse{}:
      False{}

def ga_no_reason(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{r}:
      ga_empty(r)

def ga_w_stop(s: Ga.Stop) -> Nat:
  match s:
    case Ga.SStop{}:
      0n
    case Ga.SLength{}:
      1n
    case Ga.SError{}:
      2n
    case Ga.SAborted{}:
      3n
    case Ga.SToolUse{}:
      4n

def ga_w_maybe(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))

def ga_w_req(ev: Ga.Ev, rest: String) -> String:
  match ev:
    case Ga.EAgentEnd{a}:
      Wr.put_nat(0n, Wr.put_bool(a, rest))
    case Ga.EAssistant{s, ts, e}:
      Wr.put_nat(1n, Wr.put_nat(ga_w_stop(s), Wr.put_list(~String, ~Wr.put_str, ts, ga_w_maybe(e, rest))))
    case Ga.ETurnEnd{a, e}:
      Wr.put_nat(2n, Wr.put_bool(a, ga_w_maybe(e, rest)))
    case Ga.EOther{}:
      Wr.put_nat(3n, rest)

def ga_w_reply(a: Ga.Answer) -> String:
  match a:
    case Ga.ANone{}:
      Wr.put_nat(0n, "")
    case Ga.AText{t}:
      Wr.put_nat(1n, Wr.put_str(t, ""))
    case Ga.AFailed{t}:
      Wr.put_nat(2n, Wr.put_str(t, ""))
    case Ga.AStopped{}:
      Wr.put_nat(3n, "")

def ga_fit_strs(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(LawsBase.wire_fits(String.length(x)), ga_fit_strs(t))

def ga_fit_maybe(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      LawsBase.wire_fits(String.length(x))

def ga_fit(ev: Ga.Ev) -> Bool:
  match ev:
    case Ga.EAgentEnd{a}:
      True{}
    case Ga.EAssistant{s, +ts, e}:
      Bool.and(LawsBase.wire_fits(List.length(&2, String, ts)), Bool.and(ga_fit_strs(ts), ga_fit_maybe(e)))
    case Ga.ETurnEnd{a, e}:
      ga_fit_maybe(e)
    case Ga.EOther{}:
      True{}

law gateway_answer_run_end:
  {[Ga.answer(Ga.EAgentEnd{False{}}), Ga.answer(Ga.EAgentEnd{True{}})] == [Ga.AFailed{"the turn ended before the model answered. Send /status to see the model"}, Ga.ANone{}] : List<&2, Ga.Answer>}

law gateway_answer_text:
  for +s: Ga.Stop
  for +ts: List<&2, String>
  for e: Maybe<&2, String>
  for st: {ga_settled(s) == True{} : Bool}
  for full: {ga_empty(String.join(ts, "\n\n")) == False{} : Bool}
  {Ga.answer(Ga.EAssistant{s, ts, e}) == Ga.AText{String.join(ts, "\n\n")} : Ga.Answer}

law gateway_answer_blank:
  for +s: Ga.Stop
  for +ts: List<&2, String>
  for e: Maybe<&2, String>
  for st: {ga_settled(s) == True{} : Bool}
  for blank: {ga_empty(String.join(ts, "\n\n")) == True{} : Bool}
  {Ga.answer(Ga.EAssistant{s, ts, e}) == Ga.ANone{} : Ga.Answer}

law gateway_answer_failed_line:
  for ts: List<&2, String>
  for +t: GaText
  for +well: {ga_well(t, True{}) == True{} : Bool}
  for some: {ga_has_word(t) == True{} : Bool}
  {Ga.answer(Ga.EAssistant{Ga.SError{}, ts, Some{ga_spell(t)}}) == Ga.AFailed{String.join(ga_words_of(t), " ")} : Ga.Answer}

law gateway_answer_failed_blank:
  for ts: List<&2, String>
  for +e: Maybe<&2, String>
  for none: {ga_no_reason(e) == True{} : Bool}
  {Ga.answer(Ga.EAssistant{Ga.SError{}, ts, e}) == Ga.AFailed{"the model request failed"} : Ga.Answer}

law gateway_answer_aborted:
  for ts: List<&2, String>
  for e: Maybe<&2, String>
  {Ga.answer(Ga.EAssistant{Ga.SAborted{}, ts, e}) == Ga.AStopped{} : Ga.Answer}

law gateway_answer_tool_use:
  for ts: List<&2, String>
  for e: Maybe<&2, String>
  {Ga.answer(Ga.EAssistant{Ga.SToolUse{}, ts, e}) == Ga.ANone{} : Ga.Answer}

law gateway_answer_turn_failed:
  for +r: String
  {Ga.answer(Ga.ETurnEnd{False{}, Some{r}}) == Ga.answer(Ga.EAssistant{Ga.SError{}, [], Some{r}}) : Ga.Answer}

law gateway_answer_quiet:
  for e: Maybe<&2, String>
  {[Ga.answer(Ga.ETurnEnd{True{}, e}), Ga.answer(Ga.ETurnEnd{False{}, None{}}), Ga.answer(Ga.EOther{})] == [Ga.ANone{}, Ga.ANone{}, Ga.ANone{}] : List<&2, Ga.Answer>}

law gateway_answer_example:
  {[Ga.answer(Ga.EAgentEnd{False{}}), Ga.answer(Ga.EAgentEnd{True{}}), Ga.answer(Ga.ETurnEnd{False{}, Some{"worker\ncrashed"}}), Ga.answer(Ga.EAssistant{Ga.SError{}, [], Some{"No API key for provider: cloudflare-ai-gateway"}}), Ga.answer(Ga.ETurnEnd{True{}, None{}}), Ga.answer(Ga.EAssistant{Ga.SStop{}, ["a", " b  c "], None{}}), Ga.answer(Ga.EAssistant{Ga.SLength{}, [" ", "\n"], None{}}), Ga.answer(Ga.EAssistant{Ga.SError{}, [], Some{" \t"}}), Ga.answer(Ga.EAssistant{Ga.SAborted{}, ["x"], None{}}), Ga.answer(Ga.EAssistant{Ga.SToolUse{}, ["x"], None{}}), Ga.answer(Ga.ETurnEnd{False{}, None{}}), Ga.answer(Ga.EOther{})] == [Ga.AFailed{"the turn ended before the model answered. Send /status to see the model"}, Ga.ANone{}, Ga.AFailed{"worker crashed"}, Ga.AFailed{"No API key for provider: cloudflare-ai-gateway"}, Ga.ANone{}, Ga.AText{"a\n\n b  c "}, Ga.ANone{}, Ga.AFailed{"the model request failed"}, Ga.AStopped{}, Ga.ANone{}, Ga.ANone{}, Ga.ANone{}] : List<&2, Ga.Answer>}

law gateway_answer_entry_answers:
  for +ev: Ga.Ev
  for h: {ga_fit(ev) == True{} : Bool}
  {FGa.ffi(ga_w_req(ev, "")) == ga_w_reply(Ga.answer(ev)) : String}

law gateway_answer_entry_reads:
  for +ev: Ga.Ev
  for +rest: String
  for h: {ga_fit(ev) == True{} : Bool}
  {FGa.get_req(ga_w_req(ev, rest)) == Wr.Got{ev, rest} : Wr.Dec<Ga.Ev>}

law gateway_answer_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FGa.ffi(s)) == False{} : Bool}
  exs ev: Ga.Ev
  {s == ga_w_req(ev, "") : String} & {ga_fit(ev) == True{} : Bool}

law gateway_answer_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FGa.ffi(s)) == True{} : Bool}
  {FGa.ffi(s) == Wr.err("gateway_answer: malformed request") : String}

law gateway_answer_entry_example:
  {[FGa.ffi("0,F"), FGa.ffi("1,0,2,1,a1,b0,"), FGa.ffi("1,2,0,1,3,x\ny"), FGa.ffi("1,3,0,0,"), FGa.ffi("2,T0,"), FGa.ffi("3,"), FGa.ffi("4,"), FGa.ffi("1,5,0,0,"), FGa.ffi("3,x")] == [Wr.put_nat(2n, Wr.put_str("the turn ended before the model answered. Send /status to see the model", "")), "1,4,a\n\nb", "2,3,x y", "3,", "0,", "0,", Wr.err("gateway_answer: malformed request"), Wr.err("gateway_answer: malformed request"), Wr.err("gateway_answer: malformed request")] : List<&2, String>}
