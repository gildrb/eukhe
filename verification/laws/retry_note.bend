import Base
import ../bend/retry_note.bend as Rn
import ../bend/ffi_retry_note.bend as FRn
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def call_spec(c: Rn.Call) -> String:
  match c:
    case Rn.Call{t, a}:
      String.concat(["`", t, "` with `", a, "`"])

def shown_spec(cs: List<&2, Rn.Call>) -> List<&2, String>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> r:
      call_spec(c) <> shown_spec(r)

def opened(a: Nat, xs: List<&2, String>) -> String:
  String.append("Harness note, attempt ", String.append(Nat.show(a), String.append(": ", String.concat(xs))))

def listed(cs: List<&2, Rn.Call>) -> String:
  String.join(shown_spec(cs), "; ")

law retry_note_opens_with_attempt:
  for a: Nat
  for b: Nat
  for +c: Rn.Cause
  exs body: String
  {Rn.text(a, c) == opened(a, [body]) : String} & {Rn.text(b, c) == opened(b, [body]) : String}

law retry_note_line:
  for +a: Nat
  for l: String
  for l2: String
  exs pre: String
  exs post: String
  {Rn.text(a, Rn.Repeated{1n, l}) == opened(a, [pre, l, post]) : String} & {Rn.text(a, Rn.Repeated{1n, l2}) == opened(a, [pre, l2, post]) : String}

law retry_note_cycle:
  for +a: Nat
  for +p: Nat
  for l: String
  for +p2: Nat
  for l2: String
  for many: {Nat.is_eq(p, 1n) == False{} : Bool}
  for many2: {Nat.is_eq(p2, 1n) == False{} : Bool}
  exs pre: String
  exs mid: String
  exs post: String
  {Rn.text(a, Rn.Repeated{p, l}) == opened(a, [pre, Nat.show(p), mid, l, post]) : String} & {Rn.text(a, Rn.Repeated{p2, l2}) == opened(a, [pre, Nat.show(p2), mid, l2, post]) : String}

law retry_note_length:
  for +a: Nat
  for t: Nat
  for r: Nat
  for k: Nat
  for r2: Nat
  for k2: Nat
  exs pre: String
  exs mid: String
  exs mid2: String
  exs post: String
  {Rn.text(a, Rn.Length{0n, r, k}) == opened(a, [pre, "the output limit", mid, Nat.show(r), mid2, Nat.show(k), post]) : String} & {Rn.text(a, Rn.Length{1n+t, r2, k2}) == opened(a, [pre, "the ", Nat.show(1n+t), "-token output limit", mid, Nat.show(r2), mid2, Nat.show(k2), post]) : String}

law retry_note_leak:
  for +a: Nat
  for m: String
  for why: String
  for r: Nat
  for k: Nat
  for m2: String
  for why2: String
  for r2: Nat
  for k2: Nat
  exs pre: String
  exs mid: String
  exs mid2: String
  exs mid3: String
  exs post: String
  {Rn.text(a, Rn.Leaked{m, why, r, k}) == opened(a, [pre, m, mid, why, mid2, Nat.show(r), mid3, Nat.show(k), post]) : String} & {Rn.text(a, Rn.Leaked{m2, why2, r2, k2}) == opened(a, [pre, m2, mid, why2, mid2, Nat.show(r2), mid3, Nat.show(k2), post]) : String}

law retry_note_redirect:
  for +a: Nat
  for +cs: List<&2, Rn.Call>
  for n: Nat
  for r: Nat
  for k: Nat
  for +cs2: List<&2, Rn.Call>
  for n2: Nat
  for r2: Nat
  for k2: Nat
  exs pre: String
  exs mid: String
  exs mid2: String
  exs mid3: String
  exs post: String
  {Rn.text(a, Rn.Redirect{cs, n, r, k}) == opened(a, [pre, Nat.show(n), mid, listed(cs), mid2, Nat.show(r), mid3, Nat.show(k), post]) : String} & {Rn.text(a, Rn.Redirect{cs2, n2, r2, k2}) == opened(a, [pre, Nat.show(n2), mid, listed(cs2), mid2, Nat.show(r2), mid3, Nat.show(k2), post]) : String}

