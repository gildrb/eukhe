import Base
import ../../bend/auth_flight.bend as F
import ../../bend/ffi_auth_flight.bend as FA
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def af_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def af_what(fd: F.Fd) -> Nat:
  match fd:
    case F.LoadFresh{}:
      0n
    case F.LoadExpired{}:
      1n
    case F.LoadFailed{}:
      2n
    case F.CheckFresh{}:
      3n
    case F.CheckExpired{}:
      4n
    case F.FetchOk{}:
      5n
    case F.FetchFailed{}:
      6n
    case F.Stored{}:
      7n

def af_spell_ev(e: F.DEv, rest: String) -> String:
  match e:
    case F.Comes{p}:
      Wr.put_nat(0n, Wr.put_str(p, rest))
    case F.Found{k, fd}:
      Wr.put_nat(1n, Wr.put_nat(k, Wr.put_nat(af_what(fd), rest)))
    case F.Unwinds{k}:
      Wr.put_nat(2n, Wr.put_nat(k, rest))
    case F.Joiners{p}:
      Wr.put_nat(3n, Wr.put_str(p, rest))

def af_ev_fits(e: F.DEv) -> Bool:
  match e:
    case F.Comes{p}:
      LawsBase.wire_fits(String.length(p))
    case F.Found{k, fd}:
      LawsBase.wire_fits(k)
    case F.Unwinds{k}:
      LawsBase.wire_fits(k)
    case F.Joiners{p}:
      LawsBase.wire_fits(String.length(p))

def af_spell_act(a: F.Act, rest: String) -> String:
  match a:
    case F.DoLoad{}:
      Wr.put_nat(0n, rest)
    case F.DoCheck{}:
      Wr.put_nat(1n, rest)
    case F.DoFetch{}:
      Wr.put_nat(2n, rest)
    case F.DoStore{}:
      Wr.put_nat(3n, rest)
    case F.DoWait{}:
      Wr.put_nat(4n, rest)
    case F.DoDone{}:
      Wr.put_nat(5n, rest)
    case F.DoFail{e}:
      Wr.put_nat(6n, Wr.put_str(e, rest))

