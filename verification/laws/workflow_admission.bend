import Base
import ../bend/workflow.bend as W
import ../bend/workflow_admission.bend as A
import ../bend/ffi_workflow_admission.bend as F
import ../bend/wire.bend as Wr
import ./base.bend as B
import ./workflow/model.bend as Old

law wa_ended_ordinal_replays:
  for +s: W.Sts
  for +k: Nat
  for +rows: List<&2, W.Row>
  for ended: {Old.wf_ended(s) == True{} : Bool}
  {A.admit(Some{s}, k, rows) == W.Ended{} : W.Admit}

law wa_live_ordinal_reattaches:
  for +s: W.Sts
  for +k: Nat
  for +rows: List<&2, W.Row>
  for live: {Old.wf_ended(s) == False{} : Bool}
  {A.admit(Some{s}, k, rows) == W.Reattach{} : W.Admit}

law wa_reuses_first_answered:
  for +k: Nat
  for +pre: List<&2, W.Row>
  for +s: W.Sts
  for +post: List<&2, W.Row>
  for first: {Old.wf_has(pre, k) == False{} : Bool}
  for answered: {Old.wf_answered(s) == True{} : Bool}
  {A.admit(None{}, k, List.append(&2, W.Row, pre, W.Row{k, s} <> post)) == W.Reuse{List.length(&2, W.Row, pre)} : W.Admit}

law wa_uncached_call_spawns:
  for +k: Nat
  for +rows: List<&2, W.Row>
  for miss: {Old.wf_has(rows, k) == False{} : Bool}
  {A.admit(None{}, k, rows) == W.Spawn{} : W.Admit}

def wa_spawn_count(a: W.Admit) -> Nat:
  match a:
    case W.Ended{}:
      0n
    case W.Reattach{}:
      0n
    case W.Reuse{i}:
      0n
    case W.Spawn{}:
      1n
    case W.Refused{}:
      0n

def wa_fresh_calls(keys: List<&2, Nat>) -> Nat:
  match keys:
    case Nil{}:
      0n
    case key <> rest:
      Nat.add(wa_spawn_count(A.admit(None{}, key, [])), wa_fresh_calls(rest))

law wa_total_calls_never_exhaust:
  for +keys: List<&2, Nat>
  {wa_fresh_calls(keys) == List.length(&2, Nat, keys) : Nat}

law wa_concurrency_effective:
  for +c: Nat
  for +cap: Nat
  {Bool.and(Nat.is_le(A.concurrency(c, cap), c), Old.wf_conc_ok(A.concurrency(c, cap), c, cap)) == True{} : Bool}

def wa_req_fits(q: F.Req) -> Bool:
  match q:
    case F.AdmitReq{prior, k, +rows}:
      Bool.and(B.wire_fits(k), Bool.and(B.wire_fits(List.length(&2, W.Row, rows)), Old.wfw_rows_fit(rows)))
    case F.ConcurrencyReq{c, cap}:
      Bool.and(B.wire_fits(c), B.wire_fits(cap))

def wa_spell_req(q: F.Req, rest: String) -> String:
  match q:
    case F.AdmitReq{prior, k, rows}:
      Wr.put_nat(0n, Old.wfw_spell_prior(prior, Wr.put_nat(k, Old.wfw_spell_rows(rows, rest))))
    case F.ConcurrencyReq{c, cap}:
      Wr.put_nat(1n, Wr.put_nat(c, Wr.put_nat(cap, rest)))

def wa_spell_answer(q: F.Req) -> String:
  match q:
    case F.AdmitReq{prior, k, rows}:
      Old.wfw_spell_admit(A.admit(prior, k, rows), "")
    case F.ConcurrencyReq{c, cap}:
      Wr.put_nat(A.concurrency(c, cap), "")

law wa_reads_spelled_request:
  for +q: F.Req
  for +rest: String
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.get_req(wa_spell_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<F.Req>}

law wa_answers_spelled:
  for +q: F.Req
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.ffi(wa_spell_req(q, "")) == wa_spell_answer(q) : String}

law wa_left_over_spelled:
  for +q: F.Req
  for +c: Char
  for +rest: String
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.ffi(wa_spell_req(q, SCon{c, rest})) == Wr.err("workflow_admission: input left over") : String}

def wa_decoded(input: String, d: Wr.Dec<F.Req>) -> Type:
  match d:
    case Wr.Got{+q, rest}:
      {(input, wa_req_fits(q)) == (wa_spell_req(q, rest), True{}) : String & Bool}
    case Wr.Bad{}:
      Unit

law wa_reader_exact:
  for +input: String
  wa_decoded(input, F.get_req(input))

law wa_malformed_unless_request:
  for +input: String
  for other: {String.eq(F.ffi(input), Wr.err("workflow_admission: malformed request")) == False{} : Bool}
  exs q: F.Req
  exs rest: String
  {(input, wa_req_fits(q)) == (wa_spell_req(q, rest), True{}) : String & Bool}
