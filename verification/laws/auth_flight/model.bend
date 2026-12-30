import Base
import ../../bend/auth_flight.bend as F

def am_go(evs: List<&2, F.Ev>, s: F.St) -> F.St:
  match evs:
    case Nil{}:
      s
    case e <> rest:
      am_go(rest, F.step(s, e))

def am_run(evs: List<&2, F.Ev>) -> F.St:
  am_go(evs, F.St{F.W{F.Sto{0n, False{}}, False{}, Nil{}, 0n}, Nil{}})

def am_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def af_is_fetch(l: F.Leg) -> Nat:
  match l:
    case F.Load{}:
      0n
    case F.Board{}:
      0n
    case F.Check{f}:
      0n
    case F.Fetch{f}:
      1n
    case F.Store{f, c}:
      0n
    case F.Land{f, o}:
      0n
    case F.Waiting{f}:
      0n
    case F.Served{v, o}:
      0n

def af_fetching(cs: List<&2, F.Leg>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case l <> t:
      Nat.add(af_is_fetch(l), af_fetching(t))

def af_led(l: F.Leg) -> Maybe<&2, Nat>:
  match l:
    case F.Load{}:
      None{}
    case F.Board{}:
      None{}
    case F.Check{f}:
      Some{f}
    case F.Fetch{f}:
      Some{f}
    case F.Store{f, c}:
      Some{f}
    case F.Land{f, o}:
      Some{f}
    case F.Waiting{f}:
      None{}
    case F.Served{v, o}:
      None{}

def af_leads_bit(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{f}:
      1n

def af_leaders(cs: List<&2, F.Leg>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case l <> t:
      Nat.add(af_leads_bit(af_led(l)), af_leaders(t))

def af_on(+f: Nat, m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{g}:
      Nat.is_eq(g, f)

def af_all_on(+f: Nat, cs: List<&2, F.Leg>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case l <> t:
      Bool.and(af_on(f, af_led(l)), af_all_on(f, t))

def af_late(+s: F.St, ok: Bool) -> Maybe<&2, F.Leg>:
  +k = List.length(&2, F.Leg, F.St.cs(s))
  List.get(&2, F.Leg, F.St.cs(F.step(F.step(s, F.Arrive{}), F.Step{k, ok})), k)

def af_rank(l: F.Leg) -> Nat:
  match l:
    case F.Load{}:
      6n
    case F.Board{}:
      5n
    case F.Check{f}:
      4n
    case F.Fetch{f}:
      3n
    case F.Store{f, c}:
      2n
    case F.Land{f, o}:
      1n
    case F.Waiting{f}:
      1n
    case F.Served{v, o}:
      0n

def af_mrank(m: Maybe<&2, F.Leg>) -> Nat:
  match m:
    case None{}:
      7n
    case Some{l}:
      af_rank(l)

def af_moves(l: F.Leg, +ld: List<&2, F.Out>) -> Bool:
  match l:
    case F.Load{}:
      True{}
    case F.Board{}:
      True{}
    case F.Check{f}:
      True{}
    case F.Fetch{f}:
      True{}
    case F.Store{f, c}:
      True{}
    case F.Land{f, o}:
      True{}
    case F.Waiting{f}:
      Maybe.is_some(&2, F.Out, List.get(&2, F.Out, ld, f))
    case F.Served{v, o}:
      False{}

law flight_one_fetch:
  for +evs: List<&2, F.Ev>
  {Nat.is_le(af_fetching(F.St.cs(am_run(evs))), 1n) == True{} : Bool}

law flight_one_flight:
  for +evs: List<&2, F.Ev>
  {af_leaders(F.St.cs(am_run(evs))) == am_bit(F.W.fl(F.St.w(am_run(evs)))) : Nat} & {af_all_on(List.length(&2, F.Out, F.W.landed(F.St.w(am_run(evs)))), F.St.cs(am_run(evs))) == True{} : Bool}

law flight_board_joins:
  for +evs: List<&2, F.Ev>
  for +j: Nat
  for +lj: F.Leg
  for +f: Nat
  for leads: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), j) == Some{lj} : Maybe<&2, F.Leg>}
  for flight: {af_led(lj) == Some{f} : Maybe<&2, Nat>}
  for +k: Nat
  for +ok: Bool
  for boards: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), k) == Some{F.Board{}} : Maybe<&2, F.Leg>}
  {List.get(&2, F.Leg, F.St.cs(F.step(am_run(evs), F.Step{k, ok})), k) == Some{F.Waiting{f}} : Maybe<&2, F.Leg>}

law flight_callers_get_its_outcome:
  for +evs: List<&2, F.Ev>
  for +k: Nat
  for +f: Nat
  for +o: F.Out
  for served: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), k) == Some{F.Served{Some{f}, o}} : Maybe<&2, F.Leg>}
  {List.get(&2, F.Out, F.W.landed(F.St.w(am_run(evs))), f) == Some{o} : Maybe<&2, F.Out>}

