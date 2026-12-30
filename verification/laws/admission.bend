import Base
import ../bend/admission.bend as Ad
import ../bend/ffi_admission.bend as FAd
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def adm_ts(s: Ad.St) -> List<&2, Ad.Tk>:
  match s:
    case Ad.St{l, q, ts}:
      ts

def adm_lim(s: Ad.St) -> Ad.Lim:
  match s:
    case Ad.St{l, q, ts}:
      l

def adm_status(+s: Ad.St, k: Nat) -> Maybe<&2, Ad.Tk>:
  List.get(&2, Ad.Tk, adm_ts(s), k)

def adm_run(os: List<&2, Ad.Op>, s: Ad.St) -> Ad.St:
  match os:
    case Nil{}:
      s
    case o <> r:
      adm_run(r, Ad.step(s, o))

def ads_same(a: Ad.Cls, b: Ad.Cls) -> Bool:
  match a b:
    case Ad.Ia{} Ad.Ia{}:
      True{}
    case Ad.Ia{} Ad.Bg{}:
      False{}
    case Ad.Bg{} Ad.Ia{}:
      False{}
    case Ad.Bg{} Ad.Bg{}:
      True{}

def ads_holding(s: Ad.Sts) -> Bool:
  match s:
    case Ad.Queued{}:
      False{}
    case Ad.Granted{}:
      True{}
    case Ad.Held{}:
      True{}
    case Ad.Preempted{}:
      False{}
    case Ad.Ended{}:
      False{}

def ads_waiting(s: Ad.Sts) -> Bool:
  match s:
    case Ad.Queued{}:
      True{}
    case Ad.Granted{}:
      False{}
    case Ad.Held{}:
      False{}
    case Ad.Preempted{}:
      False{}
    case Ad.Ended{}:
      False{}

def ads_holds(+c: Ad.Cls, t: Ad.Tk) -> Bool:
  match t:
    case Ad.Tk{tc, s}:
      Bool.and(ads_holding(s), ads_same(c, tc))

def ads_waits(+c: Ad.Cls, t: Ad.Tk) -> Bool:
  match t:
    case Ad.Tk{tc, s}:
      Bool.and(ads_waiting(s), ads_same(c, tc))

def ads_one(b: Bool, n: Nat) -> Nat:
  match b:
    case True{}:
      1n+n
    case False{}:
      n

