import Base
import ../bend/worker.bend as Wk
import ../bend/ffi_worker.bend as FWk
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def wk_init() -> Wk.St:
  Wk.St{Wk.Run{}, None{}, Nil{}, 0n}

def wk_state(r: Wk.St & Wk.Verdict) -> Wk.St:
  (s, v) = r
  s

def wk_verdict(r: Wk.St & Wk.Verdict) -> Wk.Verdict:
  (s, v) = r
  v

def wk_inflight(s: Wk.St) -> Nat:
  match s:
    case Wk.St{m, p, k, n}:
      n

def wk_kept(s: Wk.St) -> List<&2, Nat>:
  match s:
    case Wk.St{m, p, k, n}:
      k

def wk_paused(s: Wk.St) -> Bool:
  match s:
    case Wk.St{m, p, k, n}:
      match m:
        case Wk.Run{}:
          False{}
        case Wk.Paused{}:
          True{}

def wk_keeps_count(e: Wk.Ev) -> Bool:
  match e:
    case Wk.Pause{}:
      True{}
    case Wk.Resume{}:
      True{}
    case Wk.Gate{g, i}:
      False{}
    case Wk.ToolDone{}:
      False{}
    case Wk.Msg{i, w}:
      True{}
    case Wk.End{}:
      False{}

def wk_may_lower(e: Wk.Ev) -> Bool:
  match e:
    case Wk.Pause{}:
      False{}
    case Wk.Resume{}:
      False{}
    case Wk.Gate{g, i}:
      False{}
    case Wk.ToolDone{}:
      True{}
    case Wk.Msg{i, w}:
      False{}
    case Wk.End{}:
      True{}

def wk_parked(s: Wk.St) -> Maybe<&2, Nat>:
  match s:
    case Wk.St{m, p, k, n}:
      p

def wk_wakes(e: Wk.Ev) -> Bool:
  match e:
    case Wk.Pause{}:
      False{}
    case Wk.Resume{}:
      True{}
    case Wk.Gate{g, i}:
      False{}
    case Wk.ToolDone{}:
      False{}
    case Wk.Msg{i, w}:
      w
    case Wk.End{}:
      False{}

def wk_no_pause(h: List<&2, Wk.Ev>) -> Bool:
  match h:
    case Nil{}:
      True{}
    case Con{e, r}:
      match e:
        case Wk.Pause{}:
          False{}
        case Wk.Resume{}:
          wk_no_pause(r)
        case Wk.Gate{g, i}:
          wk_no_pause(r)
        case Wk.ToolDone{}:
          wk_no_pause(r)
        case Wk.Msg{i, w}:
          wk_no_pause(r)
        case Wk.End{}:
          wk_no_pause(r)

def wk_clean(s: Wk.St) -> Bool:
  match s:
    case Wk.St{m, p, k, n}:
      match m:
        case Wk.Paused{}:
          True{}
        case Wk.Run{}:
          match k:
            case Nil{}:
              True{}
            case Con{x, r}:
              False{}

def wk_msg_ids(h: List<&2, Wk.Ev>) -> List<&2, Nat>:
  match h:
    case Nil{}:
      Nil{}
    case Con{e, r}:
      match e:
        case Wk.Msg{i, w}:
          i <> wk_msg_ids(r)
        case Wk.Pause{}:
          wk_msg_ids(r)
        case Wk.Resume{}:
          wk_msg_ids(r)
        case Wk.Gate{g, i}:
          wk_msg_ids(r)
        case Wk.ToolDone{}:
          wk_msg_ids(r)
        case Wk.End{}:
          wk_msg_ids(r)

