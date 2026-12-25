import Base
import ../bend/ffi_job.bend as FJb
import ../bend/ffi_job_rewind.bend as FJr
import ../bend/job.bend as Jb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law job_output_bounded:
  for +c: Nat
  for es: List<&2, Jb.JEv>
  {Nat.is_le(Jb.J.kept(Jb.run(Some{c}, es)), c) == True{} : Bool}

law job_no_silent_loss:
  for +cap: Maybe<&2, Nat>
  for +es: List<&2, Jb.JEv>
  {Nat.add(Jb.J.kept(Jb.run(cap, es)), Jb.J.dropped(Jb.run(cap, es))) == Jb.produced(es) : Nat}

law job_optout_keeps_all:
  for es: List<&2, Jb.JEv>
  {Jb.J.dropped(Jb.run(None{}, es)) == 0n : Nat}

law job_cap_drops_only_excess:
  for +c: Nat
  for +es: List<&2, Jb.JEv>
  for fits: {Nat.is_le(Jb.produced(es), c) == True{} : Bool}
  {Jb.J.dropped(Jb.run(Some{c}, es)) == 0n : Nat}

law job_ends_once:
  for +cap: Maybe<&2, Nat>
  for +es: List<&2, Jb.JEv>
  {List.length(&2, Jb.End, Jb.ends(cap, es)) == Jb.once(Jb.has_end(es)) : Nat}

law job_end_is_final:
  for +cap: Maybe<&2, Nat>
  for +pre: List<&2, Jb.JEv>
  for post: List<&2, Jb.JEv>
  for ended: {Jb.has_end(pre) == True{} : Bool}
  {Jb.run(cap, List.append(&2, Jb.JEv, pre, post)) == Jb.run(cap, pre) : Jb.J}

law call_blocks_at_most_budget:
  for +b: Nat
  for +es: List<&2, Jb.JEv>
  for long: {Nat.is_le(b, Jb.ticks(es)) == True{} : Bool}
  {Maybe.is_some(&2, Jb.Wait, Jb.wait(es, b)) == True{} : Bool}

law call_settles_with_job:
  for +cap: Maybe<&2, Nat>
  for +b: Nat
  for +es: List<&2, Jb.JEv>
  for +x: Jb.End
  for settled: {Jb.wait(es, b) == Some{Jb.Settled{x}} : Maybe<&2, Jb.Wait>}
  {Jb.ends(cap, es) == [x] : List<&2, Jb.End>}

law rewind_stops_orphans:
  for +js: List<&2, Jb.Slot>
  for +keep: List<&2, Nat>
  {Jb.running_in(Jb.rewind(js, keep), keep) == True{} : Bool}

law rewind_keeps_target_jobs:
  for +js: List<&2, Jb.Slot>
  for +keep: List<&2, Nat>
  {Jb.kept(Jb.rewind(js, keep), js, keep) == True{} : Bool}

law job_feed_fits:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for fits: {Nat.is_le(Nat.add(Nat.add(k, d), n), t) == True{} : Bool}
  {Jb.feed(t, cap, Jb.Live{k, d}, Jb.Out{n}) == Jb.step(cap, Jb.Live{k, d}, Jb.Out{n}) : Jb.J}

def job_part(e2: Jb.JEv, e: Jb.JEv) -> Type:
  match e:
    case Jb.Out{n}:
      Sigma<&1, &1, Nat, m => {e2 == Jb.Out{m} : Jb.JEv} & {Nat.is_le(m, n) == True{} : Bool}>
    case Jb.Quit{c}:
      {e2 == Jb.Quit{c} : Jb.JEv}
    case Jb.Kill{}:
      {e2 == Jb.Kill{} : Jb.JEv}
    case Jb.Tick{}:
      {e2 == Jb.Tick{} : Jb.JEv}

law job_feed_cuts_output:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  exs e2: Jb.JEv
  job_part(e2, e) & {Jb.feed(t, cap, j, e) == Jb.step(cap, j, e2) : Jb.J}

law job_feed_bounded:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for e: Jb.JEv
  for below: {Nat.is_le(Jb.J.total(j), t) == True{} : Bool}
  {Nat.is_le(Jb.J.total(Jb.feed(t, cap, j, e)), t) == True{} : Bool}