def ads_held(+c: Ad.Cls, ts: List<&2, Ad.Tk>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case h <> r:
      ads_one(ads_holds(c, h), ads_held(c, r))

def ads_queued(+c: Ad.Cls, ts: List<&2, Ad.Tk>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case h <> r:
      ads_one(ads_waits(c, h), ads_queued(c, r))

def ads_busy(+ts: List<&2, Ad.Tk>) -> Nat:
  Nat.add(ads_held(Ad.Ia{}, ts), ads_held(Ad.Bg{}, ts))

def ads_room(l: Ad.Lim, n: Nat) -> Bool:
  match l:
    case Ad.Unl{}:
      True{}
    case Ad.Cap{p}:
      Nat.is_le(n, p)

def adm_within(l: Ad.Lim, n: Nat) -> Bool:
  match l:
    case Ad.Unl{}:
      True{}
    case Ad.Cap{p}:
      Nat.is_le(n, 1n+p)

def ads_left(a: Nat, n: Nat) -> Nat:
  match a n:
    case 0n _:
      0n
    case 1n+b 0n:
      1n+b
    case 1n+b 1n+m:
      ads_left(b, m)

def ads_free(l: Ad.Lim, n: Nat) -> Maybe<&2, Nat>:
  match l:
    case Ad.Unl{}:
      None{}
    case Ad.Cap{p}:
      Some{ads_left(1n+p, n)}

def ads_head(w: Bool, f: Maybe<&2, Nat>, c: Ad.Cls, h: Ad.Tk) -> Ad.Tk:
  match w:
    case False{}:
      h
    case True{}:
      match f:
        case None{}:
          Ad.Tk{c, Ad.Granted{}}
        case Some{n}:
          match n:
            case 0n:
              h
            case 1n+k:
              Ad.Tk{c, Ad.Granted{}}

def ads_next(w: Bool, f: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match w:
    case False{}:
      f
    case True{}:
      match f:
        case None{}:
          None{}
        case Some{n}:
          match n:
            case 0n:
              Some{0n}
            case 1n+k:
              Some{k}

def ads_take(+c: Ad.Cls, ts: List<&2, Ad.Tk>, +f: Maybe<&2, Nat>) -> List<&2, Ad.Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case +h <> r:
      +w = ads_waits(c, h)
      ads_head(w, f, c, h) <> ads_take(c, r, ads_next(w, f))

def ads_grant.then(idle: Bool, f: Maybe<&2, Nat>, t: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  match idle:
    case True{}:
      ads_take(Ad.Bg{}, t, f)
    case False{}:
      t

def ads_grant(+l: Ad.Lim, +ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  +f = ads_free(l, ads_busy(ts))
  +t1 = ads_take(Ad.Ia{}, ts, f)
  ads_grant.then(Bool.and(Nat.is_eq(ads_held(Ad.Ia{}, t1), 0n), Nat.is_eq(ads_queued(Ad.Ia{}, t1), 0n)), f, t1)

def adm_grantable(s: Ad.St) -> Bool:
  match s:
    case Ad.St{l, q, +ts}:
      Bool.and(ads_room(l, ads_busy(ts)), Bool.or(Bool.not(Nat.is_eq(ads_queued(Ad.Ia{}, ts), 0n)), Bool.and(Bool.not(Nat.is_eq(ads_queued(Ad.Bg{}, ts), 0n)), Nat.is_eq(ads_held(Ad.Ia{}, ts), 0n))))

def adm_calm(+ts: List<&2, Ad.Tk>) -> Bool:
  Bool.or(Nat.is_eq(ads_held(Ad.Bg{}, ts), 0n), Nat.is_eq(ads_queued(Ad.Ia{}, ts), 0n))

def adm_freed.at(m: Maybe<&2, Ad.Tk>, rel: Bool) -> Nat:
  match m rel:
    case Some{Ad.Tk{c, Ad.Held{}}} True{}:
      1n
    case Some{Ad.Tk{c, Ad.Granted{}}} False{}:
      1n
    case _ _:
      0n

def adm_freed.ia(l: Ad.Lim, n: Nat) -> Nat:
  match l:
    case Ad.Unl{}:
      0n
    case Ad.Cap{p}:
      n

def adm_freed(+s: Ad.St, o: Ad.Op) -> Nat:
  match o:
    case Ad.Admit{c}:
      match c:
        case Ad.Ia{}:
          adm_freed.ia(adm_lim(s), ads_held(Ad.Bg{}, adm_ts(s)))
        case Ad.Bg{}:
          0n
    case Ad.Collect{k}:
      0n
    case Ad.Release{k}:
      adm_freed.at(List.get(&2, Ad.Tk, adm_ts(s), k), True{})
    case Ad.Depart{k}:
      adm_freed.at(List.get(&2, Ad.Tk, adm_ts(s), k), False{})
    case Ad.Limit{l, q}:
      0n

def adm_fifo(+c: Ad.Cls, ts: List<&2, Ad.Tk>, +seen: Bool) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case +h <> r:
      Bool.and(Bool.not(Bool.and(seen, ads_holds(c, h))), adm_fifo(c, r, Bool.or(seen, ads_waits(c, h))))

def adm_fifo_both(+ts: List<&2, Ad.Tk>) -> Bool:
  Bool.and(adm_fifo(Ad.Ia{}, ts, False{}), adm_fifo(Ad.Bg{}, ts, False{}))

def adm_waits_ia(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case Some{Ad.Tk{Ad.Ia{}, Ad.Queued{}}}:
      True{}
    case _:
      False{}

def adm_pot(ts: List<&2, Ad.Tk>, w: Nat) -> Nat:
  match ts:
    case Nil{}:
      0n
    case +h <> +r:
      match w:
        case 0n:
          ads_held(Ad.Ia{}, h <> r)
        case 1n+p:
          ads_one(Bool.or(ads_holds(Ad.Ia{}, h), ads_waits(Ad.Ia{}, h)), adm_pot(r, p))

def adm_ahead(+s: Ad.St, w: Nat) -> Nat:
  adm_pot(adm_ts(s), w)

def adm_frees.at(m: Maybe<&2, Ad.Tk>, rel: Bool) -> Nat:
  match m rel:
    case Some{Ad.Tk{Ad.Ia{}, Ad.Held{}}} True{}:
      1n
    case Some{Ad.Tk{Ad.Ia{}, Ad.Granted{}}} False{}:
      1n
    case _ _:
      0n

def adm_frees(+s: Ad.St, o: Ad.Op) -> Nat:
  match o:
    case Ad.Admit{c}:
      0n
    case Ad.Collect{k}:
      0n
    case Ad.Release{k}:
      adm_frees.at(List.get(&2, Ad.Tk, adm_ts(s), k), True{})
    case Ad.Depart{k}:
      adm_frees.at(List.get(&2, Ad.Tk, adm_ts(s), k), False{})
    case Ad.Limit{l, q}:
      0n

def adm_frees_run(os: List<&2, Ad.Op>, +s: Ad.St) -> Nat:
  match os:
    case Nil{}:
      0n
    case +o <> r:
      Nat.add(adm_frees(s, o), adm_frees_run(r, Ad.step(s, o)))

def adm_waits_thru(os: List<&2, Ad.Op>, +s: Ad.St, +w: Nat) -> Bool:
  match os:
    case Nil{}:
      adm_waits_ia(adm_status(s, w))
    case +o <> r:
      Bool.and(adm_waits_ia(adm_status(s, w)), adm_waits_thru(r, Ad.step(s, o), w))

def adm_ended(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case Some{Ad.Tk{c, Ad.Ended{}}}:
      True{}
    case _:
      False{}

def adm_took(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case Some{Ad.Tk{c, Ad.Held{}}}:
      True{}
    case _:
      False{}

def adm_finish(m: Maybe<&2, Ad.Tk>, k: Nat) -> Ad.Op:
  match m:
    case Some{Ad.Tk{c, Ad.Queued{}}}:
      Ad.Depart{k}
    case Some{Ad.Tk{c, Ad.Granted{}}}:
      Ad.Depart{k}
    case _:
      Ad.Release{k}

def adm_last.go(r: List<&2, Ad.Tk>, t: Ad.Tk) -> Maybe<&2, Ad.Tk>:
  match r:
    case Nil{}:
      Some{t}
    case u <> v:
      adm_last.go(v, u)

def adm_last(ts: List<&2, Ad.Tk>) -> Maybe<&2, Ad.Tk>:
  match ts:
    case Nil{}:
      None{}
    case t <> r:
      adm_last.go(r, t)

def adm_fresh(c: Ad.Cls, x: Ad.Sts) -> Bool:
  match c:
    case Ad.Ia{}:
      match x:
        case Ad.Queued{}:
          True{}
        case Ad.Granted{}:
          False{}
        case Ad.Held{}:
          True{}
        case Ad.Preempted{}:
          False{}
        case Ad.Ended{}:
          True{}
    case Ad.Bg{}:
      match x:
        case Ad.Queued{}:
          True{}
        case Ad.Granted{}:
          False{}
        case Ad.Held{}:
          True{}
        case Ad.Preempted{}:
          False{}
        case Ad.Ended{}:
          False{}

def adm_taken_back(t: Ad.Tk) -> Ad.Tk:
  match t:
    case Ad.Tk{c, s}:
      match c:
        case Ad.Ia{}:
          Ad.Tk{Ad.Ia{}, s}
        case Ad.Bg{}:
          match s:
            case Ad.Queued{}:
              Ad.Tk{Ad.Bg{}, Ad.Queued{}}
            case Ad.Granted{}:
              Ad.Tk{Ad.Bg{}, Ad.Queued{}}
            case Ad.Held{}:
              Ad.Tk{Ad.Bg{}, Ad.Preempted{}}
            case Ad.Preempted{}:
              Ad.Tk{Ad.Bg{}, Ad.Preempted{}}
            case Ad.Ended{}:
              Ad.Tk{Ad.Bg{}, Ad.Ended{}}

def adm_taken_back.all(ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> r:
      adm_taken_back(t) <> adm_taken_back.all(r)

def adm_yield(c: Ad.Cls, l: Ad.Lim, ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  match c:
    case Ad.Ia{}:
      match l:
        case Ad.Unl{}:
          ts
        case Ad.Cap{p}:
          adm_taken_back.all(ts)
    case Ad.Bg{}:
      ts

def adm_waiter(x: Ad.Sts) -> Bool:
  match x:
    case Ad.Queued{}:
      True{}
    case Ad.Granted{}:
      True{}
    case Ad.Held{}:
      False{}
    case Ad.Preempted{}:
      False{}
    case Ad.Ended{}:
      False{}

def adm_waiter.at(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{t}:
      match t:
        case Ad.Tk{c, x}:
          adm_waiter(x)

def adm_granted.at(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case Some{Ad.Tk{c, Ad.Granted{}}}:
      True{}
    case _:
      False{}

def adm_permit.at(m: Maybe<&2, Ad.Tk>) -> Bool:
  match m:
    case Some{Ad.Tk{c, Ad.Held{}}}:
      True{}
    case Some{Ad.Tk{c, Ad.Preempted{}}}:
      True{}
    case _:
      False{}

def adm_applies(+ts: List<&2, Ad.Tk>, o: Ad.Op) -> Bool:
  match o:
    case Ad.Admit{c}:
      True{}
    case Ad.Collect{k}:
      adm_granted.at(List.get(&2, Ad.Tk, ts, k))
    case Ad.Release{k}:
      adm_permit.at(List.get(&2, Ad.Tk, ts, k))
    case Ad.Depart{k}:
      adm_waiter.at(List.get(&2, Ad.Tk, ts, k))
    case Ad.Limit{l, q}:
      True{}

law admission_admit_appends:
  for +l: Ad.Lim
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  for +c: Ad.Cls
  exs x: Ad.Sts
  {(Ad.step(Ad.St{l, q, ts}, Ad.Admit{c}), adm_fresh(c, x)) == (Ad.St{l, q, List.append(&2, Ad.Tk, adm_yield(c, l, ts), [Ad.Tk{c, x}])}, True{}) : Ad.St & Bool}

law admission_queue_limit:
  for +l: Ad.Lim
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  {adm_ended(adm_last(adm_ts(Ad.step(Ad.St{l, q, ts}, Ad.Admit{Ad.Ia{}})))) == Bool.and(Bool.not(adm_took(adm_last(adm_ts(Ad.step(Ad.St{l, q, ts}, Ad.Admit{Ad.Ia{}}))))), Nat.is_le(q, ads_queued(Ad.Ia{}, ts))) : Bool}

law admission_interactive_free_slot:
  for +l: Ad.Lim
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  for w0: {ads_queued(Ad.Ia{}, ts) == 0n : Nat}
  for fr: {ads_room(l, ads_held(Ad.Ia{}, ts)) == True{} : Bool}
  {adm_took(adm_last(adm_ts(Ad.step(Ad.St{l, q, ts}, Ad.Admit{Ad.Ia{}})))) == True{} : Bool}

law admission_background_admit_idle:
  for +l: Ad.Lim
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  for took: {adm_took(adm_last(adm_ts(Ad.step(Ad.St{l, q, ts}, Ad.Admit{Ad.Bg{}})))) == True{} : Bool}
  {(ads_held(Ad.Ia{}, ts), ads_queued(Ad.Ia{}, ts)) == (0n, 0n) : Nat & Nat}

law admission_collect_takes_grant:
  for +l: Ad.Lim
  for +q: Nat
  for +pre: List<&2, Ad.Tk>
  for +c: Ad.Cls
  for +post: List<&2, Ad.Tk>
  {Ad.step(Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Granted{}} <> post)}, Ad.Collect{List.length(&2, Ad.Tk, pre)}) == Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Held{}} <> post)} : Ad.St}

law admission_release_grants:
  for +l: Ad.Lim
  for +q: Nat
  for +pre: List<&2, Ad.Tk>
  for +c: Ad.Cls
  for +post: List<&2, Ad.Tk>
  {Ad.step(Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Held{}} <> post)}, Ad.Release{List.length(&2, Ad.Tk, pre)}) == Ad.St{l, q, ads_grant(l, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Ended{}} <> post))} : Ad.St}

law admission_release_preempted:
  for +l: Ad.Lim
  for +q: Nat
  for +pre: List<&2, Ad.Tk>
  for +c: Ad.Cls
  for +post: List<&2, Ad.Tk>
  {Ad.step(Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Preempted{}} <> post)}, Ad.Release{List.length(&2, Ad.Tk, pre)}) == Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Ended{}} <> post)} : Ad.St}

