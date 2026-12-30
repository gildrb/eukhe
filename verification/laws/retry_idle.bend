import Base
import ../bend/ffi_retry_idle.bend as Fi
import ../bend/retry.bend as R
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def fire_ok(held: Bool, +since: Nat, +d: Nat, w: R.Wake) -> Bool:
  match held:
    case True{}:
      match w:
        case R.WakeStall{}:
          False{}
        case R.WakeSleep{s}:
          Nat.is_eq(s, d)
    case False{}:
      match w:
        case R.WakeStall{}:
          Nat.is_le(d, since)
        case R.WakeSleep{s}:
          Bool.and(Nat.is_lt(since, d), Nat.is_eq(Nat.add(since, s), d))

def gaps_within(gs: List<&2, Nat>, +d: Nat) -> Bool:
  match gs:
    case Nil{}:
      True{}
    case g <> rest:
      Bool.and(Nat.is_le(g, d), gaps_within(rest, d))

def gaps_sum(gs: List<&2, Nat>) -> Nat:
  match gs:
    case Nil{}:
      0n
    case g <> rest:
      Nat.add(g, gaps_sum(rest))

type Arrive is Data:
  ArrStall{at: Nat}
  ArrCame{k: Nat}
  ArrStuck{}

def arrive.fire2(+last: Nat, +k: Nat, w: R.Wake) -> Arrive:
  match w:
    case R.WakeStall{}:
      ArrStall{Nat.add(last, k)}
    case R.WakeSleep{s}:
      ArrStuck{}

