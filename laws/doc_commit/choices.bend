import Base
import ../../bend/doc_commit.bend as Cm
import ../base.bend as LawsBase
import ../doc_commit.bend as DocCommit

def clears(n: Nat) -> List<&2, Cm.Met>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      Cm.Met{False{}, False{}} <> clears(m)

def placed(x: Cm.Placed) -> Bool:
  match x:
    case Cm.NotPlaced{}:
      False{}
    case Cm.Placed{s}:
      True{}

def in_place(p: Cm.Pub) -> Bool:
  match p:
    case Cm.Updated{x}:
      placed(x)
    case Cm.Deleted{r}:
      r
    case Cm.Moved{x, r}:
      placed(x)

def sync_warn(s: Bool) -> Cm.Warn:
  match s:
    case True{}:
      Cm.NoWarn{}
    case False{}:
      Cm.SyncWarn{}

def nlanded(fs: List<&2, Cm.Fate>) -> Nat:
  match fs:
    case Nil{}:
      0n
    case f <> rest:
      match f:
        case Cm.Wrote{o}:
          match o:
            case Cm.Lands{w}:
              1n+nlanded(rest)
            case Cm.Fails{}:
              nlanded(rest)
        case Cm.Noop{}:
          nlanded(rest)
        case Cm.Untried{}:
          nlanded(rest)

def nfailed(fs: List<&2, Cm.Fate>) -> Nat:
  match fs:
    case Nil{}:
      0n
    case f <> rest:
      match f:
        case Cm.Wrote{o}:
          match o:
            case Cm.Lands{w}:
              nfailed(rest)
            case Cm.Fails{}:
              1n+nfailed(rest)
        case Cm.Noop{}:
          nfailed(rest)
        case Cm.Untried{}:
          nfailed(rest)

def nunwritten(fs: List<&2, Cm.Fate>) -> Nat:
  match fs:
    case Nil{}:
      0n
    case f <> rest:
      match f:
        case Cm.Wrote{o}:
          match o:
            case Cm.Lands{w}:
              nunwritten(rest)
            case Cm.Fails{}:
              1n+nunwritten(rest)
        case Cm.Noop{}:
          nunwritten(rest)
        case Cm.Untried{}:
          1n+nunwritten(rest)

def is_failure(v: Cm.Verdict) -> Bool:
  match v:
    case Cm.Failure{}:
      True{}
    case Cm.Summary{ns, p}:
      False{}

def notes_of(v: Cm.Verdict) -> List<&2, Cm.Note>:
  match v:
    case Cm.Failure{}:
      Nil{}
    case Cm.Summary{ns, p}:
      ns

def partial_of(v: Cm.Verdict) -> Bool:
  match v:
    case Cm.Failure{}:
      False{}
    case Cm.Summary{ns, p}:
      p

def own_note(f: Cm.Fate) -> Maybe<&2, Cm.Note>:
  match f:
    case Cm.Noop{}:
      Some{Cm.Untouched{}}
    case Cm.Wrote{o}:
      match o:
        case Cm.Lands{w}:
          Some{Cm.Written{}}
        case Cm.Fails{}:
          Some{Cm.Unwritten{}}
    case Cm.Untried{}:
      None{}

def stale(g: Cm.Gate) -> Bool:
  match g:
    case Cm.Proceed{}:
      False{}
    case Cm.Unseen{}:
      False{}
    case Cm.Stale{}:
      True{}

type StrAt is Data:
  StrAt{pre: List<&2, String>, post: List<&2, String>}

def str_at(w: StrAt, x: String) -> List<&2, String>:
  match w:
    case StrAt{pre, post}:
      List.append(&2, String, pre, x <> post)

def fresh(+d: String, s: List<&2, String>) -> Bool:
  match s:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(Bool.not(LawsBase.text_same(x, d)), fresh(d, rest))

def shift(+k: Nat, xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case i <> rest:
      Nat.add(k, i) <> shift(k, rest)

def dashless(h: String) -> Bool:
  match h:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(Char.is_eq(c, '-')), dashless(t))

law commit_check_clear_goes:
  for +n: Nat
  {Cm.check(clears(n)) == Cm.Go{} : Cm.Check}

law commit_check_stops_at_changed:
  for +n: Nat
  for +t: Bool
  for +post: List<&2, Cm.Met>
  {Cm.check(List.append(&2, Cm.Met, clears(n), Cm.Met{True{}, t} <> post)) == Cm.Stop{n, Cm.Changed{}} : Cm.Check}