law retry_note_stall_seconds:
  for +a: Nat
  for s: Nat
  for rem: Nat
  for s2: Nat
  for rem2: Nat
  for below: {Nat.is_lt(rem, 1000n) == True{} : Bool}
  for below2: {Nat.is_lt(rem2, 1000n) == True{} : Bool}
  exs pre: String
  exs post: String
  {Rn.text(a, Rn.Stalled{Nat.add(Nat.mul(s, 1000n), rem)}) == opened(a, [pre, Nat.show(s), post]) : String} & {Rn.text(a, Rn.Stalled{Nat.add(Nat.mul(s2, 1000n), rem2)}) == opened(a, [pre, Nat.show(s2), post]) : String}

law retry_note_example:
  {Rn.text(2n, Rn.Repeated{1n, "\"- a\""}) == "Harness note, attempt 2: your previous reply repeated the line \"- a\" until it was cut. Give the answer again; never list the same item twice." : String} &
  {Rn.text(3n, Rn.Repeated{4n, "\"x\""}) == "Harness note, attempt 3: your previous reply repeated a cycle of 4 lines, ending with the line \"x\", until it was cut. Give the answer again; never repeat the same lines." : String} &
  {Rn.text(2n, Rn.NoAnswer{}) == "Harness note, attempt 2: your previous reply gave no text and no tool call. Give the answer again, as text or as a tool call." : String} &
  {Rn.text(2n, Rn.Stalled{2500n}) == "Harness note, attempt 2: your previous reply produced no output for 2 s, so the harness cut it. Reason briefly, then act: give the answer or call the tool of the next step." : String} &
  {Rn.text(5n, Rn.Redirect{[Rn.Call{"read", "{\"path\":\"a\"}"}, Rn.Call{"ls", "{}"}], 3n, 1n, 2n}) == "Harness note, attempt 5: you made the same tool calls 3 times in a row, and they gave the same results each time: `read` with `{\"path\":\"a\"}`; `ls` with `{}`. The harness did not run them again. Do not make these calls with these arguments again in this turn. Use different arguments, use a different tool, or give your answer with what you found. Redirect note 1 of 2." : String}

law retry_note_limit_example:
  {Rn.text(2n, Rn.Length{0n, 1n, 4n}) == "Harness note, attempt 2: your previous reply hit the output limit while still reasoning, so the harness discarded it unseen, with every tool call it planned. Reason only about the next step, then call its tool. For a large deliverable (a file, a document, a long answer), write a minimal working version now and extend it in later turns. Length note 1 of 4." : String} &
  {Rn.text(5n, Rn.Length{8192n, 4n, 4n}) == "Harness note, attempt 5: your previous reply hit the 8192-token output limit while still reasoning, so the harness discarded it unseen, with every tool call it planned. Reason only about the next step, then call its tool. For a large deliverable (a file, a document, a long answer), write a minimal working version now and extend it in later turns. Length note 4 of 4." : String} &
  {Rn.text(2n, Rn.Leaked{"DSML", "no closing tag", 2n, 2n}) == "Harness note, attempt 2: your previous reply wrote a tool call as DSML markup in its text, and the harness could not read it (no closing tag). No tool ran. Make the call again through the tool-calling interface, with its arguments as one JSON object that agrees with the schema of the tool. Do not write a tool call as text. If you need no tool, give the answer as plain text. Leak note 2 of 2." : String}

def spell_call(c: Rn.Call, rest: String) -> String:
  match c:
    case Rn.Call{t, a}:
      Wr.put_str(t, Wr.put_str(a, rest))

def spell_cause(c: Rn.Cause, rest: String) -> String:
  match c:
    case Rn.Repeated{p, l}:
      Wr.put_nat(0n, Wr.put_nat(p, Wr.put_str(l, rest)))
    case Rn.NoAnswer{}:
      Wr.put_nat(1n, rest)
    case Rn.Length{t, r, k}:
      Wr.put_nat(2n, Wr.put_nat(t, Wr.put_nat(r, Wr.put_nat(k, rest))))
    case Rn.Leaked{m, why, r, k}:
      Wr.put_nat(3n, Wr.put_str(m, Wr.put_str(why, Wr.put_nat(r, Wr.put_nat(k, rest)))))
    case Rn.Redirect{cs, n, r, k}:
      Wr.put_nat(4n, Wr.put_list(~Rn.Call, ~spell_call, cs, Wr.put_nat(n, Wr.put_nat(r, Wr.put_nat(k, rest)))))
    case Rn.Stalled{ms}:
      Wr.put_nat(5n, Wr.put_nat(ms, rest))

def spell_req(q: FRn.Req, rest: String) -> String:
  match q:
    case FRn.Req{a, c}:
      Wr.put_nat(a, spell_cause(c, rest))