def wk_one_if(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def wk_went_tool(g: Nat, v: Wk.Verdict) -> Nat:
  match v:
    case Wk.Go{}:
      wk_one_if(Nat.is_eq(g, 1n))
    case Wk.Hold{}:
      0n
    case Wk.Release{xs}:
      0n
    case Wk.Kept{}:
      0n
    case Wk.Pass{}:
      0n
    case Wk.Ack{}:
      0n

def wk_counts(e: Wk.Ev, v: Wk.Verdict, n: Nat) -> Nat:
  match e:
    case Wk.Pause{}:
      n
    case Wk.Resume{}:
      n
    case Wk.Gate{g, i}:
      Nat.add(wk_went_tool(g, v), n)
    case Wk.ToolDone{}:
      Nat.sub(n, 1n)
    case Wk.Msg{i, w}:
      n
    case Wk.End{}:
      0n

def wk_parks.gate(v: Wk.Verdict, i: Nat, p: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match v:
    case Wk.Hold{}:
      Some{i}
    case Wk.Go{}:
      None{}
    case Wk.Release{xs}:
      p
    case Wk.Kept{}:
      p
    case Wk.Pass{}:
      p
    case Wk.Ack{}:
      p

def wk_parks(e: Wk.Ev, v: Wk.Verdict, p: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match e:
    case Wk.Gate{g, i}:
      wk_parks.gate(v, i, p)
    case Wk.End{}:
      None{}
    case Wk.Pause{}:
      p
    case Wk.Resume{}:
      p
    case Wk.ToolDone{}:
      p
    case Wk.Msg{i, w}:
      p

def wk_class(v: Wk.Verdict) -> Nat:
  match v:
    case Wk.Go{}:
      0n
    case Wk.Hold{}:
      1n
    case Wk.Release{xs}:
      2n
    case Wk.Kept{}:
      3n
    case Wk.Pass{}:
      4n
    case Wk.Ack{}:
      5n

def wk_expect.gate(b: Bool) -> Nat:
  match b:
    case False{}:
      0n
    case True{}:
      1n

def wk_expect.msg(b: Bool, a: Bool) -> Nat:
  match b:
    case False{}:
      4n
    case True{}:
      match a:
        case True{}:
          3n
        case False{}:
          2n

def wk_expect(e: Wk.Ev, b: Bool, a: Bool) -> Nat:
  match e:
    case Wk.Pause{}:
      5n
    case Wk.Resume{}:
      2n
    case Wk.Gate{g, i}:
      wk_expect.gate(b)
    case Wk.ToolDone{}:
      5n
    case Wk.Msg{i, w}:
      wk_expect.msg(b, a)
    case Wk.End{}:
      5n

def wk_held(s: Wk.St, id: Nat) -> Wk.St:
  match s:
    case Wk.St{m, p, k, n}:
      Wk.St{Wk.Paused{}, Some{id}, k, n}

def wk_after(h: List<&2, Wk.Ev>, s: Wk.St) -> Wk.St:
  match h:
    case Nil{}:
      s
    case Con{e, r}:
      wk_after(r, wk_state(Wk.step(s, e)))

def wk_answers(h: List<&2, Wk.Ev>, +s: Wk.St) -> List<&2, Wk.Verdict>:
  match h:
    case Nil{}:
      Nil{}
    case Con{+e, r}:
      wk_verdict(Wk.step(s, e)) <> wk_answers(r, wk_state(Wk.step(s, e)))

def wk_quiet(h: List<&2, Wk.Ev>) -> Bool:
  match h:
    case Nil{}:
      True{}
    case Con{e, r}:
      match e:
        case Wk.Resume{}:
          False{}
        case Wk.Msg{i, w}:
          match w:
            case True{}:
              False{}
            case False{}:
              wk_quiet(r)
        case Wk.Pause{}:
          wk_quiet(r)
        case Wk.Gate{g, i}:
          wk_quiet(r)
        case Wk.ToolDone{}:
          wk_quiet(r)
        case Wk.End{}:
          wk_quiet(r)

def wk_released(v: Wk.Verdict) -> List<&2, Nat>:
  match v:
    case Wk.Release{xs}:
      xs
    case Wk.Go{}:
      Nil{}
    case Wk.Hold{}:
      Nil{}
    case Wk.Kept{}:
      Nil{}
    case Wk.Pass{}:
      Nil{}
    case Wk.Ack{}:
      Nil{}

def wk_out(h: List<&2, Wk.Ev>, +s: Wk.St) -> List<&2, Nat>:
  match h:
    case Nil{}:
      wk_kept(s)
    case Con{+e, r}:
      List.append(&2, Nat, wk_released(wk_verdict(Wk.step(s, e))), wk_out(r, wk_state(Wk.step(s, e))))

def wk_arrived(h: List<&2, Wk.Ev>, p: Bool) -> List<&2, Nat>:
  match h:
    case Nil{}:
      Nil{}
    case Con{e, r}:
      match e:
        case Wk.Pause{}:
          wk_arrived(r, True{})
        case Wk.Resume{}:
          wk_arrived(r, False{})
        case Wk.Msg{i, w}:
          match p:
            case True{}:
              i <> wk_arrived(r, Bool.not(w))
            case False{}:
              wk_arrived(r, False{})
        case Wk.Gate{g, i}:
          wk_arrived(r, p)
        case Wk.ToolDone{}:
          wk_arrived(r, p)
        case Wk.End{}:
          wk_arrived(r, p)

law wake_runs:
  for +s: Wk.St
  for +e: Wk.Ev
  for wakes: {wk_wakes(e) == True{} : Bool}
  {wk_paused(wk_state(Wk.step(s, e))) == False{} : Bool}

law tool_count_ledger:
  for +s: Wk.St
  for +e: Wk.Ev
  {wk_inflight(wk_state(Wk.step(s, e))) == wk_counts(e, wk_verdict(Wk.step(s, e)), wk_inflight(s)) : Nat}

law parked_names_held:
  for +s: Wk.St
  for +e: Wk.Ev
  {wk_parked(wk_state(Wk.step(s, e))) == wk_parks(e, wk_verdict(Wk.step(s, e)), wk_parked(s)) : Maybe<&2, Nat>}

law answers_by_event:
  for +s: Wk.St
  for +e: Wk.Ev
  {wk_class(wk_verdict(Wk.step(s, e))) == wk_expect(e, wk_paused(s), wk_paused(wk_state(Wk.step(s, e)))) : Nat}

law running_keeps_nothing:
  for +s: Wk.St
  for +e: Wk.Ev
  for clean: {wk_clean(s) == True{} : Bool}
  {wk_clean(wk_state(Wk.step(s, e))) == True{} : Bool}

law pause_never_cancels:
  for +s: Wk.St
  for +e: Wk.Ev
  for keeps: {wk_keeps_count(e) == True{} : Bool}
  {wk_inflight(wk_state(Wk.step(s, e))) == wk_inflight(s) : Nat}

law pause_only_done_lowers:
  for +s: Wk.St
  for +e: Wk.Ev
  for other: {wk_may_lower(e) == False{} : Bool}
  {Nat.is_le(wk_inflight(s), wk_inflight(wk_state(Wk.step(s, e)))) == True{} : Bool}

law pause_then_holds:
  for +s: Wk.St
  for +h: List<&2, Wk.Ev>
  for quiet: {wk_quiet(h) == True{} : Bool}
  for +kind: Nat
  for +id: Nat
  {Wk.step(wk_after(h, wk_state(Wk.step(s, Wk.Pause{}))), Wk.Gate{kind, id}) == (wk_held(wk_after(h, wk_state(Wk.step(s, Wk.Pause{}))), id), Wk.Hold{}) : Wk.St & Wk.Verdict}

law running_then_goes:
  for +s: Wk.St
  for run: {wk_paused(s) == False{} : Bool}
  for +h: List<&2, Wk.Ev>
  for calm: {wk_no_pause(h) == True{} : Bool}
  for +kind: Nat
  for +id: Nat
  {wk_verdict(Wk.step(wk_after(h, s), Wk.Gate{kind, id})) == Wk.Go{} : Wk.Verdict}

law paused_keeps_arrivals:
  for +s: Wk.St
  for +h: List<&2, Wk.Ev>
  for quiet: {wk_quiet(h) == True{} : Bool}
  {wk_kept(wk_after(h, wk_state(Wk.step(s, Wk.Pause{})))) == List.append(&2, Nat, wk_kept(s), wk_msg_ids(h)) : List<&2, Nat>}

law kept_once_in_order:
  for +h: List<&2, Wk.Ev>
  for +s: Wk.St
  {wk_out(h, s) == List.append(&2, Nat, wk_kept(s), wk_arrived(h, wk_paused(s))) : List<&2, Nat>}

law pause_example:
  {wk_answers([Wk.Gate{1n, 1n}, Wk.Pause{}, Wk.Gate{0n, 2n}, Wk.Msg{7n, False{}}, Wk.ToolDone{}, Wk.Msg{8n, True{}}, Wk.Gate{0n, 2n}], wk_init()) == [Wk.Go{}, Wk.Ack{}, Wk.Hold{}, Wk.Kept{}, Wk.Ack{}, Wk.Release{[7n, 8n]}, Wk.Go{}] : List<&2, Wk.Verdict>}

law pause_rust_example:
  {[wk_state(Wk.step(wk_init(), Wk.Pause{})), wk_state(Wk.step(Wk.St{Wk.Paused{}, Some{5n}, [7n], 1n}, Wk.Resume{})), wk_state(Wk.step(Wk.St{Wk.Run{}, Some{5n}, [], 1n}, Wk.Gate{1n, 6n})), wk_state(Wk.step(Wk.St{Wk.Paused{}, None{}, [], 1n}, Wk.Gate{2n, 6n})), wk_state(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [], 1n}, Wk.ToolDone{})), wk_state(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n], 0n}, Wk.Msg{9n, False{}})), wk_state(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n, 9n], 0n}, Wk.Msg{10n, True{}})), wk_state(Wk.step(Wk.St{Wk.Run{}, None{}, [], 0n}, Wk.Msg{11n, True{}})), wk_state(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n], 2n}, Wk.End{}))] == [Wk.St{Wk.Paused{}, None{}, [], 0n}, Wk.St{Wk.Run{}, Some{5n}, [], 1n}, Wk.St{Wk.Run{}, None{}, [], 2n}, Wk.St{Wk.Paused{}, Some{6n}, [], 1n}, Wk.St{Wk.Paused{}, Some{6n}, [], 0n}, Wk.St{Wk.Paused{}, Some{6n}, [7n, 9n], 0n}, Wk.St{Wk.Run{}, Some{6n}, [], 0n}, Wk.St{Wk.Run{}, None{}, [], 0n}, Wk.St{Wk.Paused{}, None{}, [7n], 0n}] : List<&2, Wk.St>} & {[wk_verdict(Wk.step(wk_init(), Wk.Pause{})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, Some{5n}, [7n], 1n}, Wk.Resume{})), wk_verdict(Wk.step(Wk.St{Wk.Run{}, Some{5n}, [], 1n}, Wk.Gate{1n, 6n})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, None{}, [], 1n}, Wk.Gate{2n, 6n})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [], 1n}, Wk.ToolDone{})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n], 0n}, Wk.Msg{9n, False{}})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n, 9n], 0n}, Wk.Msg{10n, True{}})), wk_verdict(Wk.step(Wk.St{Wk.Run{}, None{}, [], 0n}, Wk.Msg{11n, True{}})), wk_verdict(Wk.step(Wk.St{Wk.Paused{}, Some{6n}, [7n], 2n}, Wk.End{}))] == [Wk.Ack{}, Wk.Release{[7n]}, Wk.Go{}, Wk.Hold{}, Wk.Ack{}, Wk.Kept{}, Wk.Release{[7n, 9n, 10n]}, Wk.Pass{}, Wk.Ack{}] : List<&2, Wk.Verdict>}

