import Base
import ../../bend/worker.bend as Wk

def fw_new.put(keep: Bool, m: Wk.UMsg, r: List<&2, Wk.UMsg>) -> List<&2, Wk.UMsg>:
  match keep:
    case True{}:
      m <> r
    case False{}:
      r

def fw_new(+c: Nat, ms: List<&2, Wk.UMsg>) -> List<&2, Wk.UMsg>:
  match ms:
    case Nil{}:
      Nil{}
    case Con{Wk.UMsg{+q, t}, r}:
      fw_new.put(Nat.is_gt(q, c), Wk.UMsg{q, t}, fw_new(c, r))

def fw_texts(ms: List<&2, Wk.UMsg>) -> List<&2, String>:
  match ms:
    case Nil{}:
      Nil{}
    case Con{Wk.UMsg{q, t}, r}:
      t <> fw_texts(r)

def fw_body.note(ts: List<&2, String>, n: String) -> String:
  match ts:
    case Nil{}:
      String.append("[note from main] ", n)
    case Con{t, r}:
      String.append(String.join(t <> r, "\n\n"), String.append("\n\n[note from main] ", n))

def fw_body(ts: List<&2, String>, note: Maybe<&2, String>) -> String:
  match note:
    case None{}:
      String.join(ts, "\n\n")
    case Some{n}:
      fw_body.note(ts, n)

def fw_one(past: Bool, q: Nat) -> List<&2, Nat>:
  match past:
    case True{}:
      [q]
    case False{}:
      Nil{}

def fw_cursor_of(x: Wk.Pick) -> Nat:
  match x:
    case Wk.Pick{c, ps, b}:
      c

def fw_picked_of(x: Wk.Pick) -> List<&2, Nat>:
  match x:
    case Wk.Pick{c, ps, b}:
      ps

def fw_body_of(x: Wk.Pick) -> String:
  match x:
    case Wk.Pick{c, ps, b}:
      b

def fw_in(+x: Nat, ys: List<&2, Nat>) -> Bool:
  match ys:
    case Nil{}:
      False{}
    case Con{y, r}:
      Bool.or(Nat.is_eq(x, y), fw_in(x, r))

def fw_disjoint(xs: List<&2, Nat>, +ys: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, r}:
      Bool.and(Bool.not(fw_in(x, ys)), fw_disjoint(r, ys))

def fw_all_le(xs: List<&2, Nat>, +b: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, r}:
      Bool.and(Nat.is_le(x, b), fw_all_le(r, b))

law forward_picks_split:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +ns: List<&2, Wk.UMsg>
  for +note: Maybe<&2, String>
  {fw_picked_of(Wk.pick(c, List.append(&2, Wk.UMsg, ms, ns), note)) == List.append(&2, Nat, fw_picked_of(Wk.pick(c, ms, None{})), fw_picked_of(Wk.pick(c, ns, None{}))) : List<&2, Nat>}

law forward_picks_one:
  for +c: Nat
  for +q: Nat
  for +t: String
  for +note: Maybe<&2, String>
  {fw_picked_of(Wk.pick(c, [Wk.UMsg{q, t}], note)) == fw_one(Nat.is_lt(c, q), q) : List<&2, Nat>}

law forward_verbatim:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +note: Maybe<&2, String>
  {fw_body_of(Wk.pick(c, ms, note)) == fw_body(fw_texts(fw_new(c, ms)), note) : String}

law forward_cursor_largest:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +note: Maybe<&2, String>
  {Bool.and(fw_all_le(c <> fw_picked_of(Wk.pick(c, ms, note)), fw_cursor_of(Wk.pick(c, ms, note))), fw_in(fw_cursor_of(Wk.pick(c, ms, note)), c <> fw_picked_of(Wk.pick(c, ms, note)))) == True{} : Bool}

law forward_cursor_monotone:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +note: Maybe<&2, String>
  {Nat.is_le(c, fw_cursor_of(Wk.pick(c, ms, note))) == True{} : Bool}

law forward_once:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +note: Maybe<&2, String>
  for +ms2: List<&2, Wk.UMsg>
  for +note2: Maybe<&2, String>
  {fw_disjoint(fw_picked_of(Wk.pick(c, ms, note)), fw_picked_of(Wk.pick(fw_cursor_of(Wk.pick(c, ms, note)), ms2, note2))) == True{} : Bool}

law forward_example:
  {[Wk.pick(1n, [Wk.UMsg{1n, "a"}, Wk.UMsg{5n, " b "}, Wk.UMsg{3n, "c\n"}], Some{"n"}), Wk.pick(4n, [Wk.UMsg{2n, "x"}], Some{""}), Wk.pick(0n, [], None{})] == [Wk.Pick{5n, [5n, 3n], " b \n\nc\n\n\n[note from main] n"}, Wk.Pick{4n, [], "[note from main] "}, Wk.Pick{0n, [], ""}] : List<&2, Wk.Pick>}