law job_feed_fills:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +k: Nat
  for +d: Nat
  for +n: Nat
  for below: {Nat.is_le(Nat.add(k, d), t) == True{} : Bool}
  for over: {Nat.is_lt(t, Nat.add(Nat.add(k, d), n)) == True{} : Bool}
  {Jb.J.total(Jb.feed(t, cap, Jb.Live{k, d}, Jb.Out{n})) == t : Nat}

def wire_job_fits(j: Jb.J) -> Bool:
  match j:
    case Jb.Live{k, d}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(d))
    case Jb.Ended{k, d, e}:
      Bool.and(LawsBase.wire_fits(k), LawsBase.wire_fits(d))

def wire_ev_fits(e: Jb.JEv) -> Bool:
  match e:
    case Jb.Out{n}:
      LawsBase.wire_fits(n)
    case Jb.Quit{c}:
      True{}
    case Jb.Kill{}:
      True{}
    case Jb.Tick{}:
      True{}

law job_entry:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(cap) == True{} : Bool}
  for hj: {wire_job_fits(j) == True{} : Bool}
  for he: {wire_ev_fits(e) == True{} : Bool}
  {FJb.ffi(FJb.put_req(t, cap, j, e)) == FJb.put_reply(Jb.feed(t, cap, j, e), Jb.ends.of(j, e)) : String}

def job_spell_code(c: Jb.Code, rest: String) -> String:
  match c:
    case Jb.Code{hi, lo}:
      Wr.put_u32(hi, Wr.put_u32(lo, rest))

def job_spell_end(e: Jb.End, rest: String) -> String:
  match e:
    case Jb.Exited{c}:
      Wr.put_nat(0n, job_spell_code(c, rest))
    case Jb.Killed{}:
      Wr.put_nat(1n, rest)

def job_spell_job(j: Jb.J, rest: String) -> String:
  match j:
    case Jb.Live{k, d}:
      Wr.put_nat(0n, Wr.put_nat(k, Wr.put_nat(d, rest)))
    case Jb.Ended{k, d, x}:
      Wr.put_nat(1n, Wr.put_nat(k, Wr.put_nat(d, job_spell_end(x, rest))))

def job_spell_ev(e: Jb.JEv, rest: String) -> String:
  match e:
    case Jb.Out{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case Jb.Quit{c}:
      Wr.put_nat(1n, job_spell_code(c, rest))
    case Jb.Kill{}:
      Wr.put_nat(2n, rest)
    case Jb.Tick{}:
      Wr.put_nat(3n, rest)

def job_spell_cap(c: Maybe<&2, Nat>, rest: String) -> String:
  match c:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def job_spell_req(t: Nat, cap: Maybe<&2, Nat>, j: Jb.J, e: Jb.JEv) -> String:
  Wr.put_nat(t, job_spell_cap(cap, job_spell_job(j, job_spell_ev(e, ""))))

def job_spell_ends(es: List<&2, Jb.End>, rest: String) -> String:
  match es:
    case Nil{}:
      rest
    case x <> t:
      job_spell_end(x, job_spell_ends(t, rest))

def job_spell_answer(+t: Nat, +cap: Maybe<&2, Nat>, +j: Jb.J, +e: Jb.JEv) -> String:
  +es = Jb.ends.of(j, e)
  job_spell_job(Jb.feed(t, cap, j, e), Wr.put_nat(List.length(&2, Jb.End, es), job_spell_ends(es, "")))

law job_entry_answers:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(cap) == True{} : Bool}
  for hj: {wire_job_fits(j) == True{} : Bool}
  for he: {wire_ev_fits(e) == True{} : Bool}
  {FJb.ffi(job_spell_req(t, cap, j, e)) == job_spell_answer(t, cap, j, e) : String}

law job_entry_bad_bound:
  for +s: String
  for no: @t: Nat -> @r: String -> {LawsBase.wire_fits(t) == True{} : Bool} -> {s == Wr.put_nat(t, r) : String} -> Empty
  {FJb.ffi(s) == Wr.err("job: bad bound") : String}

law job_entry_bad_cap:
  for +t: Nat
  for +r: String
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for no: @c: Maybe<&2, Nat> -> @q: String -> {LawsBase.wire_mfits(c) == True{} : Bool} -> {r == job_spell_cap(c, q) : String} -> Empty
  {FJb.ffi(Wr.put_nat(t, r)) == Wr.err("job: bad cap") : String}