def wk_spell_mode(m: Wk.Mode, rest: String) -> String:
  match m:
    case Wk.Run{}:
      Wr.put_nat(0n, rest)
    case Wk.Paused{}:
      Wr.put_nat(1n, rest)

def wk_spell_parked(p: Maybe<&2, Nat>, rest: String) -> String:
  match p:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def wk_spell_st(s: Wk.St, rest: String) -> String:
  match s:
    case Wk.St{m, p, k, n}:
      wk_spell_mode(m, wk_spell_parked(p, LawsBase.wire_spell_nats(k, Wr.put_nat(n, rest))))

def wk_spell_ev(e: Wk.Ev, rest: String) -> String:
  match e:
    case Wk.Pause{}:
      Wr.put_nat(0n, rest)
    case Wk.Resume{}:
      Wr.put_nat(1n, rest)
    case Wk.Gate{g, i}:
      Wr.put_nat(2n, Wr.put_nat(g, Wr.put_nat(i, rest)))
    case Wk.ToolDone{}:
      Wr.put_nat(3n, rest)
    case Wk.Msg{i, w}:
      Wr.put_nat(4n, Wr.put_nat(i, Wr.put_bool(w, rest)))
    case Wk.End{}:
      Wr.put_nat(5n, rest)

def wk_spell_umsg(m: Wk.UMsg, rest: String) -> String:
  match m:
    case Wk.UMsg{q, t}:
      Wr.put_nat(q, Wr.put_str(t, rest))