def arrive.after(on: Bool, +g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  match on:
    case False{}:
      ArrCame{Nat.sub(k, g)}
    case True{}:
      arrive.fire2(last, k, R.idle.wake(False{}, k, d))

def arrive.fire1(+g: Nat, +d: Nat, +last: Nat, +k: Nat, w: R.Wake) -> Arrive:
  match w:
    case R.WakeStall{}:
      ArrStall{Nat.add(last, k)}
    case R.WakeSleep{+s}:
      arrive.after(Nat.is_gt(g, Nat.add(k, s)), g, d, last, Nat.add(k, s))

def arrive.first(late: Bool, +g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  match late:
    case False{}:
      ArrCame{Nat.sub(k, g)}
    case True{}:
      arrive.fire1(g, d, last, k, R.idle.wake(False{}, k, d))

def arrive(+g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  arrive.first(Nat.is_gt(g, k), g, d, last, k)

def arrive.left(a: Arrive) -> Nat:
  match a:
    case ArrStall{at}:
      0n
    case ArrCame{k}:
      k
    case ArrStuck{}:
      0n

def silent.fire2(+last: Nat, +k: Nat, w: R.Wake) -> Maybe<&2, R.Idle>:
  match w:
    case R.WakeStall{}:
      Some{R.IdleStall{Nat.add(last, k)}}
    case R.WakeSleep{s}:
      None{}

def silent.fire1(+d: Nat, +last: Nat, +k: Nat, w: R.Wake) -> Maybe<&2, R.Idle>:
  match w:
    case R.WakeStall{}:
      Some{R.IdleStall{Nat.add(last, k)}}
    case R.WakeSleep{+s}:
      silent.fire2(last, Nat.add(k, s), R.idle.wake(False{}, Nat.add(k, s), d))

def silent(+d: Nat, +last: Nat, +k: Nat) -> Maybe<&2, R.Idle>:
  silent.fire1(d, last, k, R.idle.wake(False{}, k, d))

def drive.sel(a: Arrive, rest: List<&2, Nat>, +now: Nat, next: Maybe<&2, R.Idle>) -> Maybe<&2, R.Idle>:
  match a:
    case ArrStall{at}:
      Some{R.IdleStall{at}}
    case ArrStuck{}:
      None{}
    case ArrCame{k}:
      match rest:
        case Nil{}:
          Some{R.IdleClose{now}}
        case h <> t:
          next

def drive(gs: List<&2, Nat>, +d: Nat, +last: Nat, +k: Nat) -> Maybe<&2, R.Idle>:
  match gs:
    case Nil{}:
      silent(d, last, k)
    case +g <> +rest:
      +a = arrive(g, d, last, k)
      drive.sel(a, rest, Nat.add(last, g), drive(rest, d, Nat.add(last, g), arrive.left(a)))

def drive.start(w: R.Wake, gs: List<&2, Nat>, +d: Nat) -> Maybe<&2, R.Idle>:
  match w:
    case R.WakeStall{}:
      Some{R.IdleStall{0n}}
    case R.WakeSleep{k}:
      drive(gs, d, 0n, k)

def drive.run(gs: List<&2, Nat>, +d: Nat) -> Maybe<&2, R.Idle>:
  drive.start(R.idle.wake(False{}, 0n, d), gs, d)

def ri_mst(r: R.IdleSt & Maybe<&2, R.Wake>) -> R.IdleSt:
  (s, m) = r
  s

def ri_mans(r: R.IdleSt & Maybe<&2, R.Wake>) -> Maybe<&2, R.Wake>:
  (s, m) = r
  m

def spell_open(nan: Bool, neg: Bool, whole: Nat, frac: Bool, d: Nat) -> String:
  Wr.put_bool(nan, Wr.put_bool(neg, Wr.put_nat(whole, Wr.put_bool(frac, Wr.put_nat(d, "")))))

def spell_ev(e: R.IdleEv) -> String:
  match e:
    case R.IdleLife{now}:
      Wr.put_nat(0n, Wr.put_nat(now, ""))
    case R.IdleHold{}:
      Wr.put_nat(1n, "")
    case R.IdleFree{now}:
      Wr.put_nat(2n, Wr.put_nat(now, ""))
    case R.IdleFire{now}:
      Wr.put_nat(3n, Wr.put_nat(now, ""))

def spell_wake(w: R.Wake) -> String:
  match w:
    case R.WakeStall{}:
      Wr.put_nat(0n, "")
    case R.WakeSleep{us}:
      Wr.put_nat(1n, Wr.put_nat(us, ""))

def spell_reply(m: Maybe<&2, R.Wake>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{w}:
      Wr.put_nat(1n, spell_wake(w))

def ev_fits(e: R.IdleEv) -> Bool:
  match e:
    case R.IdleLife{now}:
      LawsBase.wire_fits(now)
    case R.IdleHold{}:
      True{}
    case R.IdleFree{now}:
      LawsBase.wire_fits(now)
    case R.IdleFire{now}:
      LawsBase.wire_fits(now)

def evs_fit(es: List<&2, R.IdleEv>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(ev_fits(e), evs_fit(rest))

def open_spec(armed: Bool, +d: Nat) -> Fi.St & String:
  match armed:
    case True{}:
      (Fi.Live{ri_mst(R.idle.open(d))}, spell_reply(ri_mans(R.idle.open(d))))
    case False{}:
      (Fi.Shut{}, Wr.put_nat(0n, ""))

def spell_open_of(o: Fi.Open) -> String:
  match o:
    case Fi.Open{nan, neg, whole, frac, d}:
      spell_open(nan, neg, whole, frac, d)

def open_fits(o: Fi.Open) -> Bool:
  match o:
    case Fi.Open{nan, neg, whole, frac, d}:
      Bool.and(LawsBase.wire_fits(whole), LawsBase.wire_fits(d))

def ri_state(r: Fi.St & String) -> Fi.St:
  (s, x) = r
  s

def ri_reply(r: Fi.St & String) -> String:
  (s, x) = r
  x

def ri_feed(es: List<&2, R.IdleEv>, st: Fi.St) -> Fi.St:
  match es:
    case Nil{}:
      st
    case e <> rest:
      ri_feed(rest, ri_state(Fi.step(st, spell_ev(e))))

def ri_opened(d: Nat) -> Fi.St:
  ri_state(Fi.open(spell_open(False{}, False{}, 1n, False{}, d)))

def ri_quiet(es: List<&2, R.IdleEv>, +st: Fi.St) -> Bool:
  match es:
    case Nil{}:
      True{}
    case +e <> rest:
      Bool.and(Bool.not(String.eq(ri_reply(Fi.step(st, spell_ev(e))), "1,0,")), ri_quiet(rest, ri_state(Fi.step(st, spell_ev(e)))))

def ri_latest(es: List<&2, R.IdleEv>, acc: Nat) -> Nat:
  match es:
    case Nil{}:
      acc
    case e <> rest:
      match e:
        case R.IdleLife{now}:
          ri_latest(rest, Nat.max(acc, now))
        case R.IdleHold{}:
          ri_latest(rest, acc)
        case R.IdleFree{now}:
          ri_latest(rest, Nat.max(acc, now))
        case R.IdleFire{now}:
          ri_latest(rest, acc)

def ri_holds(es: List<&2, R.IdleEv>, acc: Nat) -> Nat:
  match es:
    case Nil{}:
      acc
    case e <> rest:
      match e:
        case R.IdleLife{now}:
          ri_holds(rest, acc)
        case R.IdleHold{}:
          ri_holds(rest, 1n+acc)
        case R.IdleFree{now}:
          ri_holds(rest, Nat.sub(acc, 1n))
        case R.IdleFire{now}:
          ri_holds(rest, acc)

def sd.wake.of(m: Maybe<&2, R.Wake>) -> R.Wake:
  match m:
    case None{}:
      R.WakeStall{}
    case Some{w}:
      w

def sd.wake(+d: Nat, +last: Nat, +k: Nat) -> R.Wake:
  sd.wake.of(ri_mans(R.idle.step(R.IdleSt{d, last, 0n, False{}}, R.IdleFire{Nat.add(last, k)})))

def sd.last(s: R.IdleSt) -> Nat:
  match s:
    case R.IdleSt{d, last, holds, over}:
      last

def sd.life(+d: Nat, +last: Nat, +g: Nat) -> Nat:
  sd.last(ri_mst(R.idle.step(R.IdleSt{d, last, 0n, False{}}, R.IdleLife{Nat.add(last, g)})))

def sd.arrive.fire2(+last: Nat, +k: Nat, w: R.Wake) -> Arrive:
  match w:
    case R.WakeStall{}:
      ArrStall{Nat.add(last, k)}
    case R.WakeSleep{s}:
      ArrStuck{}

def sd.arrive.after(on: Bool, +g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  match on:
    case False{}:
      ArrCame{Nat.sub(k, g)}
    case True{}:
      sd.arrive.fire2(last, k, sd.wake(d, last, k))

def sd.arrive.fire1(+g: Nat, +d: Nat, +last: Nat, +k: Nat, w: R.Wake) -> Arrive:
  match w:
    case R.WakeStall{}:
      ArrStall{Nat.add(last, k)}
    case R.WakeSleep{+s}:
      sd.arrive.after(Nat.is_gt(g, Nat.add(k, s)), g, d, last, Nat.add(k, s))

def sd.arrive.first(late: Bool, +g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  match late:
    case False{}:
      ArrCame{Nat.sub(k, g)}
    case True{}:
      sd.arrive.fire1(g, d, last, k, sd.wake(d, last, k))

def sd.arrive(+g: Nat, +d: Nat, +last: Nat, +k: Nat) -> Arrive:
  sd.arrive.first(Nat.is_gt(g, k), g, d, last, k)

def sd.silent.fire2(+last: Nat, +k: Nat, w: R.Wake) -> Maybe<&2, R.Idle>:
  match w:
    case R.WakeStall{}:
      Some{R.IdleStall{Nat.add(last, k)}}
    case R.WakeSleep{s}:
      None{}

def sd.silent.fire1(+d: Nat, +last: Nat, +k: Nat, w: R.Wake) -> Maybe<&2, R.Idle>:
  match w:
    case R.WakeStall{}:
      Some{R.IdleStall{Nat.add(last, k)}}
    case R.WakeSleep{+s}:
      sd.silent.fire2(last, Nat.add(k, s), sd.wake(d, last, Nat.add(k, s)))

def sd.silent(+d: Nat, +last: Nat, +k: Nat) -> Maybe<&2, R.Idle>:
  sd.silent.fire1(d, last, k, sd.wake(d, last, k))

def sd.drive(gs: List<&2, Nat>, +d: Nat, +last: Nat, +k: Nat) -> Maybe<&2, R.Idle>:
  match gs:
    case Nil{}:
      sd.silent(d, last, k)
    case +g <> +rest:
      +a = sd.arrive(g, d, last, k)
      drive.sel(a, rest, sd.life(d, last, g), sd.drive(rest, d, sd.life(d, last, g), arrive.left(a)))

def sd.drive.start(w: Maybe<&2, R.Wake>, gs: List<&2, Nat>, +d: Nat) -> Maybe<&2, R.Idle>:
  match w:
    case None{}:
      None{}
    case Some{v}:
      match v:
        case R.WakeStall{}:
          Some{R.IdleStall{0n}}
        case R.WakeSleep{k}:
          sd.drive(gs, d, 0n, k)

def sd.run(gs: List<&2, Nat>, +d: Nat) -> Maybe<&2, R.Idle>:
  sd.drive.start(ri_mans(R.idle.open(d)), gs, d)

law idle_wake_stalls_past_deadline:
  for +d: Nat
  for x: Nat
  {R.idle.wake(False{}, Nat.add(d, x), d) == R.WakeStall{} : R.Wake}

law idle_wake_rearms_at_deadline:
  for +since: Nat
  for +u: Nat
  {R.idle.wake(False{}, since, Nat.add(since, 1n+u)) == R.WakeSleep{1n+u} : R.Wake}

law idle_wake_held_restarts:
  for since: Nat
  for +u: Nat
  {R.idle.wake(True{}, since, 1n+u) == R.idle.wake(False{}, 0n, 1n+u) : R.Wake}

law retry_idle_open_unarmed:
  for +neg: Bool
  for +whole: Nat
  for +frac: Bool
  for +d: Nat
  for fits: {Bool.and(LawsBase.wire_fits(whole), LawsBase.wire_fits(d)) == True{} : Bool}
  {Fi.open(spell_open(True{}, neg, whole, frac, d)) == (Fi.Shut{}, spell_reply(None{})) : Fi.St & String} & {Fi.open(spell_open(False{}, True{}, whole, frac, d)) == (Fi.Shut{}, spell_reply(None{})) : Fi.St & String} & {Fi.open(spell_open(False{}, False{}, 0n, False{}, d)) == (Fi.Shut{}, spell_reply(None{})) : Fi.St & String}

law retry_idle_open_armed_alike:
  for +w: Nat
  for +frac: Bool
  for +d: Nat
  for fits: {Bool.and(LawsBase.wire_fits(1n+w), LawsBase.wire_fits(d)) == True{} : Bool}
  {Fi.open(spell_open(False{}, False{}, 1n+w, frac, d)) == Fi.open(spell_open(False{}, False{}, 1n, False{}, d)) : Fi.St & String} & {Fi.open(spell_open(False{}, False{}, 0n, True{}, d)) == Fi.open(spell_open(False{}, False{}, 1n, False{}, d)) : Fi.St & String}

law retry_idle_open_first:
  for +e: Nat
  for +es: List<&2, R.IdleEv>
  for +ev: R.IdleEv
  for fits: {Bool.and(LawsBase.wire_fits(1n+e), ev_fits(ev)) == True{} : Bool}
  {ri_reply(Fi.open(spell_open(False{}, False{}, 1n, False{}, 1n+e))) == spell_reply(Some{R.WakeSleep{1n+e}}) : String} & {ri_reply(Fi.open(spell_open(False{}, False{}, 1n, False{}, 0n))) == spell_reply(Some{R.WakeStall{}}) : String} & {ri_reply(Fi.step(ri_feed(es, ri_opened(0n)), spell_ev(ev))) == spell_reply(None{}) : String}

law idle_wake_refines:
  for gs: List<&2, Nat>
  for +d: Nat
  for positive: {Nat.is_gt(d, 0n) == True{} : Bool}
  {drive.run(gs, d) == Some{R.idle(gs, d)} : Maybe<&2, R.Idle>}

law idle_step_is_model:
  for +s: R.IdleSt
  for +e: R.IdleEv
  for fits: {ev_fits(e) == True{} : Bool}
  {Fi.step(Fi.Live{s}, spell_ev(e)) == (Fi.Live{ri_mst(R.idle.step(s, e))}, spell_reply(ri_mans(R.idle.step(s, e)))) : Fi.St & String}

law retry_idle_entry_answers:
  for +nan: Bool
  for +neg: Bool
  for +whole: Nat
  for +frac: Bool
  for +d: Nat
  for fits: {Bool.and(LawsBase.wire_fits(whole), LawsBase.wire_fits(d)) == True{} : Bool}
  {Fi.open(spell_open(nan, neg, whole, frac, d)) == open_spec(R.idle.arm(nan, neg, whole, frac), d) : Fi.St & String}

law idle_fire_exact:
  for +d: Nat
  for +pre: List<&2, R.IdleEv>
  for +now: Nat
  for +w: R.Wake
  for fits: {Bool.and(LawsBase.wire_fits(d), Bool.and(LawsBase.wire_fits(now), evs_fit(pre))) == True{} : Bool}
  for positive: {Nat.is_gt(d, 0n) == True{} : Bool}
  for quiet: {ri_quiet(pre, ri_opened(d)) == True{} : Bool}
  for right: {fire_ok(Nat.is_gt(ri_holds(pre, 0n), 0n), Nat.sub(now, ri_latest(pre, 0n)), d, w) == True{} : Bool}
  {ri_reply(Fi.step(ri_feed(pre, ri_opened(d)), spell_ev(R.IdleFire{now}))) == spell_reply(Some{w}) : String}

law idle_fire_total:
  for +held: Bool
  for +since: Nat
  for +d: Nat
  exs w: R.Wake
  {fire_ok(held, since, d, w) == True{} : Bool}

law idle_stalls_once:
  for +d: Nat
  for +pre: List<&2, R.IdleEv>
  for +e: R.IdleEv
  for +mid: List<&2, R.IdleEv>
  for +e2: R.IdleEv
  for fits: {ev_fits(e2) == True{} : Bool}
  for stalled: {ri_reply(Fi.step(ri_feed(pre, ri_opened(d)), spell_ev(e))) == "1,0," : String}
  {ri_reply(Fi.step(ri_feed(List.append(&2, R.IdleEv, pre, e <> mid), ri_opened(d)), spell_ev(e2))) == "0," : String}

law idle_only_fires_answer:
  for +s: R.IdleSt
  for +now: Nat
  for fits: {LawsBase.wire_fits(now) == True{} : Bool}
  {[ri_reply(Fi.step(Fi.Live{s}, spell_ev(R.IdleLife{now}))), ri_reply(Fi.step(Fi.Live{s}, spell_ev(R.IdleHold{}))), ri_reply(Fi.step(Fi.Live{s}, spell_ev(R.IdleFree{now})))] == ["0,", "0,", "0,"] : List<&2, String>}

law idle_step_refines:
  for gs: List<&2, Nat>
  for +d: Nat
  for positive: {Nat.is_gt(d, 0n) == True{} : Bool}
  {sd.run(gs, d) == Some{R.idle(gs, d)} : Maybe<&2, R.Idle>}

law retry_idle_step_reads_spelled:
  for +s: R.IdleSt
  for +i: String
  for ok: {LawsBase.wire_opens_err(ri_reply(Fi.step(Fi.Live{s}, i))) == False{} : Bool}
  exs e: R.IdleEv
  {i == spell_ev(e) : String} & {ev_fits(e) == True{} : Bool}

law retry_idle_step_refused:
  for +s: R.IdleSt
  for +i: String
  for err: {LawsBase.wire_opens_err(ri_reply(Fi.step(Fi.Live{s}, i))) == True{} : Bool}
  {Fi.step(Fi.Live{s}, i) == (Fi.Live{s}, Wr.err("retry_idle: malformed event")) : Fi.St & String}

law retry_idle_open_reads_spelled:
  for +i: String
  for ok: {LawsBase.wire_opens_err(ri_reply(Fi.open(i))) == False{} : Bool}
  exs o: Fi.Open
  {i == spell_open_of(o) : String} & {open_fits(o) == True{} : Bool}

law retry_idle_open_refused:
  for +i: String
  for err: {LawsBase.wire_opens_err(ri_reply(Fi.open(i))) == True{} : Bool}
  {Fi.open(i) == (Fi.Shut{}, Wr.err("retry_idle: malformed open")) : Fi.St & String}

law retry_idle_entry_example:
  {[ri_reply(Fi.open("FF300,F100,")), ri_reply(Fi.open("FF0,F100,")), ri_reply(Fi.open("TF0,F5,")), ri_reply(Fi.open("FF300,F"))] == ["1,1,100,", "0,", "0,", "E retry_idle: malformed open"] : List<&2, String>} & {[ri_reply(Fi.step(ri_opened(100n), "3,25,")), ri_reply(Fi.step(ri_opened(100n), "0,40,")), ri_reply(Fi.step(ri_feed([R.IdleHold{}], ri_opened(100n)), "3,400,")), ri_reply(Fi.step(ri_opened(100n), "3,100,")), ri_reply(Fi.step(ri_feed([R.IdleFire{100n}], ri_opened(100n)), "3,500,")), ri_reply(Fi.step(ri_opened(100n), "4,")), ri_reply(Fi.step(ri_opened(100n), "3,0,x")), ri_reply(Fi.step(Fi.Shut{}, "3,0,"))] == ["1,1,75,", "0,", "1,1,100,", "1,0,", "0,", "E retry_idle: malformed event", "E retry_idle: malformed event", "E retry_idle: no deadline"] : List<&2, String>}

law retry_idle_req_fits_example:
  {[Bool.and(LawsBase.wire_fits(100n), Bool.and(LawsBase.wire_fits(25n), evs_fit([R.IdleHold{}, R.IdleLife{40n}]))), ri_quiet([R.IdleHold{}, R.IdleLife{40n}, R.IdleFire{90n}], ri_opened(100n)), Nat.is_gt(100n, 0n), gaps_within([3n, 2n], 5n)] == [True{}, True{}, True{}, True{}] : List<&2, Bool>} & {drive.run([3n, 2n], 5n) == Some{R.IdleClose{5n}} : Maybe<&2, R.Idle>} & {sd.run([3n, 2n], 5n) == Some{R.IdleClose{5n}} : Maybe<&2, R.Idle>}

law idle_model_closes:
  for +g: Nat
  for +gs: List<&2, Nat>
  for +d: Nat
  for within: {gaps_within(g <> gs, d) == True{} : Bool}
  {R.idle(g <> gs, d) == R.IdleClose{gaps_sum(g <> gs)} : R.Idle}

law idle_model_stalls:
  for +pre: List<&2, Nat>
  for +g: Nat
  for rest: List<&2, Nat>
  for +d: Nat
  for within: {gaps_within(pre, d) == True{} : Bool}
  for late: {Nat.is_gt(g, d) == True{} : Bool}
  {R.idle(List.append(&2, Nat, pre, g <> rest), d) == R.IdleStall{Nat.add(gaps_sum(pre), d)} : R.Idle} & {R.idle(Nil{}, d) == R.IdleStall{d} : R.Idle}

def wake_spec.free(early: Bool, left: Nat) -> R.Wake:
  match early:
    case True{}:
      R.WakeSleep{left}
    case False{}:
      R.WakeStall{}

def wake_spec(held: Bool, +since: Nat, +d: Nat) -> R.Wake:
  match held:
    case True{}:
      R.WakeSleep{d}
    case False{}:
      wake_spec.free(Nat.is_lt(since, d), Nat.sub(d, since))

law idle_wake_exact:
  for held: Bool
  for since: Nat
  for d: Nat
  {R.idle.wake(held, since, d) == wake_spec(held, since, d) : R.Wake}

def step_spec.fire(+d: Nat, +last: Nat, +holds: Nat, w: R.Wake) -> R.IdleSt & Maybe<&2, R.Wake>:
  match w:
    case R.WakeStall{}:
      (R.IdleSt{d, last, holds, True{}}, Some{R.WakeStall{}})
    case R.WakeSleep{us}:
      (R.IdleSt{d, last, holds, False{}}, Some{R.WakeSleep{us}})

def step_spec.live(+d: Nat, +last: Nat, +holds: Nat, e: R.IdleEv) -> R.IdleSt & Maybe<&2, R.Wake>:
  match e:
    case R.IdleLife{now}:
      (R.IdleSt{d, Nat.max(last, now), holds, False{}}, None{})
    case R.IdleHold{}:
      (R.IdleSt{d, last, 1n+holds, False{}}, None{})
    case R.IdleFree{now}:
      (R.IdleSt{d, Nat.max(last, now), Nat.sub(holds, 1n), False{}}, None{})
    case R.IdleFire{now}:
      step_spec.fire(d, last, holds, wake_spec(Nat.is_gt(holds, 0n), Nat.sub(now, last), d))

def step_spec(s: R.IdleSt, e: R.IdleEv) -> R.IdleSt & Maybe<&2, R.Wake>:
  match s:
    case R.IdleSt{d, last, holds, over}:
      match over:
        case True{}:
          (R.IdleSt{d, last, holds, True{}}, None{})
        case False{}:
          step_spec.live(d, last, holds, e)

law idle_step_exact:
  for +s: R.IdleSt
  for +e: R.IdleEv
  {R.idle.step(s, e) == step_spec(s, e) : R.IdleSt & Maybe<&2, R.Wake>}

def read_ev.fin(whole: Bool, e: R.IdleEv) -> Maybe<&2, R.IdleEv>:
  match whole:
    case True{}:
      Some{e}
    case False{}:
      None{}

def read_ev.end(s: String, e: R.IdleEv) -> Maybe<&2, R.IdleEv>:
  read_ev.fin(Wr.end(s), e)

def read_ev.fire(r: Wr.Dec<Nat>) -> Maybe<&2, R.IdleEv>:
  match r:
    case Wr.Got{now, s}:
      read_ev.end(s, R.IdleFire{now})
    case Wr.Bad{}:
      None{}

def read_ev.free(r: Wr.Dec<Nat>) -> Maybe<&2, R.IdleEv>:
  match r:
    case Wr.Got{now, s}:
      read_ev.end(s, R.IdleFree{now})
    case Wr.Bad{}:
      None{}

def read_ev.life(r: Wr.Dec<Nat>) -> Maybe<&2, R.IdleEv>:
  match r:
    case Wr.Got{now, s}:
      read_ev.end(s, R.IdleLife{now})
    case Wr.Bad{}:
      None{}

def read_ev.tag(t: Nat, s: String) -> Maybe<&2, R.IdleEv>:
  match t:
    case 0n:
      read_ev.life(Wr.get_nat(s))
    case 1n:
      read_ev.end(s, R.IdleHold{})
    case 2n:
      read_ev.free(Wr.get_nat(s))
    case 3n:
      read_ev.fire(Wr.get_nat(s))
    case 4n+p:
      None{}

def read_ev.go(r: Wr.Dec<Nat>) -> Maybe<&2, R.IdleEv>:
  match r:
    case Wr.Got{t, s}:
      read_ev.tag(t, s)
    case Wr.Bad{}:
      None{}

def read_ev(s: String) -> Maybe<&2, R.IdleEv>:
  read_ev.go(Wr.get_nat(s))

def read_open.end(whole: Bool, o: Fi.Open) -> Maybe<&2, Fi.Open>:
  match whole:
    case True{}:
      Some{o}
    case False{}:
      None{}

def read_open.d(nan: Bool, neg: Bool, whole: Nat, frac: Bool, r: Wr.Dec<Nat>) -> Maybe<&2, Fi.Open>:
  match r:
    case Wr.Got{d, s}:
      read_open.end(Wr.end(s), Fi.Open{nan, neg, whole, frac, d})
    case Wr.Bad{}:
      None{}

def read_open.frac(nan: Bool, neg: Bool, whole: Nat, r: Wr.Dec<Bool>) -> Maybe<&2, Fi.Open>:
  match r:
    case Wr.Got{frac, s}:
      read_open.d(nan, neg, whole, frac, Wr.get_nat(s))
    case Wr.Bad{}:
      None{}

def read_open.whole(nan: Bool, neg: Bool, r: Wr.Dec<Nat>) -> Maybe<&2, Fi.Open>:
  match r:
    case Wr.Got{whole, s}:
      read_open.frac(nan, neg, whole, Wr.get_bool(s))
    case Wr.Bad{}:
      None{}

def read_open.neg(nan: Bool, r: Wr.Dec<Bool>) -> Maybe<&2, Fi.Open>:
  match r:
    case Wr.Got{neg, s}:
      read_open.whole(nan, neg, Wr.get_nat(s))
    case Wr.Bad{}:
      None{}

def read_open.go(r: Wr.Dec<Bool>) -> Maybe<&2, Fi.Open>:
  match r:
    case Wr.Got{nan, s}:
      read_open.neg(nan, Wr.get_bool(s))
    case Wr.Bad{}:
      None{}

def read_open(s: String) -> Maybe<&2, Fi.Open>:
  read_open.go(Wr.get_bool(s))

law retry_idle_entry_malformed_exact:
  for +s: R.IdleSt
  for +i: String
  for no: {read_ev(i) == None{} : Maybe<&2, R.IdleEv>}
  for +o: String
  for no_open: {read_open(o) == None{} : Maybe<&2, Fi.Open>}
  for +x: String
  {Fi.step(Fi.Live{s}, i) == (Fi.Live{s}, SCon{'E', SCon{' ', "retry_idle: malformed event"}}) : Fi.St & String} & {Fi.open(o) == (Fi.Shut{}, SCon{'E', SCon{' ', "retry_idle: malformed open"}}) : Fi.St & String} & {Fi.step(Fi.Shut{}, x) == (Fi.Shut{}, SCon{'E', SCon{' ', "retry_idle: no deadline"}}) : Fi.St & String}