law commit_check_stops_at_taken:
  for +n: Nat
  for +post: List<&2, Cm.Met>
  {Cm.check(List.append(&2, Cm.Met, clears(n), Cm.Met{False{}, True{}} <> post)) == Cm.Stop{n, Cm.Taken{}} : Cm.Check}

law commit_outcome_lands_iff_in_place:
  for +p: Cm.Pub
  {DocCommit.sp_landed(Cm.outcome(p)) == in_place(p) : Bool}

law commit_outcome_warns:
  for +s: Bool
  {Cm.outcome(Cm.Updated{Cm.Placed{s}}) == Cm.Lands{sync_warn(s)} : Cm.Outcome} & {Cm.outcome(Cm.Moved{Cm.Placed{s}, False{}}) == Cm.Lands{Cm.RemoveWarn{}} : Cm.Outcome} & {Cm.outcome(Cm.Deleted{True{}}) == Cm.Lands{Cm.NoWarn{}} : Cm.Outcome}

law commit_outcome_move_removed_is_update:
  for +x: Cm.Placed
  {Cm.outcome(Cm.Moved{x, True{}}) == Cm.outcome(Cm.Updated{x}) : Cm.Outcome}

law commit_answer_failure_by_counts:
  for +fs: List<&2, Cm.Fate>
  {is_failure(Cm.answer(fs)) == Bool.and(Nat.is_gt(nfailed(fs), 0n), Nat.is_eq(nlanded(fs), 0n)) : Bool}

law commit_answer_partial_by_counts:
  for +fs: List<&2, Cm.Fate>
  for ok: {is_failure(Cm.answer(fs)) == False{} : Bool}
  {partial_of(Cm.answer(fs)) == Nat.is_gt(nunwritten(fs), 0n) : Bool}

law commit_answer_one_note_each:
  for +fs: List<&2, Cm.Fate>
  for ok: {is_failure(Cm.answer(fs)) == False{} : Bool}
  {List.length(&2, Cm.Note, notes_of(Cm.answer(fs))) == List.length(&2, Cm.Fate, fs) : Nat}

law commit_answer_note_in_place:
  for +pre: List<&2, Cm.Fate>
  for +f: Cm.Fate
  for +post: List<&2, Cm.Fate>
  for +x: Cm.Note
  for own: {own_note(f) == Some{x} : Maybe<&2, Cm.Note>}
  for ok: {is_failure(Cm.answer(List.append(&2, Cm.Fate, pre, f <> post))) == False{} : Bool}
  {List.get(&2, Cm.Note, notes_of(Cm.answer(List.append(&2, Cm.Fate, pre, f <> post))), List.length(&2, Cm.Fate, pre)) == Some{x} : Maybe<&2, Cm.Note>}

law commit_answer_skip_names_first_failure:
  for +pre: List<&2, Cm.Fate>
  for +mid: List<&2, Cm.Fate>
  for +post: List<&2, Cm.Fate>
  for clean: {Nat.is_eq(nfailed(pre), 0n) == True{} : Bool}
  for ok: {is_failure(Cm.answer(List.append(&2, Cm.Fate, List.append(&2, Cm.Fate, pre, Cm.Wrote{Cm.Fails{}} <> mid), Cm.Untried{} <> post))) == False{} : Bool}
  {List.get(&2, Cm.Note, notes_of(Cm.answer(List.append(&2, Cm.Fate, List.append(&2, Cm.Fate, pre, Cm.Wrote{Cm.Fails{}} <> mid), Cm.Untried{} <> post))), List.length(&2, Cm.Fate, List.append(&2, Cm.Fate, pre, Cm.Wrote{Cm.Fails{}} <> mid))) == Some{Cm.Skipped{List.length(&2, Cm.Fate, pre)}} : Maybe<&2, Cm.Note>}

law commit_answer_skip_without_failure:
  for +pre: List<&2, Cm.Fate>
  for +post: List<&2, Cm.Fate>
  for clean: {Nat.is_eq(nfailed(List.append(&2, Cm.Fate, pre, Cm.Untried{} <> post)), 0n) == True{} : Bool}
  {is_failure(Cm.answer(List.append(&2, Cm.Fate, pre, Cm.Untried{} <> post))) == False{} : Bool} & {List.get(&2, Cm.Note, notes_of(Cm.answer(List.append(&2, Cm.Fate, pre, Cm.Untried{} <> post))), List.length(&2, Cm.Fate, pre)) == Some{Cm.Skipped{List.length(&2, Cm.Fate, List.append(&2, Cm.Fate, pre, Cm.Untried{} <> post))}} : Maybe<&2, Cm.Note>}