law flight_after_end_stored:
  for +evs: List<&2, F.Ev>
  for +k: Nat
  for +f: Nat
  for +c: Nat
  for lands: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), k) == Some{F.Land{f, F.Ok{c}}} : Maybe<&2, F.Leg>}
  for +ok: Bool
  {Nat.is_le(c, F.Sto.c(F.W.sto(F.St.w(F.step(am_run(evs), F.Step{k, ok}))))) == True{} : Bool}

law flight_after_end_served:
  for +evs: List<&2, F.Ev>
  for +k: Nat
  for +f: Nat
  for +c: Nat
  for lands: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), k) == Some{F.Land{f, F.Ok{c}}} : Maybe<&2, F.Leg>}
  for +ok: Bool
  for +ok2: Bool
  for +c2: Nat
  for fresh: {F.W.sto(F.St.w(F.step(am_run(evs), F.Step{k, ok}))) == F.Sto{c2, True{}} : F.Sto}
  {af_late(F.step(am_run(evs), F.Step{k, ok}), ok2) == Some{F.Served{None{}, F.Ok{c2}}} : Maybe<&2, F.Leg>} & {Nat.is_le(c, c2) == True{} : Bool}

law flight_waiter_led:
  for +evs: List<&2, F.Ev>
  for +k: Nat
  for +f: Nat
  for waits: {List.get(&2, F.Leg, F.St.cs(am_run(evs)), k) == Some{F.Waiting{f}} : Maybe<&2, F.Leg>}
  {Bool.or(Maybe.is_some(&2, F.Out, List.get(&2, F.Out, F.W.landed(F.St.w(am_run(evs))), f)), Bool.and(F.W.fl(F.St.w(am_run(evs))), Nat.is_eq(f, List.length(&2, F.Out, F.W.landed(F.St.w(am_run(evs))))))) == True{} : Bool}

law flight_step_progresses:
  for +s: F.St
  for +k: Nat
  for +ok: Bool
  for +l: F.Leg
  for at: {List.get(&2, F.Leg, F.St.cs(s), k) == Some{l} : Maybe<&2, F.Leg>}
  for moves: {af_moves(l, F.W.landed(F.St.w(s))) == True{} : Bool}
  {Nat.is_lt(af_mrank(List.get(&2, F.Leg, F.St.cs(F.step(s, F.Step{k, ok})), k)), af_rank(l)) == True{} : Bool}

law flight_landed_serves:
  for +s: F.St
  for +k: Nat
  for +f: Nat
  for +o: F.Out
  for +ok: Bool
  for waits: {List.get(&2, F.Leg, F.St.cs(s), k) == Some{F.Waiting{f}} : Maybe<&2, F.Leg>}
  for landed: {List.get(&2, F.Out, F.W.landed(F.St.w(s)), f) == Some{o} : Maybe<&2, F.Out>}
  {List.get(&2, F.Leg, F.St.cs(F.step(s, F.Step{k, ok})), k) == Some{F.Served{Some{f}, o}} : Maybe<&2, F.Leg>}

law flight_land_ends:
  for +s: F.St
  for +k: Nat
  for +f: Nat
  for +o: F.Out
  for +ok: Bool
  for lands: {List.get(&2, F.Leg, F.St.cs(s), k) == Some{F.Land{f, o}} : Maybe<&2, F.Leg>}
  {List.get(&2, F.Leg, F.St.cs(F.step(s, F.Step{k, ok})), k) == Some{F.Served{Some{f}, o}} : Maybe<&2, F.Leg>} & {F.W.fl(F.St.w(F.step(s, F.Step{k, ok}))) == False{} : Bool} & {F.W.landed(F.St.w(F.step(s, F.Step{k, ok}))) == List.append(&2, F.Out, F.W.landed(F.St.w(s)), [o]) : List<&2, F.Out>}

def am_board(fl: Bool, sto: F.Sto, +ld: List<&2, F.Out>, n: Nat) -> F.Adv:
  match fl:
    case True{}:
      F.Adv{F.Waiting{List.length(&2, F.Out, ld)}, F.W{sto, True{}, ld, n}}
    case False{}:
      F.Adv{F.Check{List.length(&2, F.Out, ld)}, F.W{sto, True{}, ld, n}}

def am_check(fresh: Bool, +f: Nat, +c: Nat, w: F.W) -> F.Adv:
  match fresh:
    case True{}:
      F.Adv{F.Land{f, F.Ok{c}}, w}
    case False{}:
      F.Adv{F.Fetch{f}, w}

def am_fetch(ok: Bool, +f: Nat, sto: F.Sto, fl: Bool, ld: List<&2, F.Out>, +n: Nat) -> F.Adv:
  match ok:
    case True{}:
      F.Adv{F.Store{f, 1n+n}, F.W{sto, fl, ld, 1n+n}}
    case False{}:
      F.Adv{F.Land{f, F.Err{1n+n}}, F.W{sto, fl, ld, 1n+n}}

