import Base
import ../bend/overflow.bend as O
import ../bend/ffi_overflow.bend as FO
import ../bend/text_pat.bend as Tp
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./text_pat.bend as TextPat

def sp_s(s: String, rest: List<&2, Tp.It>) -> List<&2, Tp.It>:
  match s:
    case SNil{}:
      rest
    case SCon{c, t}:
      Tp.One{Tp.CLit{c}} <> sp_s(t, rest)

def sp_more(+c: Tp.Cls, rest: List<&2, Tp.It>) -> List<&2, Tp.It>:
  Tp.One{c} <> Tp.Star{c} <> rest

def sp_lits(xs: List<&2, String>) -> List<&2, List<&2, Tp.It>>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      sp_s(x, Nil{}) <> sp_lits(t)

def sp_anywhere(xs: List<&2, String>) -> Tp.Pat:
  Tp.Pat{False{}, sp_lits(xs)}

def sp_ctx(h: String) -> List<&2, List<&2, Tp.It>>:
  +hh = h
  [sp_s(String.append(hh, " of "), sp_more(Tp.CDigC{}, sp_s(" token", []))), sp_s(hh, Tp.Star{Tp.CSp{}} <> sp_s("(", sp_more(Tp.CDigC{}, sp_s(")", []))))]

def sp_overflow_pats() -> List<&2, Tp.Pat>:
  [
    sp_anywhere(["prompt is too long", "prompt too long"]),
    sp_anywhere(["prompt exceeds max length", "request_too_large", "input is too long for requested model", "exceeds the context window"]),
    Tp.Pat{False{}, List.concat(&2, List<&2, Tp.It>, [sp_ctx("exceeds maximum context length"), sp_ctx("exceeds the maximum context length"), sp_ctx("exceeds models maximum context length"), sp_ctx("exceeds the models maximum context length"), sp_ctx("exceeds model's maximum context length"), sp_ctx("exceeds the model's maximum context length")])},
    Tp.Pat{False{}, [sp_s("input token count", Tp.Star{Tp.CAny{}} <> sp_s("exceeds the maximum", []))]},
    Tp.Pat{False{}, [sp_s("maximum prompt length is ", [Tp.One{Tp.CDig{}}])]},
    sp_anywhere(["reduce the length of the messages"]),
    Tp.Pat{False{}, [sp_s("maximum context length is ", sp_more(Tp.CDig{}, sp_s(" tokens", [])))]},
    Tp.Pat{False{}, [sp_s("exceeds maximum allowed input length of ", sp_more(Tp.CDigC{}, sp_s(" token", []))), sp_s("exceeds the maximum allowed input length of ", sp_more(Tp.CDigC{}, sp_s(" token", [])))]},
    Tp.Pat{False{}, [sp_s("input (", sp_more(Tp.CDig{}, sp_s(" tokens) is longer than the models context length (", sp_more(Tp.CDig{}, sp_s(" tokens)", []))))), sp_s("input (", sp_more(Tp.CDig{}, sp_s(" tokens) is longer than the model's context length (", sp_more(Tp.CDig{}, sp_s(" tokens)", [])))))]},
    Tp.Pat{False{}, [sp_s("exceeds the limit of ", [Tp.One{Tp.CDig{}}])]},
    sp_anywhere(["exceeds the available context size", "greater than the context length", "context window exceeds limit", "exceeded model token limit"]),
    Tp.Pat{False{}, [sp_s("too large for model with ", sp_more(Tp.CDig{}, sp_s(" maximum context length", [])))]},
    Tp.Pat{False{}, [sp_s("prompt has ", sp_more(Tp.CDigC{}, sp_s(" token, but the configured context size is ", sp_more(Tp.CDigC{}, sp_s(" token", []))))), sp_s("prompt has ", sp_more(Tp.CDigC{}, sp_s(" tokens, but the configured context size is ", sp_more(Tp.CDigC{}, sp_s(" token", [])))))]},
    sp_anywhere(["model_context_window_exceeded", "prompt too long; exceeded context length", "prompt too long; exceeded max context length", "range of input length should be"]),
    sp_anywhere(["context_length_exceeded", "context_length exceeded", "context length_exceeded", "context length exceeded", "too many tokens", "token limit exceeded"])
  ]

def sp_cerebras() -> Tp.Pat:
  Tp.Pat{True{}, [sp_s("400", Tp.Star{Tp.CSp{}} <> Tp.Star{Tp.CSp{}} <> sp_s("(no body)", [])), sp_s("400", Tp.Star{Tp.CSp{}} <> sp_s("status code", Tp.Star{Tp.CSp{}} <> sp_s("(no body)", []))), sp_s("413", Tp.Star{Tp.CSp{}} <> Tp.Star{Tp.CSp{}} <> sp_s("(no body)", [])), sp_s("413", Tp.Star{Tp.CSp{}} <> sp_s("status code", Tp.Star{Tp.CSp{}} <> sp_s("(no body)", [])))]}

