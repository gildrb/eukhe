import Base
import ../bend/ffi_retry.bend as Fr
import ../bend/retry.bend as R
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law retry_never_parked:
  for limit: Bool
  for status: Maybe<&2, Nat>
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  {R.retryable(R.Facts{True{}, limit, status, kind, text}) == False{} : Bool}

law retry_never_limit:
  for parked: Bool
  for status: Maybe<&2, Nat>
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  {R.retryable(R.Facts{parked, True{}, status, kind, text}) == False{} : Bool}

law retry_never_client_error:
  for parked: Bool
  for limit: Bool
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  for s: Nat
  for below: {Nat.is_lt(s, 500n) == True{} : Bool}
  for not408: {Nat.is_eq(s, 408n) == False{} : Bool}
  for not409: {Nat.is_eq(s, 409n) == False{} : Bool}
  for not429: {Nat.is_eq(s, 429n) == False{} : Bool}
  {R.retryable(R.Facts{parked, limit, Some{s}, kind, text}) == False{} : Bool}

law retry_only_retryable:
  for parked: Bool
  for limit: Bool
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  for s: Nat
  for retried: {R.retryable(R.Facts{parked, limit, Some{s}, kind, text}) == True{} : Bool}
  {Bool.or(Nat.is_ge(s, 500n), Bool.or(Nat.is_eq(s, 408n), Bool.or(Nat.is_eq(s, 409n), Nat.is_eq(s, 429n)))) == True{} : Bool}

law retry_status_first:
  for parked: Bool
  for limit: Bool
  for s: Nat
  for k1: Maybe<&2, R.Cause>
  for t1: Bool
  for k2: Maybe<&2, R.Cause>
  for t2: Bool
  {R.retryable(R.Facts{parked, limit, Some{s}, k1, t1}) == R.retryable(R.Facts{parked, limit, Some{s}, k2, t2}) : Bool}

law retry_kind_before_text:
  for parked: Bool
  for limit: Bool
  for k: R.Cause
  for known: {R.Cause.known(k) == True{} : Bool}
  for t1: Bool
  for t2: Bool
  {R.retryable(R.Facts{parked, limit, None{}, Some{k}, t1}) == R.retryable(R.Facts{parked, limit, None{}, Some{k}, t2}) : Bool}

law retry_server_errors:
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  for s: Nat
  for server: {Nat.is_lt(s, 500n) == False{} : Bool}
  {R.retryable(R.Facts{False{}, False{}, Some{s}, kind, text}) == True{} : Bool}

law retry_listed_statuses:
  for kind: Maybe<&2, R.Cause>
  for text: Bool
  {[R.retryable(R.Facts{False{}, False{}, Some{408n}, kind, text}), R.retryable(R.Facts{False{}, False{}, Some{409n}, kind, text}), R.retryable(R.Facts{False{}, False{}, Some{429n}, kind, text})] == [True{}, True{}, True{}] : List<&2, Bool>}

