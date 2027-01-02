import Base
import ../../bend/workflow.bend as W
import ../../bend/workflow_admission.bend as A
import ../../laws/workflow/model.bend as Workflow
import ./base.bend as LA

def replay.choose(hit: Bool, -i: Nat, -next: Maybe<&2, Nat>, -k: Nat, -tail: List<&2, Nat>, -later: Bool, ih: {Workflow.wf_record_spawn(A.admit.fresh(next), k, tail) == List.filter.put(Nat, k, tail, Bool.not(later)) : List<&2, Nat>}) -> {Workflow.wf_record_spawn(A.admit.fresh(W.found.at(hit, i, next)), k, tail) == List.filter.put(Nat, k, tail, Bool.not(Bool.or(hit, later))) : List<&2, Nat>}:
  match hit:
    case True{}:
      {==}
    case False{}:
      ih

def replay.fresh(rows: List<&2, W.Row>, +k: Nat, -i: Nat, -tail: List<&2, Nat>) -> {Workflow.wf_record_spawn(A.admit.fresh(W.found(rows, k, i)), k, tail) == List.filter.put(Nat, k, tail, Bool.not(Workflow.wf_has(rows, k))) : List<&2, Nat>}:
  match rows:
    case Nil{}:
      {==}
    case W.Row{+key, +s} <> rest:
      %LA.pw.hit(k, key, s) : {Workflow.wf_record_spawn(A.admit.fresh(W.found.at(_, i, W.found(rest, k, 1n+i))), k, tail) == List.filter.put(Nat, k, tail, Bool.not(Workflow.wf_has(W.Row{key, s} <> rest, k))) : List<&2, Nat>}
      replay.choose(Bool.and(Nat.is_eq(key, k), Workflow.wf_answered(s)), i, W.found(rest, k, 1n+i), k, tail, Workflow.wf_has(rest, k), replay.fresh(rest, k, 1n+i, tail))

def replay.retry(s: W.Sts, -k: Nat, -rows: List<&2, W.Row>, -tail: List<&2, Nat>) -> {Workflow.wf_record_spawn(A.admit(Some{s}, k, rows), k, tail) == tail : List<&2, Nat>}:
  match s:
    case W.Queued{}:
      {==}
    case W.Running{}:
      {==}
    case W.Finished{}:
      {==}
    case W.Erred{}:
      {==}
    case W.Cancelled{}:
      {==}
    case W.Cached{}:
      {==}

def replay.keys(+rows: List<&2, W.Row>, calls: List<&2, Workflow.WfCall>) -> {Workflow.wf_spawn_keys(rows, calls) == Workflow.wf_outstanding(rows, Workflow.wf_fresh_keys(calls)) : List<&2, Nat>}:
  match calls:
    case Nil{}:
      {==}
    case Workflow.WfCall{Some{s}, k} <> rest:
      %replay.keys(rows, rest) : {Workflow.wf_record_spawn(A.admit(Some{s}, k, rows), k, Workflow.wf_spawn_keys(rows, rest)) == _ : List<&2, Nat>}
      replay.retry(s, k, rows, Workflow.wf_spawn_keys(rows, rest))
    case Workflow.WfCall{None{}, k} <> rest:
      %replay.keys(rows, rest) : {Workflow.wf_record_spawn(A.admit(None{}, k, rows), k, Workflow.wf_spawn_keys(rows, rest)) == List.filter.put(Nat, k, _, Bool.not(Workflow.wf_has(rows, k))) : List<&2, Nat>}
      replay.fresh(rows, k, 0n, Workflow.wf_spawn_keys(rows, rest))

def replay.and_comm(a: Bool, b: Bool) -> {Bool.and(a, b) == Bool.and(b, a) : Bool}:
  match a b:
    case True{} True{}:
      {==}
    case True{} False{}:
      {==}
    case False{} True{}:
      {==}
    case False{} False{}:
      {==}

def replay.put(answered: Bool, +k: Nat, +key: Nat, -cache: List<&2, Nat>) -> {W.member(k, List.filter.put(Nat, key, cache, answered)) == Bool.or(Bool.and(Nat.is_eq(key, k), answered), W.member(k, cache)) : Bool}:
  match answered:
    case True{}:
      %replay.and_comm(True{}, Nat.is_eq(key, k)) : {W.member(k, key <> cache) == Bool.or(_, W.member(k, cache)) : Bool}
      %LA.pw.eq_comm(k, key) : {W.member(k, key <> cache) == Bool.or(_, W.member(k, cache)) : Bool}
      {==}
    case False{}:
      %replay.and_comm(False{}, Nat.is_eq(key, k)) : {W.member(k, cache) == Bool.or(_, W.member(k, cache)) : Bool}
      {==}

def replay.member(rows: List<&2, W.Row>, +k: Nat) -> {W.member(k, Workflow.wf_answer_keys(rows)) == Workflow.wf_has(rows, k) : Bool}:
  match rows:
    case Nil{}:
      {==}
    case W.Row{key, s} <> rest:
      %replay.member(rest, k) : {W.member(k, Workflow.wf_answer_keys(W.Row{key, s} <> rest)) == Bool.or(Bool.and(Nat.is_eq(key, k), Workflow.wf_answered(s)), _) : Bool}
      replay.put(Workflow.wf_answered(s), k, key, Workflow.wf_answer_keys(rest))

def replay.one(hit: Bool, -k: Nat, -tail: List<&2, Nat>) -> {Nat.add(W.cost.go(hit), List.length(&2, Nat, tail)) == List.length(&2, Nat, List.filter.put(Nat, k, tail, Bool.not(hit))) : Nat}:
  match hit:
    case True{}:
      {==}
    case False{}:
      {==}

def replay.count(+rows: List<&2, W.Row>, keys: List<&2, Nat>) -> {W.resumed(Workflow.wf_answer_keys(rows), keys) == List.length(&2, Nat, Workflow.wf_outstanding(rows, keys)) : Nat}:
  match keys:
    case Nil{}:
      {==}
    case +k <> rest:
      %replay.member(rows, k) : {W.resumed(Workflow.wf_answer_keys(rows), k <> rest) == List.length(&2, Nat, List.filter.put(Nat, k, Workflow.wf_outstanding(rows, rest), Bool.not(_))) : Nat}
      %Equal.sym(Nat, W.resumed(Workflow.wf_answer_keys(rows), rest), List.length(&2, Nat, Workflow.wf_outstanding(rows, rest)), replay.count(rows, rest)) : {Nat.add(W.cost(k, Workflow.wf_answer_keys(rows)), _) == List.length(&2, Nat, List.filter.put(Nat, k, Workflow.wf_outstanding(rows, rest), Bool.not(W.member(k, Workflow.wf_answer_keys(rows))))) : Nat}
      replay.one(W.member(k, Workflow.wf_answer_keys(rows)), k, Workflow.wf_outstanding(rows, rest))

def Workflow.wf_replay_safety(rows, calls):
  (replay.keys(rows, calls), replay.count(rows, Workflow.wf_fresh_keys(calls)))