law admission_leave_grants:
  for +l: Ad.Lim
  for +q: Nat
  for +pre: List<&2, Ad.Tk>
  for +c: Ad.Cls
  for +x: Ad.Sts
  for +post: List<&2, Ad.Tk>
  for w: {adm_waiter(x) == True{} : Bool}
  {Ad.step(Ad.St{l, q, List.append(&2, Ad.Tk, pre, Ad.Tk{c, x} <> post)}, Ad.Depart{List.length(&2, Ad.Tk, pre)}) == Ad.St{l, q, ads_grant(l, List.append(&2, Ad.Tk, pre, Ad.Tk{c, Ad.Ended{}} <> post))} : Ad.St}

law admission_limits_grant:
  for +l: Ad.Lim
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  for +l2: Ad.Lim
  for +q2: Nat
  {Ad.step(Ad.St{l, q, ts}, Ad.Limit{l2, q2}) == Ad.St{l2, q2, ads_grant(l2, ts)} : Ad.St}

law admission_inert_ops:
  for +s: Ad.St
  for +o: Ad.Op
  for no: {adm_applies(adm_ts(s), o) == False{} : Bool}
  {Ad.step(s, o) == s : Ad.St}

law admission_step_example:
  {Ad.step(Ad.St{Ad.Cap{0n}, 5n, [Ad.Tk{Ad.Ia{}, Ad.Held{}}, Ad.Tk{Ad.Ia{}, Ad.Queued{}}, Ad.Tk{Ad.Bg{}, Ad.Queued{}}]}, Ad.Release{0n}) == Ad.St{Ad.Cap{0n}, 5n, [Ad.Tk{Ad.Ia{}, Ad.Ended{}}, Ad.Tk{Ad.Ia{}, Ad.Granted{}}, Ad.Tk{Ad.Bg{}, Ad.Queued{}}]} : Ad.St} &
  {Ad.step(Ad.St{Ad.Cap{0n}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Queued{}}, Ad.Tk{Ad.Bg{}, Ad.Queued{}}]}, Ad.Limit{Ad.Unl{}, 5n}) == Ad.St{Ad.Unl{}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Granted{}}, Ad.Tk{Ad.Bg{}, Ad.Granted{}}]} : Ad.St} &
  {Ad.step(Ad.St{Ad.Cap{0n}, 1n, [Ad.Tk{Ad.Ia{}, Ad.Held{}}, Ad.Tk{Ad.Ia{}, Ad.Queued{}}]}, Ad.Admit{Ad.Ia{}}) == Ad.St{Ad.Cap{0n}, 1n, [Ad.Tk{Ad.Ia{}, Ad.Held{}}, Ad.Tk{Ad.Ia{}, Ad.Queued{}}, Ad.Tk{Ad.Ia{}, Ad.Ended{}}]} : Ad.St} &
  {Ad.step(Ad.St{Ad.Cap{1n}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Held{}}, Ad.Tk{Ad.Bg{}, Ad.Granted{}}]}, Ad.Admit{Ad.Ia{}}) == Ad.St{Ad.Cap{1n}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Preempted{}}, Ad.Tk{Ad.Bg{}, Ad.Queued{}}, Ad.Tk{Ad.Ia{}, Ad.Held{}}]} : Ad.St} &
  {Ad.step(Ad.St{Ad.Unl{}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Held{}}, Ad.Tk{Ad.Bg{}, Ad.Granted{}}]}, Ad.Admit{Ad.Ia{}}) == Ad.St{Ad.Unl{}, 5n, [Ad.Tk{Ad.Bg{}, Ad.Held{}}, Ad.Tk{Ad.Bg{}, Ad.Granted{}}, Ad.Tk{Ad.Ia{}, Ad.Held{}}]} : Ad.St}