def sp_calm_pats() -> List<&2, Tp.Pat>:
  [Tp.Pat{True{}, [sp_s("throttling error:", []), sp_s("service unavailable:", [])]}, sp_anywhere(["rate limit", "too many requests"])]

def sp_w_stop(s: O.Stop, rest: String) -> String:
  match s:
    case O.SStop{}:
      Wr.put_nat(0n, rest)
    case O.SLength{}:
      Wr.put_nat(1n, rest)
    case O.SOther{}:
      Wr.put_nat(2n, rest)
    case O.SError{}:
      Wr.put_nat(3n, rest)

def sp_w_req(q: FO.Req, rest: String) -> String:
  match q:
    case FO.QOverflow{st, m, p, w, i, c, o}:
      Wr.put_nat(0n, sp_w_stop(st, Wr.put_str(m, Wr.put_str(p, Wr.put_nat(w, Wr.put_nat(i, Wr.put_nat(c, Wr.put_nat(o, rest))))))))
    case FO.QRecoverable{st, d, o}:
      Wr.put_nat(1n, sp_w_stop(st, Wr.put_nat(d, Wr.put_nat(o, rest))))

def sp_w_reply(q: FO.Req) -> String:
  match q:
    case FO.QOverflow{st, m, p, w, i, c, o}:
      Wr.put_bool(O.overflow(st, m, p, w, i, c, o), "")
    case FO.QRecoverable{st, d, o}:
      Wr.put_bool(O.recoverable(st, d, o), "")

def sp_fit_req(q: FO.Req) -> Bool:
  match q:
    case FO.QOverflow{st, m, p, w, i, c, o}:
      Bool.and(LawsBase.wire_fits(String.length(m)), Bool.and(LawsBase.wire_fits(String.length(p)), Bool.and(LawsBase.wire_fits(w), Bool.and(LawsBase.wire_fits(i), Bool.and(LawsBase.wire_fits(c), LawsBase.wire_fits(o))))))
    case FO.QRecoverable{st, d, o}:
      Bool.and(LawsBase.wire_fits(d), LawsBase.wire_fits(o))

law overflow_error_reply:
  for +msg: String
  for +provider: String
  for +window: Nat
  for +input: Nat
  for +cache_read: Nat
  for +output: Nat
  {O.overflow(O.SError{}, msg, provider, window, input, cache_read, output) == O.message_overflow(msg, provider) : Bool}

law overflow_stop_reply:
  for +msg: String
  for +provider: String
  for +window: Nat
  for +input: Nat
  for +cache_read: Nat
  for +output: Nat
  {O.overflow(O.SStop{}, msg, provider, window, input, cache_read, output) == Bool.and(Nat.is_lt(0n, window), Nat.is_lt(window, Nat.add(input, cache_read))) : Bool}

law overflow_length_reply:
  for +msg: String
  for +provider: String
  for +window: Nat
  for +input: Nat
  for +cache_read: Nat
  for +output: Nat
  {O.overflow(O.SLength{}, msg, provider, window, input, cache_read, output) == Bool.and(Nat.is_lt(0n, window), Bool.and(Nat.is_eq(output, 0n), Nat.is_le(Nat.mul(Nat.sub(window, Nat.add(input, cache_read)), 100n), window))) : Bool}

law overflow_other_reply:
  for +msg: String
  for +provider: String
  for +window: Nat
  for +input: Nat
  for +cache_read: Nat
  for +output: Nat
  {O.overflow(O.SOther{}, msg, provider, window, input, cache_read, output) == False{} : Bool}

law overflow_recoverable_length:
  for +desired: Nat
  for +output: Nat
  {O.recoverable(O.SLength{}, desired, output) == Nat.is_lt(output, desired) : Bool}

law overflow_recoverable_other:
  for desired: Nat
  for output: Nat
  {O.recoverable(O.SStop{}, desired, output) == False{} : Bool} & {O.recoverable(O.SOther{}, desired, output) == False{} : Bool} & {O.recoverable(O.SError{}, desired, output) == False{} : Bool}

law overflow_message_empty:
  for +provider: String
  {O.message_overflow("", provider) == False{} : Bool}