law job_entry_bad_job:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +r: String
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(cap) == True{} : Bool}
  for no: @j: Jb.J -> @q: String -> {wire_job_fits(j) == True{} : Bool} -> {r == job_spell_job(j, q) : String} -> Empty
  {FJb.ffi(Wr.put_nat(t, job_spell_cap(cap, r))) == Wr.err("job: bad job") : String}

law job_entry_bad_event:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +r: String
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(cap) == True{} : Bool}
  for hj: {wire_job_fits(j) == True{} : Bool}
  for no: @e: Jb.JEv -> @q: String -> {wire_ev_fits(e) == True{} : Bool} -> {r == job_spell_ev(e, q) : String} -> Empty
  {FJb.ffi(Wr.put_nat(t, job_spell_cap(cap, job_spell_job(j, r)))) == Wr.err("job: bad event") : String}

law job_entry_left_over:
  for +t: Nat
  for +cap: Maybe<&2, Nat>
  for +j: Jb.J
  for +e: Jb.JEv
  for +x: Char
  for +r: String
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(cap) == True{} : Bool}
  for hj: {wire_job_fits(j) == True{} : Bool}
  for he: {wire_ev_fits(e) == True{} : Bool}
  {FJb.ffi(Wr.put_nat(t, job_spell_cap(cap, job_spell_job(j, job_spell_ev(e, SCon{x, r}))))) == Wr.err("job: input left over") : String}

law job_entry_example:
  {FJb.ffi("100,1,10,0,0,0,0,6,") == "0,6,0,0," : String} &
  {FJb.ffi("100,1,10,0,8,0,0,6,") == "0,10,4,0," : String} &
  {FJb.ffi("100,0,0,3,0,1,0,7,") == "1,3,0,0,0,7,1,0,0,7," : String} &
  {FJb.ffi("100,0,0,3,0,2,") == "1,3,0,1,1,1," : String} &
  {FJb.ffi("100,0,1,3,0,1,2,") == "1,3,0,1,0," : String} &
  {FJb.ffi("20,0,0,15,0,0,9,") == "0,20,0,0," : String} &
  {FJb.ffi("") == "E job: bad bound" : String} &
  {FJb.ffi("5,2,") == "E job: bad cap" : String} &
  {FJb.ffi("5,0,2,") == "E job: bad job" : String} &
  {FJb.ffi("5,0,0,1,1,4,") == "E job: bad event" : String} &
  {FJb.ffi("5,0,0,1,1,2,x") == "E job: input left over" : String}

law job_req_fits_example:
  {LawsBase.wire_fits(5n) == True{} : Bool} & {LawsBase.wire_mfits(Some{10n}) == True{} : Bool} & {wire_job_fits(Jb.Live{1n, 2n}) == True{} : Bool} & {wire_job_fits(Jb.Ended{3n, 4n, Jb.Killed{}}) == True{} : Bool} & {wire_ev_fits(Jb.Out{6n}) == True{} : Bool} & {wire_ev_fits(Jb.Tick{}) == True{} : Bool}