law admission_preempts:
  for +p: Nat
  for +q: Nat
  for +ts: List<&2, Ad.Tk>
  {ads_held(Ad.Bg{}, adm_ts(Ad.step(Ad.St{Ad.Cap{p}, q, ts}, Ad.Admit{Ad.Ia{}}))) == 0n : Nat}

law admission_unlimited_keeps_background:
  for q: Nat
  for +ts: List<&2, Ad.Tk>
  for +k: Nat
  for live: {Maybe.is_some(&2, Ad.Tk, List.get(&2, Ad.Tk, ts, k)) == True{} : Bool}
  {List.get(&2, Ad.Tk, adm_ts(Ad.step(Ad.St{Ad.Unl{}, q, ts}, Ad.Admit{Ad.Ia{}})), k) == List.get(&2, Ad.Tk, ts, k) : Maybe<&2, Ad.Tk>}

law admission_capacity:
  for +s: Ad.St
  for +o: Ad.Op
  {Bool.or(adm_within(adm_lim(Ad.step(s, o)), ads_busy(adm_ts(Ad.step(s, o)))), Nat.is_le(Nat.add(ads_busy(adm_ts(Ad.step(s, o))), adm_freed(s, o)), ads_busy(adm_ts(s)))) == True{} : Bool}

law admission_no_lost_wakeup:
  for +l: Ad.Lim
  for +q: Nat
  for +os: List<&2, Ad.Op>
  {adm_grantable(adm_run(os, Ad.St{l, q, Nil{}})) == False{} : Bool}