law overflow_message_found:
  for +msg: String
  for +provider: String
  for +a: String
  for +u: String
  for +b: String
  for +pre: List<&2, Tp.Pat>
  for +apre: List<&2, List<&2, Tp.It>>
  for +its: List<&2, Tp.It>
  for +apost: List<&2, List<&2, Tp.It>>
  for +post: List<&2, Tp.Pat>
  for +hp: {sp_overflow_pats() == List.append(&2, Tp.Pat, pre, Tp.Pat{False{}, List.append(&2, List<&2, Tp.It>, apre, its <> apost)} <> post) : List<&2, Tp.Pat>}
  for +hf: {TextPat.sp_fold(msg) == String.append(a, String.append(u, b)) : String}
  for +hu: {TextPat.sp_lang(u, its) == True{} : Bool}
  for +hn: {String.is_empty(u) == False{} : Bool}
  for hc: {TextPat.sp_any(TextPat.sp_fold(msg), sp_calm_pats()) == False{} : Bool}
  {O.message_overflow(msg, provider) == True{} : Bool}

law overflow_message_calm:
  for +msg: String
  for +provider: String
  for hc: {TextPat.sp_any(TextPat.sp_fold(msg), sp_calm_pats()) == True{} : Bool}
  {O.message_overflow(msg, provider) == False{} : Bool}

law overflow_message_needs_pattern:
  for +msg: String
  for +provider: String
  for ho: {TextPat.sp_any(TextPat.sp_fold(msg), sp_overflow_pats()) == False{} : Bool}
  for hx: {Bool.and(String.eq(provider, "cerebras"), TextPat.sp_any(TextPat.sp_fold(msg), [sp_cerebras()])) == False{} : Bool}
  {O.message_overflow(msg, provider) == False{} : Bool}

law overflow_message_cerebras:
  for +msg: String
  for hn: {String.is_empty(msg) == False{} : Bool}
  for hc: {TextPat.sp_any(TextPat.sp_fold(msg), sp_calm_pats()) == False{} : Bool}
  for hx: {TextPat.sp_any(TextPat.sp_fold(msg), [sp_cerebras()]) == True{} : Bool}
  {O.message_overflow(msg, "cerebras") == True{} : Bool}

law overflow_message_example:
  {[O.message_overflow("Prompt too long", "zai"), O.message_overflow("PROMPT exceeds max length", "zai"), O.message_overflow("model runner crashed", "ollama"), O.message_overflow("Throttling error: too many tokens", "x"), O.message_overflow("400 status code (no body)", "cerebras"), O.message_overflow("400 status code (no body)", "opencode-go")] == [True{}, True{}, False{}, False{}, True{}, False{}] : List<&2, Bool>}

law overflow_message_context_example:
  {[O.message_overflow("input (5 tokens) is longer than the model's context length (2 tokens)", "x"), O.message_overflow("exceeds model's maximum context length (26)", "x"), O.message_overflow("prompt has 5,958 tokens, but the configured context size is 2,560 tokens", "x")] == [True{}, True{}, True{}] : List<&2, Bool>}

law overflow_usage_example:
  {[O.overflow(O.SStop{}, "", "x", 100n, 60n, 41n, 5n), O.overflow(O.SStop{}, "", "x", 100n, 60n, 40n, 5n), O.overflow(O.SLength{}, "", "x", 100n, 9n, 90n, 0n), O.overflow(O.SLength{}, "", "x", 100n, 8n, 90n, 0n), O.overflow(O.SLength{}, "", "x", 150n, 149n, 0n, 0n), O.overflow(O.SLength{}, "", "x", 150n, 148n, 0n, 0n), O.overflow(O.SLength{}, "", "x", 99n, 99n, 0n, 0n), O.overflow(O.SLength{}, "", "x", 100n, 99n, 0n, 4n), O.overflow(O.SLength{}, "", "x", 0n, 99n, 0n, 0n), O.recoverable(O.SLength{}, 128n, 16n), O.recoverable(O.SLength{}, 16n, 16n), O.recoverable(O.SStop{}, 128n, 16n)] == [True{}, False{}, True{}, False{}, True{}, False{}, True{}, False{}, False{}, True{}, False{}, False{}] : List<&2, Bool>}

law overflow_entry_answers:
  for +q: FO.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FO.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law overflow_entry_reads:
  for +q: FO.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FO.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FO.Req>}

law overflow_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FO.ffi(s)) == False{} : Bool}
  exs r: FO.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law overflow_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FO.ffi(s)) == True{} : Bool}
  {FO.ffi(s) == Wr.err("overflow: malformed request") : String}

law overflow_entry_example:
  {[FO.ffi("0,3,15,Prompt too long3,zai0,0,0,0,"), FO.ffi("0,0,0,1,x100,60,41,5,"), FO.ffi("1,1,128,16,"), FO.ffi("1,4,128,16,"), FO.ffi("1,1,128,16,x")] == ["T", "T", "T", Wr.err("overflow: malformed request"), Wr.err("overflow: malformed request")] : List<&2, String>}