def wk_spell_umsgs.items(ms: List<&2, Wk.UMsg>, rest: String) -> String:
  match ms:
    case Nil{}:
      rest
    case Con{m, r}:
      wk_spell_umsg(m, wk_spell_umsgs.items(r, rest))

def wk_spell_umsgs(+ms: List<&2, Wk.UMsg>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Wk.UMsg, ms), wk_spell_umsgs.items(ms, rest))

def wk_spell_note(n: Maybe<&2, String>, rest: String) -> String:
  match n:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{t}:
      Wr.put_nat(1n, Wr.put_str(t, rest))

def wk_spell_req(r: FWk.Req, rest: String) -> String:
  match r:
    case FWk.Step{s, e}:
      Wr.put_nat(0n, wk_spell_st(s, wk_spell_ev(e, rest)))
    case FWk.Forward{c, ms, n}:
      Wr.put_nat(1n, Wr.put_nat(c, wk_spell_umsgs(ms, wk_spell_note(n, rest))))

def wk_spell_verdict(v: Wk.Verdict, rest: String) -> String:
  match v:
    case Wk.Go{}:
      Wr.put_nat(0n, rest)
    case Wk.Hold{}:
      Wr.put_nat(1n, rest)
    case Wk.Release{xs}:
      Wr.put_nat(2n, LawsBase.wire_spell_nats(xs, rest))
    case Wk.Kept{}:
      Wr.put_nat(3n, rest)
    case Wk.Pass{}:
      Wr.put_nat(4n, rest)
    case Wk.Ack{}:
      Wr.put_nat(5n, rest)