law admission_background_yields:
  for +l: Ad.Lim
  for +q: Nat
  for +os: List<&2, Ad.Op>
  {adm_calm(adm_ts(adm_run(os, Ad.St{l, q, Nil{}}))) == True{} : Bool}

law admission_fifo:
  for +l: Ad.Lim
  for +q: Nat
  for +os: List<&2, Ad.Op>
  {adm_fifo_both(adm_ts(adm_run(os, Ad.St{l, q, Nil{}}))) == True{} : Bool}

law admission_interactive_step:
  for +s: Ad.St
  for +o: Ad.Op
  for +w: Nat
  for ws: {adm_waits_ia(adm_status(s, w)) == True{} : Bool}
  for wf: {adm_waits_ia(adm_status(Ad.step(s, o), w)) == True{} : Bool}
  {Nat.is_le(Nat.add(adm_frees(s, o), adm_ahead(Ad.step(s, o), w)), adm_ahead(s, w)) == True{} : Bool}

law admission_interactive_bound:
  for +l: Ad.Lim
  for +q: Nat
  for +pre: List<&2, Ad.Op>
  for +os: List<&2, Ad.Op>
  for +w: Nat
  for waits: {adm_waits_thru(os, adm_run(pre, Ad.St{l, q, Nil{}}), w) == True{} : Bool}
  {Nat.is_le(1n+adm_frees_run(os, adm_run(pre, Ad.St{l, q, Nil{}})), adm_ahead(adm_run(pre, Ad.St{l, q, Nil{}}), w)) == True{} : Bool}