law retry_transient_kinds:
  for text: Bool
  {[R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Overloaded{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.RateLimit{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.ServerError{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.StreamDrop{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.StreamStalled{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.StreamRepeating{}}, text})] == [True{}, True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

law retry_permanent_kinds:
  for text: Bool
  {[R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Refusal{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Safety{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.PaymentRequired{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Auth{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Permission{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.InvalidRequest{}}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.MalformedResponse{}}, text})] == [False{}, False{}, False{}, False{}, False{}, False{}, False{}] : List<&2, Bool>}

law retry_text_decides:
  for text: Bool
  {[R.retryable(R.Facts{False{}, False{}, None{}, None{}, text}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Unknown{}}, text})] == [text, text] : List<&2, Bool>}

law retry_classifier_example:
  {[R.retryable(R.Facts{False{}, False{}, Some{429n}, None{}, False{}}), R.retryable(R.Facts{False{}, False{}, Some{200n}, Some{R.Overloaded{}}, True{}}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Unknown{}}, True{}}), R.retryable(R.Facts{False{}, False{}, None{}, Some{R.Auth{}}, True{}}), R.retryable(R.Facts{True{}, False{}, Some{503n}, None{}, True{}})] == [True{}, False{}, True{}, False{}, False{}] : List<&2, Bool>}

law retry_after_respected:
  for jitter: Nat
  for s: Nat
  for cap: Nat
  {R.Delay.respects(R.wait(jitter, Some{s}, cap), s) == True{} : Bool}

law retry_refuses_past_cap:
  for jitter: Nat
  for s: Nat
  for cap: Nat
  for capped: {Nat.is_gt(cap, 0n) == True{} : Bool}
  for over: {Nat.is_gt(s, cap) == True{} : Bool}
  {R.wait(jitter, Some{s}, cap) == R.Refused{s, cap} : R.Delay}

law retry_wait_within_cap:
  for jitter: Nat
  for s: Nat
  for cap: Nat
  for within: {Nat.is_le(s, cap) == True{} : Bool}
  {R.wait(jitter, Some{s}, cap) == R.After{Nat.max(jitter, s)} : R.Delay}

def rs.held(w: R.Delay) -> Maybe<&2, Nat>:
  match w:
    case R.After{ms}:
      Some{ms}
    case R.Refused{server, cap}:
      None{}

law retry_wait_saturation_exact:
  for jitter: Nat
  for s: Nat
  for cap: Nat
  for c: Nat
  for capped: {Nat.is_gt(cap, 0n) == True{} : Bool}
  for above: {Nat.is_gt(c, cap) == True{} : Bool}
  {rs.held(R.wait(jitter, Some{Nat.min(s, c)}, cap)) == rs.held(R.wait(jitter, Some{s}, cap)) : Maybe<&2, Nat>}

def rs.twice(k: Nat, +b: Nat) -> Nat:
  match k:
    case 0n:
      b
    case 1n+j:
      rs.twice(j, Nat.add(b, b))

law retry_step_exact:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  {R.jitter.step(base, attempt, cap) == Nat.min(rs.twice(Nat.sub(attempt, 1n), base), cap) : Nat}

law retry_step_example:
  {[R.jitter.step(100n, 1n, 600n), R.jitter.step(100n, 2n, 600n), R.jitter.step(100n, 3n, 600n), R.jitter.step(100n, 4n, 600n), R.jitter.step(100n, 40n, 600n)] == [100n, 200n, 400n, 600n, 600n] : List<&2, Nat>}

def rs.step(+base: Nat, attempt: Nat, +cap: Nat) -> Nat:
  Nat.min(rs.twice(Nat.sub(attempt, 1n), base), cap)

def rs.before(w: R.Delay, +bound: Nat) -> Bool:
  match w:
    case R.After{ms}:
      Nat.is_lt(ms, bound)
    case R.Refused{server, cap}:
      False{}

law retry_wait_zero_step:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for none: {Bool.or(Nat.is_eq(base, 0n), Nat.is_eq(cap, 0n)) == True{} : Bool}
  {R.retry_wait(base, attempt, cap, draw, None{}) == R.After{0n} : R.Delay}

law retry_wait_jitter_below_step:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for positive: {Nat.is_gt(rs.step(base, attempt, cap), 0n) == True{} : Bool}
  {rs.before(R.retry_wait(base, attempt, cap, draw, None{}), rs.step(base, attempt, cap)) == True{} : Bool}

law retry_wait_jitter_spread:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for j: Nat
  for below: {Nat.is_lt(j, rs.step(base, attempt, cap)) == True{} : Bool}
  {R.retry_wait(base, attempt, cap, j, None{}) == R.After{j} : R.Delay}

law retry_wait_jitter_periodic:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  {R.retry_wait(base, attempt, cap, Nat.add(rs.step(base, attempt, cap), draw), None{}) == R.retry_wait(base, attempt, cap, draw, None{}) : R.Delay}

law retry_wait_server_within:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for s: Nat
  for ms: Nat
  for within: {Bool.or(Nat.is_eq(cap, 0n), Nat.is_le(s, cap)) == True{} : Bool}
  for own: {R.retry_wait(base, attempt, cap, draw, None{}) == R.After{ms} : R.Delay}
  {R.retry_wait(base, attempt, cap, draw, Some{s}) == R.After{Nat.max(ms, s)} : R.Delay}

law retry_wait_server_past_cap:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for s: Nat
  for capped: {Nat.is_gt(cap, 0n) == True{} : Bool}
  for over: {Nat.is_gt(s, cap) == True{} : Bool}
  {R.retry_wait(base, attempt, cap, draw, Some{s}) == R.Refused{s, cap} : R.Delay}

def rs.ints(k: Nat, +a: Nat) -> List<&2, Nat>:
  match k:
    case 0n:
      Nil{}
    case 1n+j:
      a <> rs.ints(j, 1n+a)

def rs.tried(+x: Nat, ts: List<&2, R.Tried>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> rest:
      match t:
        case R.Tried{at, w}:
          Bool.or(Nat.is_eq(at, x), rs.tried(x, rest))

def rs.all_tried(xs: List<&2, Nat>, +ts: List<&2, R.Tried>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(rs.tried(x, ts), rs.all_tried(rest, ts))

def rs.wait.pick(hit: Bool, w: Maybe<&2, Nat>, +acc: Nat) -> Nat:
  match hit:
    case True{}:
      Maybe.default(&2, Nat, w, 0n)
    case False{}:
      acc

def rs.wait(+x: Nat, ts: List<&2, R.Tried>, +acc: Nat) -> Nat:
  match ts:
    case Nil{}:
      acc
    case t <> rest:
      match t:
        case R.Tried{at, w}:
          rs.wait(x, rest, rs.wait.pick(Nat.is_eq(at, x), w, acc))

def rs.count(ts: List<&2, R.Tried>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case t <> rest:
      1n+rs.count(rest)

def rs.newest(ts: List<&2, R.Tried>, +t: R.Tried) -> Nat:
  match ts:
    case Nil{}:
      match t:
        case R.Tried{at, w}:
          at
    case u <> rest:
      rs.newest(rest, u)

def rs.rank.pick(above: Bool, +last: Nat, +x: Nat, +len: Nat) -> Nat:
  match above:
    case True{}:
      Nat.sub(x, 1n+last)
    case False{}:
      Nat.add(x, Nat.sub(len, 1n+last))

def rs.rank(+last: Nat, +x: Nat, +len: Nat) -> Nat:
  rs.rank.pick(Nat.is_gt(x, last), last, x, len)

def rs.return_wait(+x: Nat, +len: Nat, +ts: List<&2, R.Tried>, +base: Nat, +max: Nat) -> Nat:
  Nat.max(Nat.min(rs.twice(Nat.sub(rs.count(ts), len), base), max), rs.wait(x, ts, 0n))

def rs.may_return(+x: Nat, +len: Nat, +ts: List<&2, R.Tried>, +base: Nat, +max: Nat) -> Bool:
  Bool.and(Nat.is_gt(rs.return_wait(x, len, ts, base, max), 0n), Nat.is_le(rs.return_wait(x, len, ts, base, max), max))

def rs.fresh_switch(m: Maybe<&2, R.Switch>, +ts: List<&2, R.Tried>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      match s:
        case R.Switch{to, w}:
          Bool.and(Bool.not(rs.tried(to, ts)), Nat.is_eq(w, 0n))

def rs.is_switch(m: Maybe<&2, R.Switch>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      True{}

law failover_visits_once:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  for to: Nat
  for w: Nat
  for got: {R.next(len, ts, p) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  for tried: {rs.tried(to, ts) == True{} : Bool}
  {rs.all_tried(rs.ints(len, 0n), ts) == True{} : Bool}

law failover_never_twice_in_a_row:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for p: R.Policy
  for to: Nat
  for w: Nat
  for got: {R.next(len, t <> rest, p) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  {Nat.is_eq(to, rs.newest(rest, t)) == False{} : Bool}

law failover_return_waits:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  for to: Nat
  for w: Nat
  for got: {R.next(len, ts, p) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  for tried: {rs.tried(to, ts) == True{} : Bool}
  {Nat.is_gt(w, 0n) == True{} : Bool} & {Nat.is_ge(w, rs.wait(to, ts, 0n)) == True{} : Bool}

law failover_delay_capped:
  for len: Nat
  for ts: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for to: Nat
  for w: Nat
  for got: {R.next(len, ts, R.Policy{switches, base, max}) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  {Nat.is_le(w, max) == True{} : Bool}

law failover_bounded:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for to: Nat
  for w: Nat
  for got: {R.next(len, t <> rest, R.Policy{switches, base, max}) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  {Nat.is_lt(rs.count(rest), switches) == True{} : Bool}

law failover_in_chain:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  for to: Nat
  for w: Nat
  for got: {R.next(len, ts, p) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  {Nat.is_lt(to, len) == True{} : Bool}

law failover_fresh_progress:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for x: Nat
  for budget: {Nat.is_lt(rs.count(rest), switches) == True{} : Bool}
  for chain: {Nat.is_lt(x, len) == True{} : Bool}
  for fresh: {rs.tried(x, t <> rest) == False{} : Bool}
  {rs.fresh_switch(R.next(len, t <> rest, R.Policy{switches, base, max}), t <> rest) == True{} : Bool}

law failover_fresh_nearest:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for p: R.Policy
  for to: Nat
  for w: Nat
  for x: Nat
  for got: {R.next(len, t <> rest, p) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  for chain: {Nat.is_lt(x, len) == True{} : Bool}
  for fresh: {rs.tried(x, t <> rest) == False{} : Bool}
  {Nat.is_le(rs.rank(rs.newest(rest, t), to, len), rs.rank(rs.newest(rest, t), x, len)) == True{} : Bool}

law failover_return_backoff:
  for len: Nat
  for ts: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for to: Nat
  for w: Nat
  for got: {R.next(len, ts, R.Policy{switches, base, max}) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  for tried: {rs.tried(to, ts) == True{} : Bool}
  {w == rs.return_wait(to, len, ts, base, max) : Nat}

law failover_return_progress:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for x: Nat
  for budget: {Nat.is_lt(rs.count(rest), switches) == True{} : Bool}
  for all: {rs.all_tried(rs.ints(len, 0n), t <> rest) == True{} : Bool}
  for chain: {Nat.is_lt(x, len) == True{} : Bool}
  for other: {Nat.is_eq(x, rs.newest(rest, t)) == False{} : Bool}
  for may: {rs.may_return(x, len, t <> rest, base, max) == True{} : Bool}
  {rs.is_switch(R.next(len, t <> rest, R.Policy{switches, base, max})) == True{} : Bool}

law failover_return_nearest:
  for len: Nat
  for t: R.Tried
  for rest: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for to: Nat
  for w: Nat
  for x: Nat
  for got: {R.next(len, t <> rest, R.Policy{switches, base, max}) == Some{R.Switch{to, w}} : Maybe<&2, R.Switch>}
  for tried: {rs.tried(to, t <> rest) == True{} : Bool}
  for chain: {Nat.is_lt(x, len) == True{} : Bool}
  for other: {Nat.is_eq(x, rs.newest(rest, t)) == False{} : Bool}
  for may: {rs.may_return(x, len, t <> rest, base, max) == True{} : Bool}
  {Nat.is_le(rs.rank(rs.newest(rest, t), to, len), rs.rank(rs.newest(rest, t), x, len)) == True{} : Bool}

law failover_example:
  {[R.next(3n, [R.Tried{1n, None{}}], R.Policy{8n, 10n, 200n}), R.next(3n, [R.Tried{2n, None{}}], R.Policy{8n, 10n, 200n}), R.next(3n, [R.Tried{0n, None{}}, R.Tried{1n, None{}}, R.Tried{2n, None{}}], R.Policy{8n, 10n, 200n}), R.next(3n, [R.Tried{0n, None{}}, R.Tried{1n, None{}}, R.Tried{2n, None{}}, R.Tried{0n, None{}}], R.Policy{8n, 10n, 200n}), R.next(3n, [R.Tried{0n, Some{50n}}, R.Tried{1n, None{}}, R.Tried{2n, None{}}], R.Policy{8n, 10n, 200n}), R.next(3n, [R.Tried{0n, Some{250n}}, R.Tried{1n, Some{250n}}, R.Tried{2n, None{}}], R.Policy{8n, 10n, 200n})] == [Some{R.Switch{2n, 0n}}, Some{R.Switch{0n, 0n}}, Some{R.Switch{0n, 10n}}, Some{R.Switch{1n, 20n}}, Some{R.Switch{0n, 50n}}, None{}] : List<&2, Maybe<&2, R.Switch>>}

law failover_budget_example:
  {[R.next(2n, [R.Tried{0n, None{}}], R.Policy{1n, 10n, 200n}), R.next(2n, [R.Tried{0n, None{}}, R.Tried{1n, None{}}], R.Policy{1n, 10n, 200n}), R.next(2n, [R.Tried{0n, None{}}, R.Tried{1n, None{}}], R.Policy{8n, 0n, 200n})] == [Some{R.Switch{1n, 0n}}, None{}, None{}] : List<&2, Maybe<&2, R.Switch>>}

def rs.cap_wait(w: Maybe<&2, Nat>, +c: Nat) -> Maybe<&2, Nat>:
  match w:
    case Some{x}:
      Some{Nat.min(x, c)}
    case None{}:
      None{}

def rs.cap_waits(ts: List<&2, R.Tried>, +c: Nat) -> List<&2, R.Tried>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      match t:
        case R.Tried{at, w}:
          R.Tried{at, rs.cap_wait(w, c)} <> rs.cap_waits(rest, c)

law failover_wait_saturation_exact:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  for c: Nat
  for above: {Nat.is_gt(c, R.Policy.max(p)) == True{} : Bool}
  {R.next(len, rs.cap_waits(ts, c), p) == R.next(len, ts, p) : Maybe<&2, R.Switch>}

law failover_base_saturation_exact:
  for len: Nat
  for ts: List<&2, R.Tried>
  for switches: Nat
  for base: Nat
  for max: Nat
  for c: Nat
  for at_least: {Nat.is_le(max, c) == True{} : Bool}
  {R.next(len, ts, R.Policy{switches, Nat.min(base, c), max}) == R.next(len, ts, R.Policy{switches, base, max}) : Maybe<&2, R.Switch>}

law stall_retry_extends:
  for idle: Nat
  for positive: {Nat.is_gt(idle, 0n) == True{} : Bool}
  {Nat.is_lt(idle, R.stall.next(idle)) == True{} : Bool}

law stall_retry_doubles:
  for t: Nat
  {R.stall.next(0n) == 0n : Nat} & {R.stall.next(1n+t) == Nat.add(R.stall.next(t), 2n) : Nat}

law stall_detection_bounded:
  for gs: List<&2, Nat>
  for d: Nat
  {Nat.is_le(R.Idle.at(R.idle(gs, d)), Nat.add(R.idle.life(gs, d), d)) == True{} : Bool}

def rs.calm.keep(past: Bool, +g: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match past:
    case True{}:
      Nil{}
    case False{}:
      g <> rest

def rs.calm(gs: List<&2, Nat>, +d: Nat) -> List<&2, Nat>:
  match gs:
    case Nil{}:
      Nil{}
    case +g <> rest:
      rs.calm.keep(Nat.is_gt(g, d), g, rs.calm(rest, d))

def rs.sum(gs: List<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case g <> rest:
      Nat.add(g, rs.sum(rest))

def rs.past(gs: List<&2, Nat>, +d: Nat) -> Bool:
  match gs:
    case Nil{}:
      False{}
    case +g <> rest:
      Bool.or(Nat.is_gt(g, d), rs.past(rest, d))

def rs.end.of(late: Bool, +gs: List<&2, Nat>, +d: Nat) -> R.Idle:
  match late:
    case True{}:
      R.IdleStall{Nat.add(rs.sum(rs.calm(gs, d)), d)}
    case False{}:
      R.IdleClose{rs.sum(gs)}

def rs.end(gs: List<&2, Nat>, +d: Nat) -> R.Idle:
  match gs:
    case Nil{}:
      R.IdleStall{d}
    case +g <> +rest:
      rs.end.of(rs.past(g <> rest, d), g <> rest, d)

law stall_ends_exact:
  for gs: List<&2, Nat>
  for d: Nat
  {R.idle(gs, d) == rs.end(gs, d) : R.Idle}

law stall_life_sums_calm:
  for gs: List<&2, Nat>
  for d: Nat
  {R.idle.life(gs, d) == rs.sum(rs.calm(gs, d)) : Nat}

def rs.mfits(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{n}:
      LawsBase.wire_fits(n)

def rs.tried_fit(ts: List<&2, R.Tried>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> rest:
      match t:
        case R.Tried{at, w}:
          Bool.and(Bool.and(LawsBase.wire_fits(at), rs.mfits(w)), rs.tried_fit(rest))

def rs.req_fits(q: Fr.Req) -> Bool:
  match q:
    case Fr.QClassify{f}:
      match f:
        case R.Facts{parked, limit, status, kind, text}:
          rs.mfits(status)
    case Fr.QWait{base, attempt, cap, draw, server}:
      Bool.and(Bool.and(LawsBase.wire_fits(base), LawsBase.wire_fits(attempt)), Bool.and(Bool.and(LawsBase.wire_fits(cap), LawsBase.wire_fits(draw)), rs.mfits(server)))
    case Fr.QFailover{len, +ts, p}:
      match p:
        case R.Policy{switches, base, max}:
          Bool.and(Bool.and(LawsBase.wire_fits(len), Bool.and(LawsBase.wire_fits(List.length(&2, R.Tried, ts)), rs.tried_fit(ts))), Bool.and(LawsBase.wire_fits(switches), Bool.and(LawsBase.wire_fits(base), LawsBase.wire_fits(max))))
    case Fr.QStall{idle}:
      LawsBase.wire_fits(idle)

law retry_ffi_request_round_trip:
  for q: Fr.Req
  for +rest: String
  for h: {rs.req_fits(q) == True{} : Bool}
  {Fr.get_req(Fr.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<Fr.Req>}

law retry_ffi_request_exact:
  for +s: String
  for +q: Fr.Req
  for +rest: String
  for h: {Fr.get_req(s) == Wr.Got{q, rest} : Wr.Dec<Fr.Req>}
  {s == Fr.put_req(q, rest) : String}

law retry_ffi_classify:
  for f: R.Facts
  for h: {rs.req_fits(Fr.QClassify{f}) == True{} : Bool}
  {Fr.ffi(Fr.put_req(Fr.QClassify{f}, "")) == Wr.put_bool(R.retryable(f), "") : String}

law retry_ffi_wait:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for server: Maybe<&2, Nat>
  for h: {rs.req_fits(Fr.QWait{base, attempt, cap, draw, server}) == True{} : Bool}
  {Fr.ffi(Fr.put_req(Fr.QWait{base, attempt, cap, draw, server}, "")) == Fr.put_delay(R.retry_wait(base, attempt, cap, draw, server), "") : String}

law retry_ffi_failover:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  for h: {rs.req_fits(Fr.QFailover{len, ts, p}) == True{} : Bool}
  {Fr.ffi(Fr.put_req(Fr.QFailover{len, ts, p}, "")) == Fr.put_switch(R.next(len, ts, p), "") : String}

law retry_ffi_stall:
  for idle: Nat
  for h: {rs.req_fits(Fr.QStall{idle}) == True{} : Bool}
  {Fr.ffi(Fr.put_req(Fr.QStall{idle}, "")) == Wr.put_nat(R.stall.next(idle), "") : String}

law retry_ffi_fits_exists:
  exs q: Fr.Req
  {rs.req_fits(q) == True{} : Bool}

law retry_ffi_example:
  {[Fr.put_req(Fr.QClassify{R.Facts{False{}, True{}, Some{42n}, Some{R.Unknown{}}, True{}}}, ""), Fr.put_req(Fr.QWait{100n, 4n, 200n, 7n, None{}}, ""), Fr.put_req(Fr.QFailover{3n, [R.Tried{0n, None{}}, R.Tried{1n, Some{70n}}], R.Policy{8n, 10n, 200n}}, ""), Fr.put_req(Fr.QStall{30n}, ""), Fr.put_delay(R.After{45n}, ""), Fr.put_delay(R.Refused{90n, 40n}, ""), Fr.put_switch(None{}, ""), Fr.put_switch(Some{R.Switch{1n, 20n}}, "")] == ["0,FT1,42,1,13,T", "1,100,4,200,7,0,", "2,3,2,0,0,1,1,70,8,10,200,", "3,30,", "0,45,", "1,90,40,", "0,", "1,1,20,"] : List<&2, String>}

law retry_wait_plain:
  for jitter: Nat
  for cap: Nat
  {R.wait(jitter, None{}, cap) == R.After{jitter} : R.Delay}

law retry_wait_uncapped:
  for jitter: Nat
  for s: Nat
  {R.wait(jitter, Some{s}, 0n) == R.After{Nat.max(jitter, s)} : R.Delay}

def rs.after(+last: Nat, +len: Nat) -> List<&2, Nat>:
  List.append(&2, Nat, rs.ints(Nat.sub(len, 1n+last), 1n+last), rs.ints(Nat.min(last, len), 0n))

def rs.first(ok: Bool, +s: R.Switch, rest: Maybe<&2, R.Switch>) -> Maybe<&2, R.Switch>:
  match ok:
    case True{}:
      Some{s}
    case False{}:
      rest

def rs.back(xs: List<&2, Nat>, +ts: List<&2, R.Tried>, +b: Nat, +max: Nat) -> Maybe<&2, R.Switch>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      +d = Nat.max(b, rs.wait(x, ts, 0n))
      rs.first(Bool.and(Nat.is_gt(d, 0n), Nat.is_le(d, max)), R.Switch{x, d}, rs.back(rest, ts, b, max))

def rs.fresh(xs: List<&2, Nat>, +ts: List<&2, R.Tried>) -> Maybe<&2, R.Switch>:
  match xs:
    case Nil{}:
      None{}
    case +x <> rest:
      rs.first(Bool.not(rs.tried(x, ts)), R.Switch{x, 0n}, rs.fresh(rest, ts))

def rs.returns(all: Bool, +last: Nat, +len: Nat, +ts: List<&2, R.Tried>, +p: R.Policy) -> Maybe<&2, R.Switch>:
  match all:
    case True{}:
      rs.back(rs.after(last, len), ts, Nat.min(rs.twice(Nat.sub(rs.count(ts), len), R.Policy.base(p)), R.Policy.max(p)), R.Policy.max(p))
    case False{}:
      rs.fresh(rs.after(last, len), ts)

def rs.budget(ok: Bool, +last: Nat, +len: Nat, +ts: List<&2, R.Tried>, +p: R.Policy) -> Maybe<&2, R.Switch>:
  match ok:
    case True{}:
      rs.returns(rs.all_tried(rs.ints(len, 0n), ts), last, len, ts, p)
    case False{}:
      None{}

def rs.next(+len: Nat, ts: List<&2, R.Tried>, +p: R.Policy) -> Maybe<&2, R.Switch>:
  match ts:
    case Nil{}:
      None{}
    case +t <> +rest:
      rs.budget(Nat.is_lt(rs.count(rest), R.Policy.switches(p)), rs.newest(rest, t), len, t <> rest, p)

law failover_exact:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.next(len, ts, p) == rs.next(len, ts, p) : Maybe<&2, R.Switch>}

def rs.job.late(a: R.Act, j: R.Job) -> Nat:
  match a:
    case R.Send{}:
      0n
    case R.Poll{}:
      match j:
        case R.NoJob{}:
          0n
        case R.Live{failed, left}:
          match left:
            case 0n:
              1n
            case 1n+k:
              0n
    case R.Cancel{}:
      0n
    case R.Settle{}:
      0n
    case R.Quit{}:
      0n

def rs.job.sent(j: R.Job, a: R.Act) -> Nat:
  match j:
    case R.NoJob{}:
      0n
    case R.Live{failed, left}:
      match a:
        case R.Send{}:
          1n
        case R.Poll{}:
          0n
        case R.Cancel{}:
          0n
        case R.Settle{}:
          0n
        case R.Quit{}:
          0n

def rs.job.count(t: R.Tally, +a: R.Act, +j: R.Job) -> R.Tally:
  match t:
    case R.Tally{sends, late}:
      R.Tally{Nat.add(sends, rs.job.sent(j, a)), Nat.add(late, rs.job.late(a, j))}

def rs.job.cancel() -> R.Step:
  R.Step{R.Cancel{}, R.NoJob{}}

def rs.job.again(below: Bool, +failed: Nat, +left: Nat, +gap: Nat) -> R.Step:
  match below:
    case True{}:
      match left:
        case 0n:
          rs.job.cancel()
        case 1n+k:
          R.Step{R.Poll{}, R.Live{1n+failed, Nat.sub(1n+k, 1n+gap)}}
    case False{}:
      rs.job.cancel()

def rs.job.broke(retryable: Bool, +fails: Nat, +failed: Nat, +left: Nat, +gap: Nat) -> R.Step:
  match retryable:
    case True{}:
      rs.job.again(Nat.is_lt(failed, fails), failed, left, gap)
    case False{}:
      rs.job.cancel()

def rs.job.fresh(retryable: Bool) -> R.Step:
  match retryable:
    case True{}:
      R.Step{R.Send{}, R.NoJob{}}
    case False{}:
      R.Step{R.Quit{}, R.NoJob{}}

def rs.job.later(+ms: Nat, +gap: Nat) -> R.Step:
  match ms:
    case 0n:
      rs.job.cancel()
    case 1n+k:
      R.Step{R.Poll{}, R.Live{0n, Nat.sub(1n+k, 1n+gap)}}

def rs.job_step(+fails: Nat, +budget: Nat, job: R.Job, got: R.Got) -> R.Step:
  match job:
    case R.NoJob{}:
      match got:
        case R.Answer{}:
          R.Step{R.Settle{}, R.NoJob{}}
        case R.Later{gap}:
          rs.job.later(budget, gap)
        case R.Broke{retryable, gap}:
          rs.job.fresh(retryable)
    case R.Live{failed, left}:
      match got:
        case R.Answer{}:
          R.Step{R.Settle{}, R.NoJob{}}
        case R.Later{gap}:
          rs.job.later(left, gap)
        case R.Broke{retryable, gap}:
          rs.job.broke(retryable, fails, failed, left, gap)

def rs.step.act(s: R.Step) -> R.Act:
  match s:
    case R.Step{act, job}:
      act

def rs.step.job(s: R.Step) -> R.Job:
  match s:
    case R.Step{act, job}:
      job

def rs.job_run.go(gots: List<&2, R.Got>, +fails: Nat, +budget: Nat, +job: R.Job, +t: R.Tally) -> R.Tally:
  match gots:
    case Nil{}:
      t
    case g <> rest:
      +st = rs.job_step(fails, budget, job, g)
      rs.job_run.go(rest, fails, budget, rs.step.job(st), rs.job.count(t, rs.step.act(st), job))

def rs.job_run(+fails: Nat, +budget: Nat, gots: List<&2, R.Got>) -> R.Tally:
  rs.job_run.go(gots, fails, budget, R.NoJob{}, R.Tally{0n, 0n})

law deferred_run_exact:
  for +fails: Nat
  for +budget: Nat
  for gots: List<&2, R.Got>
  {R.run(fails, budget, gots) == rs.job_run(fails, budget, gots) : R.Tally}

def rs.by_kind(c: Maybe<&2, Bool>, text: Bool) -> Bool:
  match c:
    case Some{b}:
      b
    case None{}:
      text

def rs.kind(k: R.Cause) -> Maybe<&2, Bool>:
  match k:
    case R.Overloaded{}:
      Some{True{}}
    case R.RateLimit{}:
      Some{True{}}
    case R.ServerError{}:
      Some{True{}}
    case R.StreamDrop{}:
      Some{True{}}
    case R.StreamStalled{}:
      Some{True{}}
    case R.StreamRepeating{}:
      Some{True{}}
    case R.Refusal{}:
      Some{False{}}
    case R.Safety{}:
      Some{False{}}
    case R.PaymentRequired{}:
      Some{False{}}
    case R.Auth{}:
      Some{False{}}
    case R.Permission{}:
      Some{False{}}
    case R.InvalidRequest{}:
      Some{False{}}
    case R.MalformedResponse{}:
      Some{False{}}
    case R.Unknown{}:
      None{}

def rs.status(+s: Nat) -> Bool:
  Bool.or(Nat.is_ge(s, 500n), Bool.or(Nat.is_eq(s, 408n), Bool.or(Nat.is_eq(s, 409n), Nat.is_eq(s, 429n))))

def rs.recorded(status: Maybe<&2, Nat>, kind: Maybe<&2, R.Cause>, text: Bool) -> Bool:
  match status kind:
    case Some{s} k:
      rs.status(s)
    case None{} Some{k}:
      rs.by_kind(rs.kind(k), text)
    case None{} None{}:
      text

def rs.retryable(f: R.Facts) -> Bool:
  match f:
    case R.Facts{parked, limit, status, kind, text}:
      Bool.and(Bool.not(Bool.or(parked, limit)), rs.recorded(status, kind, text))

law retry_classifier_exact:
  for f: R.Facts
  {R.retryable(f) == rs.retryable(f) : Bool}

law failover_visits_once_orig:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.Switch.fresh_first(R.next(len, ts, p), len, ts) == True{} : Bool}

law failover_never_twice_in_a_row_orig:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.Switch.not_last(R.next(len, ts, p), ts) == True{} : Bool}

law failover_return_waits_orig:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.Switch.return_waits(R.next(len, ts, p), ts) == True{} : Bool}

law failover_delay_capped_orig:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.Switch.capped(R.next(len, ts, p), R.Policy.max(p)) == True{} : Bool}

law failover_bounded_orig:
  for len: Nat
  for ts: List<&2, R.Tried>
  for p: R.Policy
  {R.Switch.within(R.next(len, ts, p), ts, p) == True{} : Bool}
