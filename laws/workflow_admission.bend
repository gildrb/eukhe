# eukhe: unbounded workflow admission and its compiled wire entry.
# WA1: existing ordinals replay ended rows or reattach live rows.
# WA2: new ordinals reuse the first earlier answered row of their key.
# WA3: every other call spawns; total calls never exhaust admission.
# WA4: concurrency is the requested value, reduced only by a nonzero cap.
# WA5: the compiled entry reads exactly the no-pool grammar and emits only
# its admission or concurrency result; malformed/trailing input errors.
# The old bounded workflow model and its requirements are unchanged.
# Runtime cancellation, explicit budgets, scopes and semaphore scheduling
# are outside this pure entry; these laws do not claim those guarantees.

import Base
import ../bend/workflow.bend as W
import ../bend/workflow_admission.bend as A
import ../bend/ffi_workflow_admission.bend as F
import ../bend/wire.bend as Wr
import ./base.bend as B
import ./workflow/model.bend as Old

# WA1: ended ordinals replay, regardless of earlier rows or key.
# Rejects duplicate spawning and treating failures as live work.
law wa_ended_ordinal_replays:
  for +s: W.Sts
  for +k: Nat
  for +rows: List<&2, W.Row>
  for ended: {Old.wf_ended(s) == True{} : Bool}
  {A.admit(Some{s}, k, rows) == W.Ended{} : W.Admit}

# WA1: queued/running ordinals reattach without starting another agent.
# Rejects replaying a still-live row or spawning its ordinal twice.
law wa_live_ordinal_reattaches:
  for +s: W.Sts
  for +k: Nat
  for +rows: List<&2, W.Row>
  for live: {Old.wf_ended(s) == False{} : Bool}
  {A.admit(Some{s}, k, rows) == W.Reattach{} : W.Admit}

# WA2: with no earlier answered match in pre, the answered row after pre
# is reused at its ordinal, irrespective of later duplicates in post.
# Premises admit nonempty pre/post and finished or cached answers.
# Rejects wrong-key/failed reuse, last-match selection and index drift.
law wa_reuses_first_answered:
  for +k: Nat
  for +pre: List<&2, W.Row>
  for +s: W.Sts
  for +post: List<&2, W.Row>
  for first: {Old.wf_has(pre, k) == False{} : Bool}
  for answered: {Old.wf_answered(s) == True{} : Bool}
  {A.admit(None{}, k, List.append(&2, W.Row, pre, W.Row{k, s} <> post)) == W.Reuse{List.length(&2, W.Row, pre)} : W.Admit}

# WA3: a new ordinal without an answered key spawns for all earlier rows.
# Nonempty rows of unrelated keys or unfinished statuses are included.
# Rejects any harness lifetime refusal or treating unfinished rows as cache.
law wa_uncached_call_spawns:
  for +k: Nat
  for +rows: List<&2, W.Row>
  for miss: {Old.wf_has(rows, k) == False{} : Bool}
  {A.admit(None{}, k, rows) == W.Spawn{} : W.Admit}

# Observe spawned decisions, not the model's internal representation.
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

# Each item is a distinct new ordinal; keys may repeat. No earlier-run
# answers are available. This observes the same admission used by ffi.
def wa_fresh_calls(keys: List<&2, Nat>) -> Nat:
  match keys:
    case Nil{}:
      0n
    case key <> rest:
      Nat.add(wa_spawn_count(A.admit(None{}, key, [])), wa_fresh_calls(rest))

# WA3: for an arbitrary total number of calls, including repeated keys,
# every new ordinal spawns. There is no finite lifetime allowance to drain.
# Rejects a fixed maximum, key-based cutoff or an accidentally retained pool.
law wa_total_calls_never_exhaust:
  for +keys: List<&2, Nat>
  {wa_fresh_calls(keys) == List.length(&2, Nat, keys) : Nat}

# WA4: the result is at most the requested concurrency; with cap zero it
# equals the request; otherwise it is the smaller of request and cap.
# Rejects ignoring the cap, raising concurrency or zero meaning no agents.
law wa_concurrency_effective:
  for +c: Nat
  for +cap: Nat
  {Bool.and(Nat.is_le(A.concurrency(c, cap), c), Old.wf_conc_ok(A.concurrency(c, cap), c, cap)) == True{} : Bool}

# WA5's grammar is the old status/prior/row spelling, without a pool;
# tag 1 contains concurrency and cap, with no lifetime-max field.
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

# Admission is pinned by WA1-WA3; concurrency by WA4. Only the result,
# not a pool or a lifetime maximum, belongs on the reply wire.
def wa_spell_answer(q: F.Req) -> String:
  match q:
    case F.AdmitReq{prior, k, rows}:
      Old.wfw_spell_admit(A.admit(prior, k, rows), "")
    case F.ConcurrencyReq{c, cap}:
      Wr.put_nat(A.concurrency(c, cap), "")

# WA5: all grammar-spelled requests within the wire's numeric range read
# back, leaving precisely the supplied suffix. Rejects dropped fields,
# invented pool/max fields, wrong tags and reordered rows.
law wa_reads_spelled_request:
  for +q: F.Req
  for +rest: String
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.get_req(wa_spell_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<F.Req>}

# WA5: the production entry returns the grammar's result bytes, for all
# valid requests, not merely the entry's own encoder/decoder round trip.
law wa_answers_spelled:
  for +q: F.Req
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.ffi(wa_spell_req(q, "")) == wa_spell_answer(q) : String}

# WA5: any trailing character is an error, including an old pool or max
# field. Rejects accepting otherwise-valid overlong requests.
law wa_left_over_spelled:
  for +q: F.Req
  for +c: Char
  for +rest: String
  for fits: {wa_req_fits(q) == True{} : Bool}
  {F.ffi(wa_spell_req(q, SCon{c, rest})) == Wr.err("workflow_admission: input left over") : String}

# An accepted prefix is exactly one grammar-spelled request that fits.
# Bad is unconstrained here; wa_reads_spelled_request forbids rejecting a
# valid spelling, and wa_malformed_unless_request covers the error path.
def wa_decoded(input: String, d: Wr.Dec<F.Req>) -> Type:
  match d:
    case Wr.Got{+q, rest}:
      {(input, wa_req_fits(q)) == (wa_spell_req(q, rest), True{}) : String & Bool}
    case Wr.Bad{}:
      Unit

# WA5: arbitrary input accepted by the reader has canonical tags, exact
# field order/counts and valid numbers. Rejects defaulted/missing fields,
# unknown tags and noncanonical numeric spellings on any accepted prefix.
law wa_reader_exact:
  for +input: String
  wa_decoded(input, F.get_req(input))

# WA5: every answer other than malformed requires a valid request prefix;
# even the trailing-input error cannot conceal a malformed request.
# Rejects unknown tags or missing fields answered as requests.
law wa_malformed_unless_request:
  for +input: String
  for other: {String.eq(F.ffi(input), Wr.err("workflow_admission: malformed request")) == False{} : Bool}
  exs q: F.Req
  exs rest: String
  {(input, wa_req_fits(q)) == (wa_spell_req(q, rest), True{}) : String & Bool}