def wk_spell_pick(x: Wk.Pick, rest: String) -> String:
  match x:
    case Wk.Pick{c, ps, b}:
      Wr.put_nat(c, LawsBase.wire_spell_nats(ps, Wr.put_str(b, rest)))

def wk_spell_stepped(r: Wk.St & Wk.Verdict) -> String:
  (s, v) = r
  wk_spell_st(s, wk_spell_verdict(v, ""))

def wk_spell_reply(r: FWk.Req) -> String:
  match r:
    case FWk.Step{s, e}:
      wk_spell_stepped(Wk.step(s, e))
    case FWk.Forward{c, ms, n}:
      wk_spell_pick(Wk.pick(c, ms, n), "")

def wk_read_verdict.release(d: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<Wk.Verdict>:
  match d:
    case Wr.Got{xs, s}:
      Wr.Got{Wk.Release{xs}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def wk_read_verdict.tag(t: Nat, s: String) -> Wr.Dec<Wk.Verdict>:
  match t:
    case 0n:
      Wr.Got{Wk.Go{}, s}
    case 1n:
      Wr.Got{Wk.Hold{}, s}
    case 2n:
      wk_read_verdict.release(Wr.get_list(~Nat, ~Wr.get_nat, s))
    case 3n:
      Wr.Got{Wk.Kept{}, s}
    case 4n:
      Wr.Got{Wk.Pass{}, s}
    case 5n:
      Wr.Got{Wk.Ack{}, s}
    case 6n+x:
      Wr.Bad{}

def wk_read_verdict.go(d: Wr.Dec<Nat>) -> Wr.Dec<Wk.Verdict>:
  match d:
    case Wr.Got{t, s}:
      wk_read_verdict.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def wk_read_verdict(s: String) -> Wr.Dec<Wk.Verdict>:
  wk_read_verdict.go(Wr.get_nat(s))

def wk_read_pick.body(c: Nat, ps: List<&2, Nat>, d: Wr.Dec<String>) -> Wr.Dec<Wk.Pick>:
  match d:
    case Wr.Got{b, s}:
      Wr.Got{Wk.Pick{c, ps, b}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def wk_read_pick.picked(c: Nat, d: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<Wk.Pick>:
  match d:
    case Wr.Got{ps, s}:
      wk_read_pick.body(c, ps, Wr.get_str(s))
    case Wr.Bad{}:
      Wr.Bad{}

def wk_read_pick.cursor(d: Wr.Dec<Nat>) -> Wr.Dec<Wk.Pick>:
  match d:
    case Wr.Got{c, s}:
      wk_read_pick.picked(c, Wr.get_list(~Nat, ~Wr.get_nat, s))
    case Wr.Bad{}:
      Wr.Bad{}

def wk_read_pick(s: String) -> Wr.Dec<Wk.Pick>:
  wk_read_pick.cursor(Wr.get_nat(s))

def wk_nats_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def wk_st_fits(s: Wk.St) -> Bool:
  match s:
    case Wk.St{m, p, k, n}:
      Bool.and(LawsBase.wire_mfits(p), Bool.and(wk_nats_fit(k), LawsBase.wire_fits(n)))

def wk_ev_fits(e: Wk.Ev) -> Bool:
  match e:
    case Wk.Pause{}:
      True{}
    case Wk.Resume{}:
      True{}
    case Wk.Gate{g, i}:
      Bool.and(LawsBase.wire_fits(g), LawsBase.wire_fits(i))
    case Wk.ToolDone{}:
      True{}
    case Wk.Msg{i, w}:
      LawsBase.wire_fits(i)
    case Wk.End{}:
      True{}

def wk_umsg_fits(m: Wk.UMsg) -> Bool:
  match m:
    case Wk.UMsg{q, t}:
      Bool.and(LawsBase.wire_fits(q), LawsBase.wire_fits(String.length(t)))

def wk_umsgs_all(ms: List<&2, Wk.UMsg>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case Con{m, r}:
      Bool.and(wk_umsg_fits(m), wk_umsgs_all(r))

def wk_umsgs_fit(+ms: List<&2, Wk.UMsg>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Wk.UMsg, ms)), wk_umsgs_all(ms))

def wk_note_fits(n: Maybe<&2, String>) -> Bool:
  match n:
    case None{}:
      True{}
    case Some{t}:
      LawsBase.wire_fits(String.length(t))

def wk_req_fits(r: FWk.Req) -> Bool:
  match r:
    case FWk.Step{s, e}:
      Bool.and(wk_st_fits(s), wk_ev_fits(e))
    case FWk.Forward{c, ms, n}:
      Bool.and(LawsBase.wire_fits(c), Bool.and(wk_umsgs_fit(ms), wk_note_fits(n)))

def wk_verdict_fits(v: Wk.Verdict) -> Bool:
  match v:
    case Wk.Release{xs}:
      wk_nats_fit(xs)
    case Wk.Go{}:
      True{}
    case Wk.Hold{}:
      True{}
    case Wk.Kept{}:
      True{}
    case Wk.Pass{}:
      True{}
    case Wk.Ack{}:
      True{}

def wk_pick_fits(x: Wk.Pick) -> Bool:
  match x:
    case Wk.Pick{c, ps, b}:
      Bool.and(LawsBase.wire_fits(c), Bool.and(wk_nats_fit(ps), LawsBase.wire_fits(String.length(b))))

law worker_ffi_decides:
  for +r: FWk.Req
  for h: {wk_req_fits(r) == True{} : Bool}
  {FWk.ffi(wk_spell_req(r, "")) == wk_spell_reply(r) : String}

law worker_ffi_spelled_left_over:
  for +r: FWk.Req
  for +rest: String
  for h: {wk_req_fits(r) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FWk.ffi(wk_spell_req(r, rest)) == Wr.err("worker: input left over") : String}

law worker_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FWk.ffi(s)) == False{} : Bool}
  exs r: FWk.Req
  {(s, (wk_req_fits(r), FWk.ffi(s))) == (wk_spell_req(r, ""), (True{}, wk_spell_reply(r))) : String & (Bool & String)}

law worker_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FWk.ffi(s), Wr.err("worker: malformed request")) == False{} : Bool}
  exs r: FWk.Req
  exs rest: String
  {(s, wk_req_fits(r)) == (wk_spell_req(r, rest), True{}) : String & Bool}