def af_spell_tos(xs: List<&2, F.To>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      match x:
        case F.To{k, a}:
          Wr.put_nat(k, af_spell_act(a, af_spell_tos(t, rest)))

def af_spell_out(o: F.DOut) -> String:
  match o:
    case F.Acts{+xs}:
      Wr.put_nat(List.length(&2, F.To, xs), af_spell_tos(xs, ""))
    case F.Joined{j}:
      match j:
        case None{}:
          Wr.put_nat(0n, "")
        case Some{n}:
          Wr.put_nat(1n, Wr.put_nat(n, ""))
    case F.Off{}:
      Wr.err("auth_flight: out of turn")

def af_leads(a: F.At) -> Bool:
  match a:
    case F.Loads{}:
      False{}
    case F.Checks{}:
      True{}
    case F.Fetches{}:
      True{}
    case F.Stores{}:
      True{}
    case F.Waits{}:
      False{}

def af_stage(a: F.At) -> Nat:
  match a:
    case F.Loads{}:
      0n
    case F.Checks{}:
      1n
    case F.Fetches{}:
      2n
    case F.Stores{}:
      3n
    case F.Waits{}:
      4n

def af_fd_stage(fd: F.Fd) -> Nat:
  match fd:
    case F.LoadFresh{}:
      0n
    case F.LoadExpired{}:
      0n
    case F.LoadFailed{}:
      0n
    case F.CheckFresh{}:
      1n
    case F.CheckExpired{}:
      1n
    case F.FetchOk{}:
      2n
    case F.FetchFailed{}:
      2n
    case F.Stored{}:
      3n

def af_takes(a: F.At, fd: F.Fd) -> Bool:
  Nat.is_eq(af_stage(a), af_fd_stage(fd))

def af_lands(a: F.At, fd: F.Fd) -> Bool:
  match a:
    case F.Loads{}:
      False{}
    case F.Checks{}:
      match fd:
        case F.LoadFresh{}:
          False{}
        case F.LoadExpired{}:
          False{}
        case F.LoadFailed{}:
          False{}
        case F.CheckFresh{}:
          True{}
        case F.CheckExpired{}:
          False{}
        case F.FetchOk{}:
          False{}
        case F.FetchFailed{}:
          False{}
        case F.Stored{}:
          False{}
    case F.Fetches{}:
      match fd:
        case F.LoadFresh{}:
          False{}
        case F.LoadExpired{}:
          False{}
        case F.LoadFailed{}:
          False{}
        case F.CheckFresh{}:
          False{}
        case F.CheckExpired{}:
          False{}
        case F.FetchOk{}:
          False{}
        case F.FetchFailed{}:
          True{}
        case F.Stored{}:
          False{}
    case F.Stores{}:
      match fd:
        case F.LoadFresh{}:
          False{}
        case F.LoadExpired{}:
          False{}
        case F.LoadFailed{}:
          False{}
        case F.CheckFresh{}:
          False{}
        case F.CheckExpired{}:
          False{}
        case F.FetchOk{}:
          False{}
        case F.FetchFailed{}:
          False{}
        case F.Stored{}:
          True{}
    case F.Waits{}:
      False{}

def af_find.pick(hit: Bool, x: F.Cl, r: Maybe<&2, F.Cl>) -> Maybe<&2, F.Cl>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      r

def af_find(+k: Nat, cs: List<&2, F.Cl>) -> Maybe<&2, F.Cl>:
  match cs:
    case Nil{}:
      None{}
    case x <> t:
      match x:
        case F.Cl{+j, +p, +a}:
          af_find.pick(Nat.is_eq(j, k), F.Cl{j, p, a}, af_find(k, t))

def af_waits(+p: String, x: F.Cl) -> Bool:
  match x:
    case F.Cl{j, q, a}:
      match a:
        case F.Loads{}:
          False{}
        case F.Checks{}:
          False{}
        case F.Fetches{}:
          False{}
        case F.Stores{}:
          False{}
        case F.Waits{}:
          String.eq(q, p)

def af_lead(+p: String, x: F.Cl) -> Bool:
  match x:
    case F.Cl{j, q, a}:
      Bool.and(af_leads(a), String.eq(q, p))

def af_inflight(+p: String, cs: List<&2, F.Cl>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case +x <> t:
      Bool.or(af_lead(p, x), af_inflight(p, t))

def af_gone(p: String) -> String:
  String.append("the token refresh of ", String.append(p, " ended without an outcome"))

def af_step_of(r: F.DRes) -> FA.St & String:
  match r:
    case F.DRes{d, o}:
      (FA.Open{d}, af_spell_out(o))

def af_leg_act(l: F.Leg) -> F.Act:
  match l:
    case F.Load{}:
      F.DoLoad{}
    case F.Board{}:
      F.DoLoad{}
    case F.Check{f}:
      F.DoCheck{}
    case F.Fetch{f}:
      F.DoFetch{}
    case F.Store{f, c}:
      F.DoStore{}
    case F.Land{f, o}:
      F.DoDone{}
    case F.Waiting{f}:
      F.DoWait{}
    case F.Served{v, o}:
      F.DoDone{}

def af_model_fd(fd: F.Fd, fl: Bool, +c: Nat, +f: Nat, +w: F.W) -> F.Act:
  match fd:
    case F.LoadFresh{}:
      af_leg_act(F.Adv.l(F.adv.load(F.Sto{c, True{}}, w)))
    case F.LoadExpired{}:
      af_leg_act(F.Adv.l(F.adv.board(F.W{F.Sto{c, False{}}, fl, F.W.landed(w), F.W.n(w)})))
    case F.LoadFailed{}:
      F.DoDone{}
    case F.CheckFresh{}:
      af_leg_act(F.Adv.l(F.adv.check(f, F.Sto{c, True{}}, w)))
    case F.CheckExpired{}:
      af_leg_act(F.Adv.l(F.adv.check(f, F.Sto{c, False{}}, w)))
    case F.FetchOk{}:
      af_leg_act(F.Adv.l(F.adv.fetch(f, w, True{})))
    case F.FetchFailed{}:
      af_leg_act(F.Adv.l(F.adv.fetch(f, w, False{})))
    case F.Stored{}:
      af_leg_act(F.Adv.l(F.adv.store(f, c, w)))

def af_cs(d: F.Desk) -> List<&2, F.Cl>:
  match d:
    case F.Desk{cs, n}:
      cs

def af_reply(r: FA.St & String) -> String:
  match r:
    case (st, out):
      out

def af_state(r: FA.St & String) -> FA.St:
  match r:
    case (st, out):
      st

def af_feed(ins: List<&2, String>, r: FA.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> af_feed(t, FA.step(st, i))

law flight_open_empty:
  {FA.open("") == (FA.Open{F.Desk{Nil{}, 0n}}, "") : FA.St & String}

law flight_open_refuses:
  for +s: String
  for ne: {String.is_empty(s) == False{} : Bool}
  for +e: String
  {FA.open(s) == (FA.Shut{}, SCon{'E', SCon{' ', "auth_flight: malformed open"}}) : FA.St & String} & {FA.step(FA.Shut{}, e) == (FA.Shut{}, SCon{'E', SCon{' ', "auth_flight: the open was refused"}}) : FA.St & String}

law flight_step_answers:
  for +d: F.Desk
  for +e: F.DEv
  for fits: {af_ev_fits(e) == True{} : Bool}
  {FA.step(FA.Open{d}, af_spell_ev(e, "")) == af_step_of(F.desk.step(d, e)) : FA.St & String}

law flight_step_reads_only_events:
  for +d: F.Desk
  for +s: String
  for other: {String.eq(af_reply(FA.step(FA.Open{d}, s)), Wr.err("auth_flight: malformed event")) == False{} : Bool}
  exs e: F.DEv
  {(s, (af_ev_fits(e), FA.step(FA.Open{d}, s))) == (af_spell_ev(e, ""), (True{}, af_step_of(F.desk.step(d, e)))) : String & (Bool & (FA.St & String))}

law flight_step_left_over:
  for +d: F.Desk
  for +e: F.DEv
  for fits: {af_ev_fits(e) == True{} : Bool}
  for +c: Char
  for +t: String
  {FA.step(FA.Open{d}, af_spell_ev(e, SCon{c, t})) == (FA.Open{d}, Wr.err("auth_flight: malformed event")) : FA.St & String}

law flight_step_refused_keeps:
  for +d: F.Desk
  for +s: String
  for err: {LawsBase.wire_opens_err(af_reply(FA.step(FA.Open{d}, s))) == True{} : Bool}
  {af_state(FA.step(FA.Open{d}, s)) == FA.Open{d} : FA.St}

law flight_step_unknown_tag:
  for +d: F.Desk
  for +n: Nat
  for +rest: String
  for +k: Nat
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  {FA.step(FA.Open{d}, Wr.put_nat(4n+n, rest)) == (FA.Open{d}, SCon{'E', SCon{' ', "auth_flight: malformed event"}}) : FA.St & String} & {FA.step(FA.Open{d}, Wr.put_nat(1n, Wr.put_nat(k, Wr.put_nat(8n+n, rest)))) == (FA.Open{d}, SCon{'E', SCon{' ', "auth_flight: malformed event"}}) : FA.St & String}

law flight_step_is_model:
  for +cs: List<&2, F.Cl>
  for +n: Nat
  for +k: Nat
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  for +j: Nat
  for +p: String
  for +a: F.At
  for at: {af_find(k, cs) == Some{F.Cl{j, p, a}} : Maybe<&2, F.Cl>}
  for +fd: F.Fd
  for +c: Nat
  for +f: Nat
  for +w: F.W
  for takes: {af_takes(a, fd) == True{} : Bool}
  exs rest: List<&2, F.To>
  {af_reply(FA.step(FA.Open{F.Desk{cs, n}}, af_spell_ev(F.Found{k, fd}, ""))) == af_spell_out(F.Acts{F.To{k, af_model_fd(fd, af_inflight(p, cs), c, f, w)} <> rest}) : String}

law flight_step_example:
  {af_feed(["0,1,x", "1,0,1,", "0,1,x", "1,1,1,", "3,1,x", "1,0,3,", "1,1,4,", "2,9,"], FA.open("")) == ["", "1,0,0,", "1,0,1,", "1,1,0,", "1,1,4,", "1,1,", "2,0,5,1,5,", "E auth_flight: out of turn", "E auth_flight: out of turn"] : List<&2, String>} &
  {af_feed(["0,1,y", "1,0,1,", "0,1,y", "1,1,1,", "2,0,", "0,1,y", "1,2,7,", "4,", "1,2,8,", "2,2,x"], FA.open("")) == ["", "1,0,0,", "1,0,1,", "1,1,0,", "1,1,4,", "1,1,6,47,the token refresh of y ended without an outcome", "1,2,0,", "E auth_flight: out of turn", "E auth_flight: malformed event", "E auth_flight: malformed event", "E auth_flight: malformed event"] : List<&2, String>} &
  {[af_ev_fits(F.Found{1n, F.Stored{}}), af_takes(F.Loads{}, F.LoadFresh{}), af_lands(F.Checks{}, F.CheckFresh{})] == [True{}, True{}, True{}] : List<&2, Bool>}

def af_set.pick(hit: Bool, x: F.Cl, +a: F.At, t: List<&2, F.Cl>, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      match x:
        case F.Cl{j, p, o}:
          F.Cl{j, p, a} <> t
    case False{}:
      x <> r

def af_set(+k: Nat, +a: F.At, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case x <> +t:
      match x:
        case F.Cl{+j, +p, +o}:
          af_set.pick(Nat.is_eq(j, k), F.Cl{j, p, o}, a, t, af_set(k, a, t))

def af_board(fl: Bool, +k: Nat, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  match fl:
    case True{}:
      F.DRes{F.Desk{af_set(k, F.Waits{}, cs), n}, F.Acts{[F.To{k, F.DoWait{}}]}}
    case False{}:
      F.DRes{F.Desk{af_set(k, F.Checks{}, cs), n}, F.Acts{[F.To{k, F.DoCheck{}}]}}

def af_cut.pick(hit: Bool, x: F.Cl, t: List<&2, F.Cl>, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      t
    case False{}:
      x <> r

def af_cut(+k: Nat, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case x <> +t:
      match x:
        case F.Cl{+j, +p, +o}:
          af_cut.pick(Nat.is_eq(j, k), F.Cl{j, p, o}, t, af_cut(k, t))

def af_unwait.pick(hit: Bool, x: F.Cl, r: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match hit:
    case True{}:
      r
    case False{}:
      x <> r

def af_unwait(+p: String, cs: List<&2, F.Cl>) -> List<&2, F.Cl>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_unwait.pick(af_waits(p, x), x, af_unwait(p, t))

def af_wake.pick(hit: Bool, x: F.Cl, +a: F.Act, r: List<&2, F.To>) -> List<&2, F.To>:
  match hit:
    case True{}:
      match x:
        case F.Cl{j, q, o}:
          F.To{j, a} <> r
    case False{}:
      r

def af_wake(+p: String, +a: F.Act, cs: List<&2, F.Cl>) -> List<&2, F.To>:
  match cs:
    case Nil{}:
      Nil{}
    case +x <> t:
      af_wake.pick(af_waits(p, x), x, a, af_wake(p, a, t))

def af_land(+k: Nat, +p: String, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  +rest = af_cut(k, cs)
  F.DRes{F.Desk{af_unwait(p, rest), n}, F.Acts{F.To{k, F.DoDone{}} <> af_wake(p, F.DoDone{}, rest)}}

def af_found(fd: F.Fd, +k: Nat, +p: String, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match fd:
    case F.LoadFresh{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{[F.To{k, F.DoDone{}}]}}
    case F.LoadExpired{}:
      af_board(af_inflight(p, cs), k, cs, n)
    case F.LoadFailed{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{[F.To{k, F.DoDone{}}]}}
    case F.CheckFresh{}:
      af_land(k, p, cs, n)
    case F.CheckExpired{}:
      F.DRes{F.Desk{af_set(k, F.Fetches{}, cs), n}, F.Acts{[F.To{k, F.DoFetch{}}]}}
    case F.FetchOk{}:
      F.DRes{F.Desk{af_set(k, F.Stores{}, cs), n}, F.Acts{[F.To{k, F.DoStore{}}]}}
    case F.FetchFailed{}:
      af_land(k, p, cs, n)
    case F.Stored{}:
      af_land(k, p, cs, n)

def af_found_fit(fit: Bool, fd: F.Fd, +k: Nat, +p: String, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match fit:
    case True{}:
      af_found(fd, k, p, cs, n)
    case False{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}

def af_found_at(m: Maybe<&2, F.Cl>, +fd: F.Fd, +k: Nat, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match m:
    case None{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}
    case Some{x}:
      match x:
        case F.Cl{j, p, a}:
          af_found_fit(af_takes(a, fd), fd, k, p, cs, n)

def af_joined(+p: String, cs: List<&2, F.Cl>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case +x <> t:
      Nat.add(af_bit(af_waits(p, x)), af_joined(p, t))

def af_joiners(fl: Bool, +p: String, cs: List<&2, F.Cl>) -> Maybe<&2, Nat>:
  match fl:
    case True{}:
      Some{af_joined(p, cs)}
    case False{}:
      None{}

def af_unwind_lead(lead: Bool, +k: Nat, +p: String, cs: List<&2, F.Cl>, n: Nat) -> F.DRes:
  match lead:
    case True{}:
      +rest = af_cut(k, cs)
      F.DRes{F.Desk{af_unwait(p, rest), n}, F.Acts{af_wake(p, F.DoFail{af_gone(p)}, rest)}}
    case False{}:
      F.DRes{F.Desk{af_cut(k, cs), n}, F.Acts{Nil{}}}

def af_unwind_at(m: Maybe<&2, F.Cl>, +k: Nat, +cs: List<&2, F.Cl>, +n: Nat) -> F.DRes:
  match m:
    case None{}:
      F.DRes{F.Desk{cs, n}, F.Off{}}
    case Some{x}:
      match x:
        case F.Cl{j, p, a}:
          af_unwind_lead(af_leads(a), k, p, cs, n)

def af_desk(d: F.Desk, e: F.DEv) -> F.DRes:
  match d:
    case F.Desk{+cs, +n}:
      match e:
        case F.Comes{p}:
          F.DRes{F.Desk{F.Cl{n, p, F.Loads{}} <> cs, 1n+n}, F.Acts{[F.To{n, F.DoLoad{}}]}}
        case F.Found{+k, fd}:
          af_found_at(af_find(k, cs), fd, k, cs, n)
        case F.Unwinds{+k}:
          af_unwind_at(af_find(k, cs), k, cs, n)
        case F.Joiners{+p}:
          F.DRes{F.Desk{cs, n}, F.Joined{af_joiners(af_inflight(p, cs), p, cs)}}

law flight_desk_is_entry:
  for +d: F.Desk
  for +e: F.DEv
  {F.desk.step(d, e) == af_desk(d, e) : F.DRes}

def af_read_ev.what(k: Nat, t: Nat, s: String) -> Wr.Dec<F.DEv>:
  match t:
    case 0n:
      Wr.Got{F.Found{k, F.LoadFresh{}}, s}
    case 1n:
      Wr.Got{F.Found{k, F.LoadExpired{}}, s}
    case 2n:
      Wr.Got{F.Found{k, F.LoadFailed{}}, s}
    case 3n:
      Wr.Got{F.Found{k, F.CheckFresh{}}, s}
    case 4n:
      Wr.Got{F.Found{k, F.CheckExpired{}}, s}
    case 5n:
      Wr.Got{F.Found{k, F.FetchOk{}}, s}
    case 6n:
      Wr.Got{F.Found{k, F.FetchFailed{}}, s}
    case 7n:
      Wr.Got{F.Found{k, F.Stored{}}, s}
    case 8n+q:
      Wr.Bad{}

def af_read_ev.found(k: Nat, r: Wr.Dec<Nat>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{t, s}:
      af_read_ev.what(k, t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def af_read_ev.caller(r: Wr.Dec<Nat>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{k, s}:
      af_read_ev.found(k, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def af_read_ev.comes(r: Wr.Dec<String>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{p, s}:
      Wr.Got{F.Comes{p}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def af_read_ev.joiners(r: Wr.Dec<String>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{p, s}:
      Wr.Got{F.Joiners{p}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def af_read_ev.unwind(r: Wr.Dec<Nat>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{k, s}:
      Wr.Got{F.Unwinds{k}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def af_read_ev.tag(t: Nat, s: String) -> Wr.Dec<F.DEv>:
  match t:
    case 0n:
      af_read_ev.comes(Wr.get_str(s))
    case 1n:
      af_read_ev.caller(Wr.get_nat(s))
    case 2n:
      af_read_ev.unwind(Wr.get_nat(s))
    case 3n:
      af_read_ev.joiners(Wr.get_str(s))
    case 4n+p:
      Wr.Bad{}

def af_read_ev.go(r: Wr.Dec<Nat>) -> Wr.Dec<F.DEv>:
  match r:
    case Wr.Got{t, s}:
      af_read_ev.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def af_whole(-A: Data, whole: Bool, x: A) -> Maybe<&2, A>:
  match whole:
    case True{}:
      Some{x}
    case False{}:
      None{}

def af_read_ev.whole(r: Wr.Dec<F.DEv>) -> Maybe<&2, F.DEv>:
  match r:
    case Wr.Got{e, s}:
      af_whole(F.DEv, Wr.end(s), e)
    case Wr.Bad{}:
      None{}

def af_read_ev(s: String) -> Maybe<&2, F.DEv>:
  af_read_ev.whole(af_read_ev.go(Wr.get_nat(s)))

law flight_step_reads:
  for +d: F.Desk
  for +s: String
  for +e: F.DEv
  for got: {af_read_ev(s) == Some{e} : Maybe<&2, F.DEv>}
  {FA.step(FA.Open{d}, s) == af_step_of(af_desk(d, e)) : FA.St & String}

def af_spell_ev_orig(e: F.DEv) -> String:
  match e:
    case F.Comes{p}:
      Wr.put_nat(0n, Wr.put_str(p, ""))
    case F.Found{k, fd}:
      Wr.put_nat(1n, Wr.put_nat(k, Wr.put_nat(af_what(fd), "")))
    case F.Unwinds{k}:
      Wr.put_nat(2n, Wr.put_nat(k, ""))
    case F.Joiners{p}:
      Wr.put_nat(3n, Wr.put_str(p, ""))

law flight_step_answers_orig:
  for +d: F.Desk
  for +e: F.DEv
  for fits: {af_ev_fits(e) == True{} : Bool}
  {FA.step(FA.Open{d}, af_spell_ev_orig(e)) == af_step_of(af_desk(d, e)) : FA.St & String}