def calls_fit(cs: List<&2, Rn.Call>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> r:
      match c:
        case Rn.Call{+t, +a}:
          Bool.and(Bool.and(LawsBase.wire_fits(String.length(t)), LawsBase.wire_fits(String.length(a))), calls_fit(r))

def cause_fits(c: Rn.Cause) -> Bool:
  match c:
    case Rn.Repeated{+p, +l}:
      Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(String.length(l)))
    case Rn.NoAnswer{}:
      True{}
    case Rn.Length{+t, +r, +k}:
      Bool.and(LawsBase.wire_fits(t), Bool.and(LawsBase.wire_fits(r), LawsBase.wire_fits(k)))
    case Rn.Leaked{+m, +why, +r, +k}:
      Bool.and(Bool.and(LawsBase.wire_fits(String.length(m)), LawsBase.wire_fits(String.length(why))), Bool.and(LawsBase.wire_fits(r), LawsBase.wire_fits(k)))
    case Rn.Redirect{+cs, +n, +r, +k}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Rn.Call, cs)), calls_fit(cs)), Bool.and(LawsBase.wire_fits(n), Bool.and(LawsBase.wire_fits(r), LawsBase.wire_fits(k))))
    case Rn.Stalled{+ms}:
      LawsBase.wire_fits(ms)

def req_fits(q: FRn.Req) -> Bool:
  match q:
    case FRn.Req{+a, c}:
      Bool.and(LawsBase.wire_fits(a), cause_fits(c))

def req_note(q: FRn.Req) -> String:
  match q:
    case FRn.Req{a, c}:
      Rn.text(a, c)

type LeftOver is Data:
  LeftOver{req: FRn.Req, head: Char, tail: String}

def left_req(w: LeftOver) -> FRn.Req:
  match w:
    case LeftOver{q, h, t}:
      q

def spell_left_over(w: LeftOver) -> String:
  match w:
    case LeftOver{q, h, t}:
      spell_req(q, SCon{h, t})

law retry_note_ffi_answers:
  for +q: FRn.Req
  for fit: {req_fits(q) == True{} : Bool}
  {FRn.ffi(spell_req(q, "")) == Wr.put_str(req_note(q), "") : String}

law retry_note_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRn.ffi(s)) == False{} : Bool}
  exs q: FRn.Req
  {s == spell_req(q, "") : String} & {req_fits(q) == True{} : Bool}

law retry_note_ffi_left_over:
  for +q: FRn.Req
  for +h: Char
  for +t: String
  for fit: {req_fits(q) == True{} : Bool}
  {FRn.ffi(spell_req(q, SCon{h, t})) == Wr.err("retry_note: input left after the request") : String}

law retry_note_ffi_left_over_exact:
  for +s: String
  for e: {FRn.ffi(s) == Wr.err("retry_note: input left after the request") : String}
  exs w: LeftOver
  {s == spell_left_over(w) : String} & {req_fits(left_req(w)) == True{} : Bool}

law retry_note_ffi_errors:
  for +s: String
  for e: {LawsBase.wire_opens_err(FRn.ffi(s)) == True{} : Bool}
  {Bool.or(LawsBase.text_same(FRn.ffi(s), Wr.err("retry_note: malformed request")), LawsBase.text_same(FRn.ffi(s), Wr.err("retry_note: input left after the request"))) == True{} : Bool}

law retry_note_ffi_example:
  {FRn.ffi("2,5,2500,") == Wr.put_str("Harness note, attempt 2: your previous reply produced no output for 2 s, so the harness cut it. Reason briefly, then act: give the answer or call the tool of the next step.", "") : String} &
  {FRn.ffi("5,4,2,4,read2,{}2,ls2,{}3,1,2,") == Wr.put_str("Harness note, attempt 5: you made the same tool calls 3 times in a row, and they gave the same results each time: `read` with `{}`; `ls` with `{}`. The harness did not run them again. Do not make these calls with these arguments again in this turn. Use different arguments, use a different tool, or give your answer with what you found. Redirect note 1 of 2.", "") : String} &
  {FRn.ffi("2,6,") == Wr.err("retry_note: malformed request") : String} &
  {FRn.ffi("5,4,2,4,read2,{}3,1,2,") == Wr.err("retry_note: malformed request") : String} &
  {FRn.ffi("2,1,x") == Wr.err("retry_note: input left after the request") : String}
