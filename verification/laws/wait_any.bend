import Base
import ../bend/wait_any.bend as Wa
import ../bend/ffi_wait_any.bend as FWa
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/durable/wait_any.bend as WaSpec
import ../spec/durable/wait_any_wire.bend as SpW

def wa_count(es: List<&2, Wa.Ev>, +wake: Bool, d: Wa.D) -> Nat:
  match es:
    case Nil{}:
      0n
    case Con{e, rest}:
      +o = Wa.step(wake, d, e)
      Nat.add(WaSpec.out_k(o), wa_count(rest, wake, WaSpec.out_d(o)))

law wait_any_takes_first_settled:
  for +named: Bool
  for cancel: Bool
  for late: Bool
  for +pre: List<&2, Wa.Tgt>
  for +t: Wa.Tgt
  for post: List<&2, Wa.Tgt>
  for none: {WaSpec.none_settled(named, pre) == True{} : Bool}
  for here: {WaSpec.counts(named, t) == True{} : Bool}
  {Wa.poll(named, cancel, late, List.append(&2, Wa.Tgt, pre, Con{t, post})) == Wa.Takes{List.length(&2, Wa.Tgt, pre)} : Wa.Pick}

law wait_any_refuses_idle:
  for +named: Bool
  for cancel: Bool
  for late: Bool
  for +ts: List<&2, Wa.Tgt>
  for none: {WaSpec.none_settled(named, ts) == True{} : Bool}
  for idle: {WaSpec.some_runs(ts) == False{} : Bool}
  {Wa.poll(named, cancel, late, ts) == Wa.NoWork{} : Wa.Pick}

law wait_any_open_ends:
  for +named: Bool
  for late: Bool
  for +ts: List<&2, Wa.Tgt>
  for none: {WaSpec.none_settled(named, ts) == True{} : Bool}
  for runs: {WaSpec.some_runs(ts) == True{} : Bool}
  {[Wa.poll(named, True{}, late, ts), Wa.poll(named, False{}, True{}, ts), Wa.poll(named, False{}, False{}, ts)] == [Wa.Stopped{}, Wa.Capped{}, Wa.Waits{}] : List<&2, Wa.Pick>}

law wait_any_route_spec:
  for +watched: Bool
  for +wake: Bool
  {Wa.route(watched, wake) == WaSpec.route(watched, wake) : Wa.Route}

law wait_any_timeout_spec:
  for +asked: Maybe<&2, Nat>
  {Wa.timeout(asked) == WaSpec.timeout(asked) : Nat}

law wait_any_capped:
  for +asked: Maybe<&2, Nat>
  {Nat.is_le(Wa.timeout(asked), WaSpec.cap()) == True{} : Bool}

law wait_any_step_watchers:
  for +wake: Bool
  for +w: Nat
  for +p: Wa.Phase
  {[WaSpec.out_watchers(Wa.step(wake, Wa.D{w, p}, Wa.Watch{})), WaSpec.out_watchers(Wa.step(wake, Wa.D{1n+w, p}, Wa.Unwatch{})), WaSpec.out_watchers(Wa.step(wake, Wa.D{0n, p}, Wa.Unwatch{})), WaSpec.out_watchers(Wa.step(wake, Wa.D{w, p}, Wa.Settles{})), WaSpec.out_watchers(Wa.step(wake, Wa.D{w, p}, Wa.Taken{}))] == [1n+w, w, 0n, w, w] : List<&2, Nat>}

law wait_any_step_counts_moves:
  for +wake: Bool
  for +d: Wa.D
  for +e: Wa.Ev
  {WaSpec.out_k(Wa.step(wake, d, e)) == WaSpec.moved(WaSpec.d_phase(d), WaSpec.out_phase(Wa.step(wake, d, e))) : Nat}

law wait_any_sent_final:
  for +wake: Bool
  for +w: Nat
  for +e: Wa.Ev
  {WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Sent{}}, e)) == Wa.Sent{} : Wa.Phase}