def am_load(fresh: Bool, +c: Nat, w: F.W) -> F.Adv:
  match fresh:
    case True{}:
      F.Adv{F.Served{None{}, F.Ok{c}}, w}
    case False{}:
      F.Adv{F.Board{}, w}

def am_store(fresh: Bool, +f: Nat, +c: Nat, +p: Nat, fl: Bool, ld: List<&2, F.Out>, n: Nat) -> F.Adv:
  match fresh:
    case True{}:
      F.Adv{F.Land{f, F.Ok{p}}, F.W{F.Sto{p, True{}}, fl, ld, n}}
    case False{}:
      F.Adv{F.Land{f, F.Ok{c}}, F.W{F.Sto{c, True{}}, fl, ld, n}}

def am_wait(m: Maybe<&2, F.Out>, +f: Nat, w: F.W) -> F.Adv:
  match m:
    case None{}:
      F.Adv{F.Waiting{f}, w}
    case Some{o}:
      F.Adv{F.Served{Some{f}, o}, w}

def am_adv(l: F.Leg, ok: Bool, +c: Nat, +fresh: Bool, +fl: Bool, +ld: List<&2, F.Out>, +n: Nat) -> F.Adv:
  match l:
    case F.Load{}:
      am_load(fresh, c, F.W{F.Sto{c, fresh}, fl, ld, n})
    case F.Board{}:
      am_board(fl, F.Sto{c, fresh}, ld, n)
    case F.Check{f}:
      am_check(fresh, f, c, F.W{F.Sto{c, fresh}, fl, ld, n})
    case F.Fetch{f}:
      am_fetch(ok, f, F.Sto{c, fresh}, fl, ld, n)
    case F.Store{f, p}:
      am_store(fresh, f, p, c, fl, ld, n)
    case F.Land{f, +o}:
      F.Adv{F.Served{Some{f}, o}, F.W{F.Sto{c, fresh}, False{}, List.append(&2, F.Out, ld, [o]), n}}
    case F.Waiting{+f}:
      am_wait(List.get(&2, F.Out, ld, f), f, F.W{F.Sto{c, fresh}, fl, ld, n})
    case F.Served{v, o}:
      F.Adv{F.Served{v, o}, F.W{F.Sto{c, fresh}, fl, ld, n}}

def am_put(+k: Nat, a: F.Adv, +cs: List<&2, F.Leg>) -> F.St:
  match a:
    case F.Adv{l, w}:
      F.St{w, List.append(&2, F.Leg, List.take(&2, F.Leg, cs, k), l <> List.drop(&2, F.Leg, cs, 1n+k))}

def am_at(m: Maybe<&2, F.Leg>, +k: Nat, ok: Bool, +c: Nat, +fresh: Bool, +fl: Bool, +ld: List<&2, F.Out>, +n: Nat, +cs: List<&2, F.Leg>) -> F.St:
  match m:
    case None{}:
      F.St{F.W{F.Sto{c, fresh}, fl, ld, n}, cs}
    case Some{l}:
      am_put(k, am_adv(l, ok, c, fresh, fl, ld, n), cs)

def am_step(s: F.St, e: F.Ev) -> F.St:
  match s:
    case F.St{w, +cs}:
      match w:
        case F.W{sto, +fl, +ld, +n}:
          match sto:
            case F.Sto{+c, +fresh}:
              match e:
                case F.Arrive{}:
                  F.St{F.W{F.Sto{c, fresh}, fl, ld, n}, List.append(&2, F.Leg, cs, [F.Load{}])}
                case F.Step{+k, ok}:
                  am_at(List.get(&2, F.Leg, cs, k), k, ok, c, fresh, fl, ld, n, cs)
                case F.Peer{}:
                  F.St{F.W{F.Sto{1n+c, True{}}, fl, ld, n}, cs}
                case F.Expire{}:
                  F.St{F.W{F.Sto{c, False{}}, fl, ld, n}, cs}

law flight_step_exact:
  for +s: F.St
  for +e: F.Ev
  {F.step(s, e) == am_step(s, e) : F.St}

law flight_store_terms_exact:
  for +c: Nat
  for +f: Bool
  {F.Sto.fresh(F.Sto{c, f}) == f : Bool} & {F.Sto.c(F.Sto{c, f}) == c : Nat}

law flight_after_end_served_orig:
  for +evs: List<&2, F.Ev>
  for +k: Nat
  for +f: Nat
  for +c: Nat
  for lands: {List.get(&2, F.Leg, F.St.cs(F.run(evs)), k) == Some{F.Land{f, F.Ok{c}}} : Maybe<&2, F.Leg>}
  for +ok: Bool
  for +ok2: Bool
  for fresh: {F.Sto.fresh(F.W.sto(F.St.w(F.step(F.run(evs), F.Step{k, ok})))) == True{} : Bool}
  F.After(c, F.step(F.run(evs), F.Step{k, ok}), ok2)

law flight_new_example:
  {F.St.new() == F.St{F.W{F.Sto{0n, False{}}, False{}, Nil{}, 0n}, Nil{}} : F.St}