law worker_ffi_unknown_req:
  for +n: Nat
  for +rest: String
  {FWk.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("worker: malformed request") : String}

law worker_ffi_unknown_mode:
  for +n: Nat
  for +rest: String
  {FWk.ffi(Wr.put_nat(0n, Wr.put_nat(2n+n, rest))) == Wr.err("worker: malformed request") : String}

law worker_ffi_unknown_parked:
  for +m: Wk.Mode
  for +n: Nat
  for +rest: String
  {FWk.ffi(Wr.put_nat(0n, wk_spell_mode(m, Wr.put_nat(2n+n, rest)))) == Wr.err("worker: malformed request") : String}

law worker_ffi_unknown_ev:
  for +s: Wk.St
  for +n: Nat
  for +rest: String
  for h: {wk_st_fits(s) == True{} : Bool}
  {FWk.ffi(Wr.put_nat(0n, wk_spell_st(s, Wr.put_nat(6n+n, rest)))) == Wr.err("worker: malformed request") : String}

law worker_ffi_unknown_note:
  for +c: Nat
  for +ms: List<&2, Wk.UMsg>
  for +n: Nat
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(c), wk_umsgs_fit(ms)) == True{} : Bool}
  {FWk.ffi(Wr.put_nat(1n, Wr.put_nat(c, wk_spell_umsgs(ms, Wr.put_nat(2n+n, rest))))) == Wr.err("worker: malformed request") : String}