law admission_ended_stays_ended:
  for +s: Ad.St
  for +o: Ad.Op
  for +k: Nat
  for e: {adm_ended(adm_status(s, k)) == True{} : Bool}
  {adm_ended(adm_status(Ad.step(s, o), k)) == True{} : Bool}

law admission_every_ticket_ends:
  for +s: Ad.St
  for +k: Nat
  for live: {Maybe.is_some(&2, Ad.Tk, adm_status(s, k)) == True{} : Bool}
  {adm_ended(adm_status(Ad.step(s, adm_finish(adm_status(s, k), k)), k)) == True{} : Bool}

def adl_keep(s: Ad.Sts, k: Nat, c: Ad.Cls, rest: List<&2, Ad.Lv>) -> List<&2, Ad.Lv>:
  match s:
    case Ad.Queued{}:
      Ad.Lv{k, c, Ad.Queued{}} <> rest
    case Ad.Granted{}:
      Ad.Lv{k, c, Ad.Granted{}} <> rest
    case Ad.Held{}:
      Ad.Lv{k, c, Ad.Held{}} <> rest
    case Ad.Preempted{}:
      Ad.Lv{k, c, Ad.Preempted{}} <> rest
    case Ad.Ended{}:
      rest

def adl_lives(ts: List<&2, Ad.Tk>, +k: Nat) -> List<&2, Ad.Lv>:
  match ts:
    case Nil{}:
      Nil{}
    case Ad.Tk{c, s} <> r:
      adl_keep(s, k, c, adl_lives(r, 1n+k))

def adl_live(s: Ad.St) -> Ad.Live:
  match s:
    case Ad.St{l, q, +ts}:
      Ad.Live{l, q, adl_lives(ts, 0n), List.length(&2, Ad.Tk, ts)}