law wait_any_runs_until_settled:
  for +wake: Bool
  for +w: Nat
  {[WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Live{}}, Wa.Watch{})), WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Live{}}, Wa.Unwatch{})), WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Live{}}, Wa.Taken{}))] == [Wa.Live{}, Wa.Live{}, Wa.Live{}] : List<&2, Wa.Phase>}

law wait_any_settle_places:
  for +wake: Bool
  for +w: Nat
  {[WaSpec.out_phase(Wa.step(wake, Wa.D{1n+w, Wa.Live{}}, Wa.Settles{})), WaSpec.out_phase(Wa.step(True{}, Wa.D{0n, Wa.Live{}}, Wa.Settles{})), WaSpec.out_phase(Wa.step(False{}, Wa.D{0n, Wa.Live{}}, Wa.Settles{}))] == [Wa.Kept{}, Wa.Sent{}, Wa.Kept{}] : List<&2, Wa.Phase>}

law wait_any_kept_until_taken:
  for +wake: Bool
  for +w: Nat
  {[WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Kept{}}, Wa.Taken{})), WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Kept{}}, Wa.Watch{})), WaSpec.out_phase(Wa.step(wake, Wa.D{w, Wa.Kept{}}, Wa.Settles{}))] == [Wa.Sent{}, Wa.Kept{}, Wa.Kept{}] : List<&2, Wa.Phase>}

law wait_any_unwatch_hands_on:
  for +wake: Bool
  for +w: Nat
  {[WaSpec.out_phase(Wa.step(wake, Wa.D{2n+w, Wa.Kept{}}, Wa.Unwatch{})), WaSpec.out_phase(Wa.step(True{}, Wa.D{1n, Wa.Kept{}}, Wa.Unwatch{})), WaSpec.out_phase(Wa.step(True{}, Wa.D{0n, Wa.Kept{}}, Wa.Unwatch{})), WaSpec.out_phase(Wa.step(False{}, Wa.D{1n, Wa.Kept{}}, Wa.Unwatch{})), WaSpec.out_phase(Wa.step(False{}, Wa.D{0n, Wa.Kept{}}, Wa.Unwatch{}))] == [Wa.Kept{}, Wa.Sent{}, Wa.Sent{}, Wa.Kept{}, Wa.Kept{}] : List<&2, Wa.Phase>}

law wait_any_once:
  for +wake: Bool
  for +es: List<&2, Wa.Ev>
  for +d: Wa.D
  {Nat.is_le(wa_count(es, wake, d), 1n) == True{} : Bool}

law wait_any_sent_never_delivers:
  for +wake: Bool
  for +w: Nat
  for +e: Wa.Ev
  {WaSpec.out_k(Wa.step(wake, Wa.D{w, Wa.Sent{}}, e)) == 0n : Nat}

law wait_any_example:
  {[Wa.poll(False{}, False{}, False{}, [Wa.Runs{}, Wa.Read{}, Wa.Unread{}]), Wa.poll(True{}, False{}, False{}, [Wa.Runs{}, Wa.Read{}]), Wa.poll(False{}, True{}, True{}, [Wa.Read{}]), Wa.poll(False{}, True{}, True{}, [Wa.Runs{}]), Wa.poll(False{}, False{}, True{}, [Wa.Runs{}]), Wa.poll(False{}, False{}, False{}, [Wa.Runs{}])] == [Wa.Takes{2n}, Wa.Takes{1n}, Wa.NoWork{}, Wa.Stopped{}, Wa.Capped{}, Wa.Waits{}] : List<&2, Wa.Pick>} &
  {[Wa.deliveries([Wa.Settles{}], True{}, Wa.fresh()), Wa.deliveries([Wa.Watch{}, Wa.Settles{}], True{}, Wa.fresh()), Wa.deliveries([Wa.Watch{}, Wa.Settles{}, Wa.Taken{}], True{}, Wa.fresh()), Wa.deliveries([Wa.Watch{}, Wa.Settles{}, Wa.Unwatch{}], True{}, Wa.fresh()), Wa.deliveries([Wa.Watch{}, Wa.Settles{}, Wa.Taken{}, Wa.Unwatch{}, Wa.Taken{}], True{}, Wa.fresh()), Wa.deliveries([Wa.Settles{}], False{}, Wa.fresh()), Wa.deliveries([Wa.Settles{}, Wa.Taken{}], False{}, Wa.fresh())] == [1n, 0n, 1n, 1n, 1n, 0n, 1n] : List<&2, Nat>} &
  {[Wa.timeout(None{}), Wa.timeout(Some{45n}), Wa.timeout(Some{3600n})] == [1800n, 45n, 1800n] : List<&2, Nat>}

