import Base

type Mode is Data:
  Run{}
  Paused{}

type St is Data:
  St{mode: Mode, parked: Maybe<&2, Nat>, kept: List<&2, Nat>, inflight: Nat}

type Ev is Data:
  Pause{}
  Resume{}
  Gate{kind: Nat, id: Nat}
  ToolDone{}
  Msg{id: Nat, wakes: Bool}
  End{}

type Verdict is Data:
  Go{}
  Hold{}
  Release{ids: List<&2, Nat>}
  Kept{}
  Pass{}
  Ack{}

def started(kind: Nat, n: Nat) -> Nat:
  match kind:
    case 0n:
      n
    case 1n:
      1n+n
    case 2n+k:
      n

def settled(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+p:
      p

def snoc(k: List<&2, Nat>, x: Nat) -> List<&2, Nat>:
  List.append(&2, Nat, k, [x])

def resume(m: Mode, p: Maybe<&2, Nat>, k: List<&2, Nat>, n: Nat) -> St & Verdict:
  match m:
    case Run{}:
      (St{Run{}, p, k, n}, Release{Nil{}})
    case Paused{}:
      (St{Run{}, p, Nil{}, n}, Release{k})

def gate(m: Mode, p: Maybe<&2, Nat>, k: List<&2, Nat>, n: Nat, kind: Nat, id: Nat) -> St & Verdict:
  match m:
    case Run{}:
      (St{Run{}, None{}, k, started(kind, n)}, Go{})
    case Paused{}:
      (St{Paused{}, Some{id}, k, n}, Hold{})

def msg.paused(p: Maybe<&2, Nat>, k: List<&2, Nat>, n: Nat, id: Nat, wakes: Bool) -> St & Verdict:
  match wakes:
    case True{}:
      (St{Run{}, p, Nil{}, n}, Release{snoc(k, id)})
    case False{}:
      (St{Paused{}, p, snoc(k, id), n}, Kept{})

def msg(m: Mode, p: Maybe<&2, Nat>, k: List<&2, Nat>, n: Nat, id: Nat, wakes: Bool) -> St & Verdict:
  match m:
    case Run{}:
      (St{Run{}, p, k, n}, Pass{})
    case Paused{}:
      msg.paused(p, k, n, id, wakes)

def step.on(m: Mode, p: Maybe<&2, Nat>, k: List<&2, Nat>, n: Nat, e: Ev) -> St & Verdict:
  match e:
    case Pause{}:
      (St{Paused{}, p, k, n}, Ack{})
    case Resume{}:
      resume(m, p, k, n)
    case Gate{kind, id}:
      gate(m, p, k, n, kind, id)
    case ToolDone{}:
      (St{m, p, k, settled(n)}, Ack{})
    case Msg{id, wakes}:
      msg(m, p, k, n, id, wakes)
    case End{}:
      (St{m, None{}, k, 0n}, Ack{})

def step(s: St, e: Ev) -> St & Verdict:
  match s:
    case St{m, p, k, n}:
      step.on(m, p, k, n, e)

type UMsg is Data:
  UMsg{seq: Nat, text: String}

type Pick is Data:
  Pick{cursor: Nat, picked: List<&2, Nat>, body: String}

def gap() -> String:
  "\n\n"

def note_head() -> String:
  "[note from main] "

def after.put(keep: Bool, m: UMsg, r: List<&2, UMsg>) -> List<&2, UMsg>:
  match keep:
    case True{}:
      m <> r
    case False{}:
      r

def after(+c: Nat, ms: List<&2, UMsg>) -> List<&2, UMsg>:
  match ms:
    case Nil{}:
      Nil{}
    case Con{UMsg{+q, t}, r}:
      after.put(Nat.is_lt(c, q), UMsg{q, t}, after(c, r))

def seqs(ms: List<&2, UMsg>) -> List<&2, Nat>:
  match ms:
    case Nil{}:
      Nil{}
    case Con{UMsg{q, t}, r}:
      q <> seqs(r)

def higher(lt: Bool, a: Nat, b: Nat) -> Nat:
  match lt:
    case True{}:
      b
    case False{}:
      a

def top(ms: List<&2, UMsg>, +c: Nat) -> Nat:
  match ms:
    case Nil{}:
      c
    case Con{UMsg{+q, t}, r}:
      top(r, higher(Nat.is_lt(c, q), c, q))

def note.after(note: Maybe<&2, String>) -> String:
  match note:
    case None{}:
      ""
    case Some{n}:
      String.append(gap(), String.append(note_head(), n))

def note.alone(note: Maybe<&2, String>) -> String:
  match note:
    case None{}:
      ""
    case Some{n}:
      String.append(note_head(), n)

def body.more(ms: List<&2, UMsg>, note: Maybe<&2, String>) -> String:
  match ms:
    case Nil{}:
      note.after(note)
    case Con{UMsg{q, t}, r}:
      String.append(gap(), String.append(t, body.more(r, note)))

def body(ms: List<&2, UMsg>, note: Maybe<&2, String>) -> String:
  match ms:
    case Nil{}:
      note.alone(note)
    case Con{UMsg{q, t}, r}:
      String.append(t, body.more(r, note))

def pick(+c: Nat, ms: List<&2, UMsg>, note: Maybe<&2, String>) -> Pick:
  +sel = after(c, ms)
  Pick{top(sel, c), seqs(sel), body(sel, note)}