law commit_gate_creates_on_seen:
  for +s: List<&2, String>
  {Cm.gate(Cm.OnSeen{s}, Cm.Absent{}) == Cm.Proceed{} : Cm.Gate}

law commit_gate_seen_digest_proceeds:
  for +pre: List<&2, String>
  for +g: String
  for +post: List<&2, String>
  for +e: Bool
  {Cm.gate(Cm.OnSeen{List.append(&2, String, pre, g <> post)}, Cm.Present{g, e}) == Cm.Proceed{} : Cm.Gate}

law commit_gate_unseen_refused:
  for +s: List<&2, String>
  for +g: String
  for +e: Bool
  for go: {DocCommit.proceeds(Cm.gate(Cm.OnSeen{s}, Cm.Present{g, e})) == True{} : Bool}
  exs w: StrAt
  {s == str_at(w, g) : List<&2, String>}

law commit_gate_on_seen_never_stale:
  for +s: List<&2, String>
  for +d: Cm.Disk
  {stale(Cm.gate(Cm.OnSeen{s}, d)) == False{} : Bool}

law commit_gate_on_bytes:
  for +g: String
  {Cm.gate(Cm.OnBytes{}, Cm.Absent{}) == Cm.Stale{} : Cm.Gate} & {Cm.gate(Cm.OnBytes{}, Cm.Present{g, True{}}) == Cm.Proceed{} : Cm.Gate} & {Cm.gate(Cm.OnBytes{}, Cm.Present{g, False{}}) == Cm.Stale{} : Cm.Gate}

law commit_seen_ignores_old_copy:
  for +d: String
  for +pre: List<&2, String>
  for +post: List<&2, String>
  {Cm.seen(d, List.append(&2, String, pre, d <> post)) == Cm.seen(d, List.append(&2, String, pre, post)) : List<&2, String>}

law commit_seen_fresh:
  for +d: String
  for +s: List<&2, String>
  for new: {fresh(d, s) == True{} : Bool}
  {Cm.seen(d, s) == d <> List.take(&2, String, s, 7n) : List<&2, String>}

law commit_sweep_keeps_held:
  for +h: String
  for +pre: List<&2, Cm.Ent>
  for +n: String
  for +post: List<&2, Cm.Ent>
  {Cm.gone(h, []) == [] : List<&2, Nat>} & {Cm.gone(h, List.append(&2, Cm.Ent, pre, Cm.Ent{n, True{}} <> post)) == List.append(&2, Nat, Cm.gone(h, pre), shift(1n+List.length(&2, Cm.Ent, pre), Cm.gone(h, post))) : List<&2, Nat>}

law commit_sweep_keeps_unprefixed:
  for +h: String
  for +pre: List<&2, Cm.Ent>
  for +n: String
  for +held: Bool
  for +post: List<&2, Cm.Ent>
  for other: {String.starts_with(n, DocCommit.tmp_prefix(h)) == False{} : Bool}
  {Cm.gone(h, List.append(&2, Cm.Ent, pre, Cm.Ent{n, held} <> post)) == List.append(&2, Nat, Cm.gone(h, pre), shift(1n+List.length(&2, Cm.Ent, pre), Cm.gone(h, post))) : List<&2, Nat>}

law commit_sweep_removes_free_temp:
  for +h: String
  for +pre: List<&2, Cm.Ent>
  for +rest: String
  for +post: List<&2, Cm.Ent>
  {Cm.gone(h, List.append(&2, Cm.Ent, pre, Cm.Ent{String.append(DocCommit.tmp_prefix(h), rest), False{}} <> post)) == List.append(&2, Nat, Cm.gone(h, pre), List.length(&2, Cm.Ent, pre) <> shift(1n+List.length(&2, Cm.Ent, pre), Cm.gone(h, post))) : List<&2, Nat>}

law commit_sweep_spares_other_targets:
  for +h: String
  for +g: String
  for +rest: String
  for +held: Bool
  for +pre: List<&2, Cm.Ent>
  for +post: List<&2, Cm.Ent>
  for hd: {dashless(h) == True{} : Bool}
  for gd: {dashless(g) == True{} : Bool}
  for ne: {LawsBase.text_same(h, g) == False{} : Bool}
  {Cm.gone(h, List.append(&2, Cm.Ent, pre, Cm.Ent{String.append(DocCommit.tmp_prefix(g), rest), held} <> post)) == List.append(&2, Nat, Cm.gone(h, pre), shift(1n+List.length(&2, Cm.Ent, pre), Cm.gone(h, post))) : List<&2, Nat>}