def adl_run(os: List<&2, Ad.Op>, x: Ad.Live) -> Ad.Live:
  match os:
    case Nil{}:
      x
    case o <> r:
      adl_run(r, Ad.Live.step(x, o))

law admission_live_step:
  for +s: Ad.St
  for +o: Ad.Op
  {Ad.Live.step(adl_live(s), o) == adl_live(Ad.step(s, o)) : Ad.Live}

law admission_live_run:
  for +os: List<&2, Ad.Op>
  for +s: Ad.St
  {adl_run(os, adl_live(s)) == adl_live(adm_run(os, s)) : Ad.Live}

law admission_live_example:
  {adl_run([Ad.Admit{Ad.Ia{}}, Ad.Admit{Ad.Ia{}}, Ad.Release{0n}], Ad.Live{Ad.Cap{0n}, 1n, Nil{}, 0n}) == Ad.Live{Ad.Cap{0n}, 1n, [Ad.Lv{1n, Ad.Ia{}, Ad.Granted{}}], 2n} : Ad.Live}

def ads_bg_status(free: Bool) -> Ad.Sts:
  match free:
    case True{}:
      Ad.Held{}
    case False{}:
      Ad.Queued{}

def ads_admit_bg(+l: Ad.Lim, +ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  List.append(&2, Ad.Tk, ts, [Ad.Tk{Ad.Bg{}, ads_bg_status(Bool.and(Nat.is_eq(ads_held(Ad.Ia{}, ts), 0n), Bool.and(Nat.is_eq(ads_queued(Ad.Ia{}, ts), 0n), Bool.and(Nat.is_eq(ads_queued(Ad.Bg{}, ts), 0n), ads_room(l, ads_busy(ts))))))}])

def ads_ia_status(free: Bool, full: Bool) -> Ad.Sts:
  match free:
    case True{}:
      Ad.Held{}
    case False{}:
      match full:
        case True{}:
          Ad.Ended{}
        case False{}:
          Ad.Queued{}

def ads_preempt1(t: Ad.Tk) -> Ad.Tk:
  match t:
    case Ad.Tk{c, s}:
      match c:
        case Ad.Ia{}:
          Ad.Tk{Ad.Ia{}, s}
        case Ad.Bg{}:
          match s:
            case Ad.Queued{}:
              Ad.Tk{Ad.Bg{}, Ad.Queued{}}
            case Ad.Granted{}:
              Ad.Tk{Ad.Bg{}, Ad.Queued{}}
            case Ad.Held{}:
              Ad.Tk{Ad.Bg{}, Ad.Preempted{}}
            case Ad.Preempted{}:
              Ad.Tk{Ad.Bg{}, Ad.Preempted{}}
            case Ad.Ended{}:
              Ad.Tk{Ad.Bg{}, Ad.Ended{}}

def ads_preempt(ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case h <> r:
      ads_preempt1(h) <> ads_preempt(r)

def ads_yield(l: Ad.Lim, ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  match l:
    case Ad.Unl{}:
      ts
    case Ad.Cap{p}:
      ads_preempt(ts)

def ads_admit_ia(+l: Ad.Lim, +q: Nat, +ts: List<&2, Ad.Tk>) -> List<&2, Ad.Tk>:
  +wi = ads_queued(Ad.Ia{}, ts)
  List.append(&2, Ad.Tk, ads_yield(l, ts), [Ad.Tk{Ad.Ia{}, ads_ia_status(Bool.and(Nat.is_eq(wi, 0n), ads_room(l, ads_held(Ad.Ia{}, ts))), Nat.is_le(q, wi))}])

def ads_set(ts: List<&2, Ad.Tk>, k: Nat, x: Ad.Sts) -> List<&2, Ad.Tk>:
  match ts:
    case Nil{}:
      Nil{}
    case Ad.Tk{c, s} <> r:
      match k:
        case 0n:
          Ad.Tk{c, x} <> r
        case 1n+j:
          Ad.Tk{c, s} <> ads_set(r, j, x)

def ads_collect(m: Maybe<&2, Ad.Tk>, l: Ad.Lim, q: Nat, ts: List<&2, Ad.Tk>, k: Nat) -> Ad.St:
  match m:
    case Some{Ad.Tk{c, Ad.Granted{}}}:
      Ad.St{l, q, ads_set(ts, k, Ad.Held{})}
    case _:
      Ad.St{l, q, ts}

def ads_leave(m: Maybe<&2, Ad.Tk>, +l: Ad.Lim, q: Nat, ts: List<&2, Ad.Tk>, k: Nat) -> Ad.St:
  match m:
    case Some{Ad.Tk{c, Ad.Queued{}}}:
      Ad.St{l, q, ads_grant(l, ads_set(ts, k, Ad.Ended{}))}
    case Some{Ad.Tk{c, Ad.Granted{}}}:
      Ad.St{l, q, ads_grant(l, ads_set(ts, k, Ad.Ended{}))}
    case _:
      Ad.St{l, q, ts}

def ads_release(m: Maybe<&2, Ad.Tk>, +l: Ad.Lim, q: Nat, ts: List<&2, Ad.Tk>, k: Nat) -> Ad.St:
  match m:
    case Some{Ad.Tk{c, Ad.Held{}}}:
      Ad.St{l, q, ads_grant(l, ads_set(ts, k, Ad.Ended{}))}
    case Some{Ad.Tk{c, Ad.Preempted{}}}:
      Ad.St{l, q, ads_set(ts, k, Ad.Ended{})}
    case _:
      Ad.St{l, q, ts}

def ads_step(s: Ad.St, o: Ad.Op) -> Ad.St:
  match s:
    case Ad.St{+l, +q, +ts}:
      match o:
        case Ad.Admit{c}:
          match c:
            case Ad.Ia{}:
              Ad.St{l, q, ads_admit_ia(l, q, ts)}
            case Ad.Bg{}:
              Ad.St{l, q, ads_admit_bg(l, ts)}
        case Ad.Collect{+k}:
          ads_collect(List.get(&2, Ad.Tk, ts, k), l, q, ts, k)
        case Ad.Release{+k}:
          ads_release(List.get(&2, Ad.Tk, ts, k), l, q, ts, k)
        case Ad.Depart{+k}:
          ads_leave(List.get(&2, Ad.Tk, ts, k), l, q, ts, k)
        case Ad.Limit{+l2, q2}:
          Ad.St{l2, q2, ads_grant(l2, ts)}

law admission_step_exact:
  for +s: Ad.St
  for +o: Ad.Op
  {Ad.step(s, o) == ads_step(s, o) : Ad.St}

def adw_lim_fits(l: Ad.Lim) -> Bool:
  match l:
    case Ad.Unl{}:
      True{}
    case Ad.Cap{p}:
      LawsBase.wire_fits(p)

def adw_op_fits(o: Ad.Op) -> Bool:
  match o:
    case Ad.Admit{c}:
      True{}
    case Ad.Collect{k}:
      LawsBase.wire_fits(k)
    case Ad.Release{k}:
      LawsBase.wire_fits(k)
    case Ad.Depart{k}:
      LawsBase.wire_fits(k)
    case Ad.Limit{l, q}:
      Bool.and(adw_lim_fits(l), LawsBase.wire_fits(q))

law adw_step_answers:
  for +x: Ad.Live
  for +o: Ad.Op
  for h: {adw_op_fits(o) == True{} : Bool}
  {FAd.step(FAd.Running{x}, FAd.put_op(o, "")) == (FAd.Running{Ad.Live.step(x, o)}, FAd.put_live(Ad.Live.step(x, o), "")) : FAd.St & String}

law adw_op_round_trip:
  for +o: Ad.Op
  for rest: String
  for h: {adw_op_fits(o) == True{} : Bool}
  {FAd.get_op(FAd.put_op(o, rest)) == Wr.Got{o, rest} : Wr.Dec<Ad.Op>}

law adw_cls_round_trip:
  for c: Ad.Cls
  for rest: String
  {FAd.get_cls(FAd.put_cls(c, rest)) == Wr.Got{c, rest} : Wr.Dec<Ad.Cls>}

law adw_lim_round_trip:
  for +l: Ad.Lim
  for rest: String
  for h: {adw_lim_fits(l) == True{} : Bool}
  {FAd.get_lim(FAd.put_lim(l, rest)) == Wr.Got{l, rest} : Wr.Dec<Ad.Lim>}