law worker_ffi_st_reads_spelled:
  for +x: Wk.St
  for +rest: String
  for h: {wk_st_fits(x) == True{} : Bool}
  {FWk.get_st(wk_spell_st(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Wk.St>}

law worker_reply_verdict_unambiguous:
  for +x: Wk.Verdict
  for +rest: String
  for h: {wk_verdict_fits(x) == True{} : Bool}
  {wk_read_verdict(wk_spell_verdict(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Wk.Verdict>}

law worker_reply_pick_unambiguous:
  for +x: Wk.Pick
  for +rest: String
  for h: {wk_pick_fits(x) == True{} : Bool}
  {wk_read_pick(wk_spell_pick(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Wk.Pick>}

law worker_ffi_example:
  {[FWk.ffi("0,0,0,0,0,0,"), FWk.ffi("0,1,1,5,1,7,1,4,9,F"), FWk.ffi("0,1,1,5,1,7,1,4,9,T"), FWk.ffi("1,1,2,1,2,hi3,2,yo1,1,n"), FWk.ffi("2,"), FWk.ffi("0,2,"), FWk.ffi("0,0,2,"), FWk.ffi("0,0,0,0,0,6,"), FWk.ffi("1,0,0,2,"), FWk.ffi("0,0,0,0,0,0,x")] == ["1,0,0,0,5,", "1,1,5,2,7,9,1,3,", "0,1,5,0,1,2,2,7,9,", "3,1,3,22,yo\n\n[note from main] n", "E worker: malformed request", "E worker: malformed request", "E worker: malformed request", "E worker: malformed request", "E worker: malformed request", "E worker: input left over"] : List<&2, String>}

law worker_ffi_premises_witness:
  {Bool.and(wk_req_fits(FWk.Step{wk_init(), Wk.Pause{}}), Bool.and(wk_req_fits(FWk.Forward{0n, [], None{}}), Bool.and(wk_st_fits(wk_init()), Bool.and(wk_verdict_fits(Wk.Go{}), wk_pick_fits(Wk.Pick{0n, [], ""}))))) == True{} : Bool} & {FWk.ffi("") == Wr.err("worker: malformed request") : String}

law resume_running_noop:
  for +p: Maybe<&2, Nat>
  for +k: List<&2, Nat>
  for +n: Nat
  {Wk.step(Wk.St{Wk.Run{}, p, k, n}, Wk.Resume{}) == (Wk.St{Wk.Run{}, p, k, n}, Wk.Release{Nil{}}) : Wk.St & Wk.Verdict}