law wait_any_entry_example:
  {[FWa.ffi("0,FFF2,0,1,"), FWa.ffi("0,FTF1,0,"), FWa.ffi("0,FFF0,"), FWa.ffi("0,TFF1,2,"), FWa.ffi("1,T0,0,2,"), FWa.ffi("1,T1,0,2,"), FWa.ffi("1,T1,1,1,"), FWa.ffi("1,F0,0,2,"), FWa.ffi("2,0,"), FWa.ffi("2,1,45,"), FWa.ffi("0,FFF2,1,3,"), FWa.ffi("2,0,x"), FWa.ffi("3,")] == ["1,1,", "4,", "2,", "1,0,", "0,2,1,", "1,1,0,", "0,2,1,", "0,1,0,", "1800,", "45,", Wr.err("wait_any: malformed request"), Wr.err("wait_any: malformed request"), Wr.err("wait_any: malformed request")] : List<&2, String>}

law wait_any_delivery_example:
  {[FWa.ffi("1,F0,2,3,"), FWa.ffi("1,T2,0,2,"), FWa.ffi("1,T2,1,1,"), FWa.ffi("1,T1,1,1,")] == ["0,2,0,", "2,1,0,", "1,1,0,", "0,2,1,"] : List<&2, String>} &
  {[wa_count([Wa.Settles{}, Wa.Taken{}, Wa.Taken{}], False{}, Wa.D{0n, Wa.Live{}}), wa_count([Wa.Watch{}, Wa.Settles{}, Wa.Taken{}, Wa.Unwatch{}, Wa.Taken{}], True{}, Wa.D{0n, Wa.Live{}}), wa_count([Wa.Watch{}, Wa.Watch{}, Wa.Settles{}], True{}, Wa.D{0n, Wa.Live{}})] == [1n, 1n, 0n] : List<&2, Nat>}

law wait_any_entry_answers:
  for +q: FWa.Req
  for fit: {SpW.fit(q) == True{} : Bool}
  {FWa.ffi(SpW.w_req(q, "")) == SpW.w_reply(q) : String}

law wait_any_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FWa.ffi(s)) == False{} : Bool}
  exs q: FWa.Req
  {s == SpW.w_req(q, "") : String} & {SpW.fit(q) == True{} : Bool}

law wait_any_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FWa.ffi(s)) == True{} : Bool}
  {FWa.ffi(s) == Wr.err("wait_any: malformed request") : String}

law wait_any_entry_premises_witness:
  {[SpW.fit(FWa.QTimeout{None{}}), LawsBase.wire_opens_err(FWa.ffi("3,")), LawsBase.wire_opens_err(FWa.ffi("2,0,"))] == [True{}, True{}, False{}] : List<&2, Bool>}

law wait_any_deliveries_spec:
  for +es: List<&2, Wa.Ev>
  for +wake: Bool
  for +d: Wa.D
  {Wa.deliveries(es, wake, d) == WaSpec.deliveries(es, wake, d) : Nat}

law wait_any_step_spec:
  for +wake: Bool
  for +d: Wa.D
  for +e: Wa.Ev
  {Wa.step(wake, d, e) == WaSpec.step(wake, d, e) : Wa.Out}