def rw_spell_commit(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def rw_spell_seen(s: Jb.Seen, rest: String) -> String:
  match s:
    case Jb.Seen{r, a}:
      Wr.put_bool(r, rw_spell_commit(a, rest))

def rw_spell_seens(js: List<&2, Jb.Seen>, rest: String) -> String:
  match js:
    case Nil{}:
      rest
    case s <> t:
      rw_spell_seen(s, rw_spell_seens(t, rest))

def rw_spell_req(target: Maybe<&2, Nat>, +js: List<&2, Jb.Seen>) -> String:
  rw_spell_commit(target, Wr.put_nat(List.length(&2, Jb.Seen, js), rw_spell_seens(js, "")))

def rw_spell_bools(bs: List<&2, Bool>, rest: String) -> String:
  match bs:
    case Nil{}:
      rest
    case b <> t:
      Wr.put_bool(b, rw_spell_bools(t, rest))

def rw_spell_kills(+ks: List<&2, Bool>) -> String:
  Wr.put_nat(List.length(&2, Bool, ks), rw_spell_bools(ks, ""))

def rw_seens_fit(js: List<&2, Jb.Seen>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case s <> t:
      match s:
        case Jb.Seen{r, a}:
          Bool.and(LawsBase.wire_mfits(a), rw_seens_fit(t))

def rw_req_fits(target: Maybe<&2, Nat>, +js: List<&2, Jb.Seen>) -> Bool:
  Bool.and(LawsBase.wire_mfits(target), Bool.and(LawsBase.wire_fits(List.length(&2, Jb.Seen, js)), rw_seens_fit(js)))

def rw_held_spec(target: Maybe<&2, Nat>, after: Maybe<&2, Nat>) -> Bool:
  match target after:
    case None{} None{}:
      False{}
    case None{} Some{a}:
      False{}
    case Some{t} None{}:
      True{}
    case Some{t} Some{a}:
      Bool.not(Nat.is_le(t, a))

def rw_slots(js: List<&2, Jb.Seen>, +i: Nat) -> List<&2, Jb.Slot>:
  match js:
    case Nil{}:
      Nil{}
    case s <> t:
      match s:
        case Jb.Seen{r, a}:
          Jb.Slot{i, r} <> rw_slots(t, 1n+i)

def rw_put_if(b: Bool, x: Nat, xs: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      x <> xs
    case False{}:
      xs

def rw_held_ids(js: List<&2, Jb.Seen>, +target: Maybe<&2, Nat>, +i: Nat) -> List<&2, Nat>:
  match js:
    case Nil{}:
      Nil{}
    case s <> t:
      match s:
        case Jb.Seen{r, a}:
          rw_put_if(rw_held_spec(target, a), i, rw_held_ids(t, target, 1n+i))

def rw_stop_if(k: Bool, s: Jb.Slot) -> Jb.Slot:
  match k:
    case True{}:
      match s:
        case Jb.Slot{i, r}:
          Jb.Slot{i, False{}}
    case False{}:
      s

def rw_stopped(ss: List<&2, Jb.Slot>, ks: List<&2, Bool>) -> List<&2, Jb.Slot>:
  match ss ks:
    case Nil{} Nil{}:
      Nil{}
    case Nil{} k <> kr:
      Nil{}
    case s <> sr Nil{}:
      s <> sr
    case s <> sr k <> kr:
      rw_stop_if(k, s) <> rw_stopped(sr, kr)

law job_rewind_kills_per_job:
  for +xs: List<&2, Jb.Seen>
  for +ys: List<&2, Jb.Seen>
  for +target: Maybe<&2, Nat>
  {Jb.kills(List.append(&2, Jb.Seen, xs, ys), target) == List.append(&2, Bool, Jb.kills(xs, target), Jb.kills(ys, target)) : List<&2, Bool>}

law job_rewind_spares_stopped:
  for +a: Maybe<&2, Nat>
  for +target: Maybe<&2, Nat>
  {Jb.kills([Jb.Seen{False{}, a}], target) == [False{}] : List<&2, Bool>}

law job_rewind_spares_presession:
  for +t: Nat
  {Jb.kills([Jb.Seen{True{}, None{}}], Some{t}) == [False{}] : List<&2, Bool>}

law job_rewind_spares_older:
  for +t: Nat
  for +a: Nat
  for before: {Nat.is_lt(a, t) == True{} : Bool}
  {Jb.kills([Jb.Seen{True{}, Some{a}}], Some{t}) == [False{}] : List<&2, Bool>}

law job_rewind_kills_newer:
  for +t: Nat
  for +a: Nat
  for after: {Nat.is_le(t, a) == True{} : Bool}
  {Jb.kills([Jb.Seen{True{}, Some{a}}], Some{t}) == [True{}] : List<&2, Bool>}

law job_rewind_kills_without_target:
  for +a: Maybe<&2, Nat>
  {Jb.kills([Jb.Seen{True{}, a}], None{}) == [True{}] : List<&2, Bool>}

law job_rewind_refines:
  for +js: List<&2, Jb.Seen>
  for +target: Maybe<&2, Nat>
  {rw_stopped(rw_slots(js, 0n), Jb.kills(js, target)) == Jb.rewind(rw_slots(js, 0n), rw_held_ids(js, target, 0n)) : List<&2, Jb.Slot>}

law job_rewind_stops_orphans:
  for +js: List<&2, Jb.Seen>
  for +target: Maybe<&2, Nat>
  {Jb.running_in(rw_stopped(rw_slots(js, 0n), Jb.kills(js, target)), rw_held_ids(js, target, 0n)) == True{} : Bool}

law job_rewind_keeps_target_jobs:
  for +js: List<&2, Jb.Seen>
  for +target: Maybe<&2, Nat>
  {Jb.kept(rw_stopped(rw_slots(js, 0n), Jb.kills(js, target)), rw_slots(js, 0n), rw_held_ids(js, target, 0n)) == True{} : Bool}

law job_rewind_entry_answers:
  for +target: Maybe<&2, Nat>
  for +js: List<&2, Jb.Seen>
  for +fits: {rw_req_fits(target, js) == True{} : Bool}
  {FJr.ffi(rw_spell_req(target, js)) == rw_spell_kills(Jb.kills(js, target)) : String}

law job_rewind_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FJr.ffi(s)) == False{} : Bool}
  exs target: Maybe<&2, Nat>
  exs js: List<&2, Jb.Seen>
  {rw_req_fits(target, js) == True{} : Bool} & {s == rw_spell_req(target, js) : String}

law job_rewind_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FJr.ffi(s)) == True{} : Bool}
  {FJr.ffi(s) == Wr.err("job_rewind: malformed request") : String}

