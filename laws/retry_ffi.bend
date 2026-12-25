import Base
import ../bend/ffi_retry.bend as Fr
import ../bend/retry.bend as R
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./retry.bend as Retry

def spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def cause_num(k: R.Cause) -> Nat:
  match k:
    case R.Refusal{}:
      0n
    case R.Safety{}:
      1n
    case R.PaymentRequired{}:
      2n
    case R.Overloaded{}:
      3n
    case R.RateLimit{}:
      4n
    case R.ServerError{}:
      5n
    case R.Auth{}:
      6n
    case R.Permission{}:
      7n
    case R.InvalidRequest{}:
      8n
    case R.MalformedResponse{}:
      9n
    case R.StreamDrop{}:
      10n
    case R.StreamStalled{}:
      11n
    case R.StreamRepeating{}:
      12n
    case R.Unknown{}:
      13n

def spell_mcause(m: Maybe<&2, R.Cause>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{k}:
      Wr.put_nat(1n, Wr.put_nat(cause_num(k), rest))

def spell_tried(t: R.Tried, rest: String) -> String:
  match t:
    case R.Tried{at, wait}:
      Wr.put_nat(at, spell_mnat(wait, rest))

def spell_req(q: Fr.Req, rest: String) -> String:
  match q:
    case Fr.QClassify{f}:
      match f:
        case R.Facts{parked, limit, status, kind, text}:
          Wr.put_nat(0n, Wr.put_bool(parked, Wr.put_bool(limit, spell_mnat(status, spell_mcause(kind, Wr.put_bool(text, rest))))))
    case Fr.QWait{base, attempt, cap, draw, server}:
      Wr.put_nat(1n, Wr.put_nat(base, Wr.put_nat(attempt, Wr.put_nat(cap, Wr.put_nat(draw, spell_mnat(server, rest))))))
    case Fr.QFailover{len, tried, p}:
      match p:
        case R.Policy{switches, base, max}:
          Wr.put_nat(2n, Wr.put_nat(len, Wr.put_list(~R.Tried, ~spell_tried, tried, Wr.put_nat(switches, Wr.put_nat(base, Wr.put_nat(max, rest))))))
    case Fr.QStall{idle}:
      Wr.put_nat(3n, Wr.put_nat(idle, rest))

def spell_delay(d: R.Delay) -> String:
  match d:
    case R.After{ms}:
      Wr.put_nat(0n, Wr.put_nat(ms, ""))
    case R.Refused{server, cap}:
      Wr.put_nat(1n, Wr.put_nat(server, Wr.put_nat(cap, "")))

def spell_switch(m: Maybe<&2, R.Switch>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{sw}:
      match sw:
        case R.Switch{to, delay}:
          Wr.put_nat(1n, Wr.put_nat(to, Wr.put_nat(delay, "")))

def spell_answer(q: Fr.Req) -> String:
  match q:
    case Fr.QClassify{f}:
      Wr.put_bool(R.retryable(f), "")
    case Fr.QWait{base, attempt, cap, draw, server}:
      spell_delay(R.retry_wait(base, attempt, cap, draw, server))
    case Fr.QFailover{len, tried, p}:
      spell_switch(R.next(len, tried, p))
    case Fr.QStall{idle}:
      Wr.put_nat(R.stall.next(idle), "")

law retry_ffi_entry_answers:
  for +q: Fr.Req
  for fits: {Retry.rs.req_fits(q) == True{} : Bool}
  {Fr.ffi(spell_req(q, "")) == spell_answer(q) : String}

law retry_ffi_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(Fr.ffi(s)) == False{} : Bool}
  exs q: Fr.Req
  {s == spell_req(q, "") : String} & {Retry.rs.req_fits(q) == True{} : Bool}

law retry_ffi_entry_left_over:
  for +q: Fr.Req
  for +h: Char
  for +t: String
  for fits: {Retry.rs.req_fits(q) == True{} : Bool}
  {Fr.ffi(spell_req(q, SCon{h, t})) == Wr.err("retry: input left after the request") : String}

law retry_ffi_entry_left_over_exact:
  for +s: String
  for e: {Fr.ffi(s) == Wr.err("retry: input left after the request") : String}
  exs q: Fr.Req
  exs h: Char
  exs t: String
  {s == spell_req(q, SCon{h, t}) : String} & {Retry.rs.req_fits(q) == True{} : Bool}

law retry_ffi_entry_errors:
  for +s: String
  for e: {LawsBase.wire_opens_err(Fr.ffi(s)) == True{} : Bool}
  {Bool.or(LawsBase.text_same(Fr.ffi(s), Wr.err("retry: malformed request")), LawsBase.text_same(Fr.ffi(s), Wr.err("retry: input left after the request"))) == True{} : Bool}

law retry_ffi_entry_example:
  {[Fr.ffi("0,FF1,429,0,F"), Fr.ffi("1,10,4,60,95,0,"), Fr.ffi("2,3,3,0,0,1,0,2,0,8,10,200,"), Fr.ffi("3,30,"), Fr.ffi("4,"), Fr.ffi("3,30,x")] == ["T", "0,35,", "1,0,10,", "60,", "E retry: malformed request", "E retry: input left after the request"] : List<&2, String>}

def read_facts.text(parked: Bool, limit: Bool, status: Maybe<&2, Nat>, kind: Maybe<&2, R.Cause>, r: Wr.Dec<Bool>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{text, s}:
      Wr.Got{Fr.QClassify{R.Facts{parked, limit, status, kind, text}}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_facts.kind(parked: Bool, limit: Bool, status: Maybe<&2, Nat>, r: Wr.Dec<Maybe<&2, R.Cause>>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{kind, s}:
      read_facts.text(parked, limit, status, kind, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def cause_of(t: Nat) -> Maybe<&2, R.Cause>:
  match t:
    case 0n:
      Some{R.Refusal{}}
    case 1n:
      Some{R.Safety{}}
    case 2n:
      Some{R.PaymentRequired{}}
    case 3n:
      Some{R.Overloaded{}}
    case 4n:
      Some{R.RateLimit{}}
    case 5n:
      Some{R.ServerError{}}
    case 6n:
      Some{R.Auth{}}
    case 7n:
      Some{R.Permission{}}
    case 8n:
      Some{R.InvalidRequest{}}
    case 9n:
      Some{R.MalformedResponse{}}
    case 10n:
      Some{R.StreamDrop{}}
    case 11n:
      Some{R.StreamStalled{}}
    case 12n:
      Some{R.StreamRepeating{}}
    case 13n:
      Some{R.Unknown{}}
    case 14n+u:
      None{}

def read_mcause.known(m: Maybe<&2, R.Cause>, s: String) -> Wr.Dec<Maybe<&2, R.Cause>>:
  match m:
    case Some{k}:
      Wr.Got{Some{k}, s}
    case None{}:
      Wr.Bad{}

def read_mcause.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, R.Cause>>:
  match r:
    case Wr.Got{t, s}:
      read_mcause.known(cause_of(t), s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_mcause.tag(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, R.Cause>>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{None{}, s}
        case 1n:
          read_mcause.some(Wr.get_nat(s))
        case 2n+k:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def read_mcause(s: String) -> Wr.Dec<Maybe<&2, R.Cause>>:
  read_mcause.tag(Wr.get_nat(s))

def read_facts.status(parked: Bool, limit: Bool, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{status, s}:
      read_facts.kind(parked, limit, status, read_mcause(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_mnat.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{n, s}:
      Wr.Got{Some{n}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_mnat.tag(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{None{}, s}
        case 1n:
          read_mnat.some(Wr.get_nat(s))
        case 2n+k:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def read_mnat(s: String) -> Wr.Dec<Maybe<&2, Nat>>:
  read_mnat.tag(Wr.get_nat(s))

def read_facts.limit(parked: Bool, r: Wr.Dec<Bool>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{limit, s}:
      read_facts.status(parked, limit, read_mnat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_facts(r: Wr.Dec<Bool>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{parked, s}:
      read_facts.limit(parked, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_failover.max(len: Nat, tried: List<&2, R.Tried>, switches: Nat, base: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{max, s}:
      Wr.Got{Fr.QFailover{len, tried, R.Policy{switches, base, max}}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_failover.base(len: Nat, tried: List<&2, R.Tried>, switches: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{base, s}:
      read_failover.max(len, tried, switches, base, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_failover.switches(len: Nat, tried: List<&2, R.Tried>, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{switches, s}:
      read_failover.base(len, tried, switches, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_failover.tried(len: Nat, r: Wr.Dec<List<&2, R.Tried>>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{tried, s}:
      read_failover.switches(len, tried, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_tried.wait(at: Nat, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<R.Tried>:
  match r:
    case Wr.Got{wait, s}:
      Wr.Got{R.Tried{at, wait}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_tried.at(r: Wr.Dec<Nat>) -> Wr.Dec<R.Tried>:
  match r:
    case Wr.Got{at, s}:
      read_tried.wait(at, read_mnat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_tried(s: String) -> Wr.Dec<R.Tried>:
  read_tried.at(Wr.get_nat(s))

def read_failover(r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{len, s}:
      read_failover.tried(len, Wr.get_list(~R.Tried, ~read_tried, s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_stall(r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{idle, s}:
      Wr.Got{Fr.QStall{idle}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_wait.server(base: Nat, attempt: Nat, cap: Nat, draw: Nat, r: Wr.Dec<Maybe<&2, Nat>>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{server, s}:
      Wr.Got{Fr.QWait{base, attempt, cap, draw, server}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_wait.draw(base: Nat, attempt: Nat, cap: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{draw, s}:
      read_wait.server(base, attempt, cap, draw, read_mnat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_wait.cap(base: Nat, attempt: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{cap, s}:
      read_wait.draw(base, attempt, cap, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_wait.attempt(base: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{attempt, s}:
      read_wait.cap(base, attempt, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_wait(r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{base, s}:
      read_wait.attempt(base, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def read_req.tag(t: Nat, s: String) -> Wr.Dec<Fr.Req>:
  match t:
    case 0n:
      read_facts(Wr.get_bool(s))
    case 1n:
      read_wait(Wr.get_nat(s))
    case 2n:
      read_failover(Wr.get_nat(s))
    case 3n:
      read_stall(Wr.get_nat(s))
    case 4n+u:
      Wr.Bad{}

def read_req.go(r: Wr.Dec<Nat>) -> Wr.Dec<Fr.Req>:
  match r:
    case Wr.Got{t, s}:
      read_req.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_req(s: String) -> Wr.Dec<Fr.Req>:
  read_req.go(Wr.get_nat(s))

def wait_spec.jitter.pick(none: Bool, +step: Nat, +draw: Nat) -> Nat:
  match none:
    case True{}:
      0n
    case False{}:
      Nat.mod(draw, step)

def wait_spec.jitter(+step: Nat, +draw: Nat) -> Nat:
  wait_spec.jitter.pick(Nat.is_eq(step, 0n), step, draw)

def wait_spec.server(refuse: Bool, +jitter: Nat, +s: Nat, +cap: Nat) -> R.Delay:
  match refuse:
    case True{}:
      R.Refused{s, cap}
    case False{}:
      R.After{Nat.max(jitter, s)}

def wait_spec.of(+jitter: Nat, server: Maybe<&2, Nat>, +cap: Nat) -> R.Delay:
  match server:
    case None{}:
      R.After{jitter}
    case Some{+s}:
      wait_spec.server(Bool.and(Bool.not(Nat.is_eq(cap, 0n)), Nat.is_gt(s, cap)), jitter, s, cap)

def wait_spec(+base: Nat, +attempt: Nat, +cap: Nat, +draw: Nat, server: Maybe<&2, Nat>) -> R.Delay:
  wait_spec.of(wait_spec.jitter(Nat.min(Retry.rs.twice(Nat.sub(attempt, 1n), base), cap), draw), server, cap)

def spec_answer(q: Fr.Req) -> String:
  match q:
    case Fr.QClassify{f}:
      Wr.put_bool(Retry.rs.retryable(f), "")
    case Fr.QWait{base, attempt, cap, draw, server}:
      spell_delay(wait_spec(base, attempt, cap, draw, server))
    case Fr.QFailover{len, tried, p}:
      spell_switch(Retry.rs.next(len, tried, p))
    case Fr.QStall{+idle}:
      Wr.put_nat(Nat.add(idle, idle), "")

law retry_ffi_entry_reads_exact:
  for +s: String
  for q: Fr.Req
  for rest: String
  for got: {read_req(s) == Wr.Got{q, rest} : Wr.Dec<Fr.Req>}
  for whole: {Wr.end(rest) == True{} : Bool}
  {Fr.ffi(s) == spec_answer(q) : String}

law retry_wait_exact:
  for base: Nat
  for attempt: Nat
  for cap: Nat
  for draw: Nat
  for server: Maybe<&2, Nat>
  {R.retry_wait(base, attempt, cap, draw, server) == wait_spec(base, attempt, cap, draw, server) : R.Delay}

def rt_act(s: R.Step) -> R.Act:
  match s:
    case R.Step{a, j}:
      a

def rt_at(t: R.Tried) -> Nat:
  match t:
    case R.Tried{a, w}:
      a

def rt_base(p: R.Policy) -> Nat:
  match p:
    case R.Policy{s, b, m}:
      b

def rt_idle_at(i: R.Idle) -> Nat:
  match i:
    case R.IdleStall{a}:
      a
    case R.IdleClose{a}:
      a

def rt_job(s: R.Step) -> R.Job:
  match s:
    case R.Step{a, j}:
      j

def rt_late(y: R.Tally) -> Nat:
  match y:
    case R.Tally{s, l}:
      l

def rt_left(j: R.Job) -> Nat:
  match j:
    case R.NoJob{}:
      0n
    case R.Live{f, l}:
      l

def rt_live(j: R.Job) -> Bool:
  match j:
    case R.NoJob{}:
      False{}
    case R.Live{f, l}:
      True{}

def rt_max(p: R.Policy) -> Nat:
  match p:
    case R.Policy{s, b, m}:
      m

def rt_sends(y: R.Tally) -> Nat:
  match y:
    case R.Tally{s, l}:
      s

def rt_switches(p: R.Policy) -> Nat:
  match p:
    case R.Policy{s, b, m}:
      s

law retry_terms_exact:
  for +p: R.Policy
  for +t: R.Tried
  for +j: R.Job
  for +s: R.Step
  for +y: R.Tally
  for +i: R.Idle
  {R.Policy.switches(p) == rt_switches(p) : Nat} & {R.Policy.base(p) == rt_base(p) : Nat} & {R.Policy.max(p) == rt_max(p) : Nat} & {R.Tried.at(t) == rt_at(t) : Nat} & {R.Job.live(j) == rt_live(j) : Bool} & {R.Job.left(j) == rt_left(j) : Nat} & {R.Step.act(s) == rt_act(s) : R.Act} & {R.Step.job(s) == rt_job(s) : R.Job} & {R.Tally.sends(y) == rt_sends(y) : Nat} & {R.Tally.late(y) == rt_late(y) : Nat} & {R.Idle.at(i) == rt_idle_at(i) : Nat}
