import Base

type Call is Data:
  Call{tool: String, args: String}

type Cause is Data:
  Repeated{period: Nat, line: String}
  NoAnswer{}
  Length{tokens: Nat, row: Nat, cap: Nat}
  Leaked{markup: String, reason: String, row: Nat, cap: Nat}
  Redirect{calls: List<&2, Call>, rounds: Nat, row: Nat, cap: Nat}
  Stalled{idle_ms: Nat}

def limit(tokens: Nat) -> String:
  match tokens:
    case 0n:
      "the output limit"
    case 1n+t:
      String.concat(["the ", Nat.show(1n+t), "-token output limit"])

def call(c: Call) -> String:
  match c:
    case Call{t, a}:
      String.concat(["`", t, "` with `", a, "`"])

def calls.rest(cs: List<&2, Call>) -> String:
  match cs:
    case Nil{}:
      ""
    case c <> r:
      String.append("; ", String.append(call(c), calls.rest(r)))

def calls(cs: List<&2, Call>) -> String:
  match cs:
    case Nil{}:
      ""
    case c <> r:
      String.append(call(c), calls.rest(r))

def repeated.cycle(period: Nat, line: String) -> String:
  String.concat(["your previous reply repeated a cycle of ", Nat.show(period), " lines, ending with the line ", line, ", until it was cut. Give the answer again; never repeat the same lines."])

def repeated(period: Nat, line: String) -> String:
  match period:
    case 0n:
      repeated.cycle(0n, line)
    case 1n:
      String.concat(["your previous reply repeated the line ", line, " until it was cut. Give the answer again; never list the same item twice."])
    case 2n+p:
      repeated.cycle(2n+p, line)

def redirect(rounds: Nat, row: Nat, cap: Nat, listed: String) -> String:
  String.concat(["you made the same tool calls ", Nat.show(rounds), " times in a row, and they gave the same results each time: ", listed, ". The harness did not run them again. Do not make these calls with these arguments again in this turn. Use different arguments, use a different tool, or give your answer with what you found. Redirect note ", Nat.show(row), " of ", Nat.show(cap), "."])

def body(c: Cause) -> String:
  match c:
    case Repeated{p, l}:
      repeated(p, l)
    case NoAnswer{}:
      "your previous reply gave no text and no tool call. Give the answer again, as text or as a tool call."
    case Length{t, r, k}:
      String.concat(["your previous reply hit ", limit(t), " while still reasoning, so the harness discarded it unseen, with every tool call it planned. Reason only about the next step, then call its tool. For a large deliverable (a file, a document, a long answer), write a minimal working version now and extend it in later turns. Length note ", Nat.show(r), " of ", Nat.show(k), "."])
    case Leaked{m, why, r, k}:
      String.concat(["your previous reply wrote a tool call as ", m, " markup in its text, and the harness could not read it (", why, "). No tool ran. Make the call again through the tool-calling interface, with its arguments as one JSON object that agrees with the schema of the tool. Do not write a tool call as text. If you need no tool, give the answer as plain text. Leak note ", Nat.show(r), " of ", Nat.show(k), "."])
    case Redirect{cs, n, r, k}:
      redirect(n, r, k, calls(cs))
    case Stalled{ms}:
      String.concat(["your previous reply produced no output for ", Nat.show(Nat.div(ms, 1000n)), " s, so the harness cut it. Reason briefly, then act: give the answer or call the tool of the next step."])

def text(attempt: Nat, c: Cause) -> String:
  String.append("Harness note, attempt ", String.append(Nat.show(attempt), String.append(": ", body(c))))