law job_rewind_entry_example:
  {FJr.ffi("1,5,3,T0,T1,4,T1,5,") == "3,FFT" : String} &
  {FJr.ffi("0,2,T0,F0,") == "2,TF" : String} &
  {FJr.ffi("1,5,4,F1,9,T1,9,T1,4,T0,") == "4,FTFF" : String} &
  {FJr.ffi("0,0,") == "0," : String} &
  {FJr.ffi("1,5,1,T2,") == "E job_rewind: malformed request" : String} &
  {FJr.ffi("0,1,T0,x") == "E job_rewind: malformed request" : String} &
  {FJr.ffi("") == "E job_rewind: malformed request" : String} &
  {FJr.ffi("0,2,T0,") == "E job_rewind: malformed request" : String}

law job_rewind_req_fits_example:
  {rw_req_fits(Some{5n}, [Jb.Seen{True{}, None{}}, Jb.Seen{False{}, Some{9n}}]) == True{} : Bool}

def wt_spell_turn(t: Jb.Turn) -> String:
  match t:
    case Jb.Waits{}:
      Wr.put_nat(0n, "")
    case Jb.Settles{}:
      Wr.put_nat(1n, "")
    case Jb.Detaches{}:
      Wr.put_nat(2n, "")

def wt_poll_spec(due: Bool, ready: Bool) -> Jb.Turn:
  match due ready:
    case True{} True{}:
      Jb.Detaches{}
    case True{} False{}:
      Jb.Detaches{}
    case False{} True{}:
      Jb.Settles{}
    case False{} False{}:
      Jb.Waits{}

law job_wait_poll_exact:
  for due: Bool
  for ready: Bool
  {Jb.poll(due, ready) == wt_poll_spec(due, ready) : Jb.Turn}

def wt_end_of(e: Jb.JEv) -> Maybe<&2, Jb.End>:
  match e:
    case Jb.Out{n}:
      None{}
    case Jb.Quit{c}:
      Some{Jb.Exited{c}}
    case Jb.Kill{}:
      Some{Jb.Killed{}}
    case Jb.Tick{}:
      None{}

def wt_take(t: Jb.Turn, x: Maybe<&2, Jb.End>, next: Maybe<&2, Jb.Wait>) -> Maybe<&2, Jb.Wait>:
  match t:
    case Jb.Waits{}:
      next
    case Jb.Settles{}:
      match x:
        case None{}:
          None{}
        case Some{e}:
          Some{Jb.Settled{e}}
    case Jb.Detaches{}:
      Some{Jb.Detached{}}

def wt_ticks_of(e: Jb.JEv) -> Nat:
  match e:
    case Jb.Out{n}:
      0n
    case Jb.Quit{c}:
      0n
    case Jb.Kill{}:
      0n
    case Jb.Tick{}:
      1n

law job_wait_polls_each_event:
  for +e: Jb.JEv
  for rest: List<&2, Jb.JEv>
  for +left: Nat
  {Jb.wait(e <> rest, left) == wt_take(Jb.poll(Nat.is_eq(left, 0n), Maybe.is_some(&2, Jb.End, wt_end_of(e))), wt_end_of(e), Jb.wait(rest, Nat.sub(left, wt_ticks_of(e)))) : Maybe<&2, Jb.Wait>}
