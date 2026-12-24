import Base
import ../../../bend/loop.bend as Lp
import ../../../spec/loop/loop.bend as S

def lj.If(b: Bool, G: Type) -> Type:
  match b:
    case True{}:
      G
    case False{}:
      Unit

def lj.IfN(b: Bool, G: Type) -> Type:
  match b:
    case True{}:
      Unit
    case False{}:
      G

def lj.if_any(b: Bool, -G: Type, g: G) -> lj.If(b, G):
  match b:
    case True{}:
      g
    case False{}:
      Unit{}

def lj.if_not_self(a: Bool, -G: Type) -> lj.If(Bool.and(Bool.not(a), a), G):
  match a:
    case True{}:
      Unit{}
    case False{}:
      Unit{}

def lj.if_and_f(a: Bool, -G: Type) -> lj.If(Bool.and(a, False{}), G):
  match a:
    case True{}:
      Unit{}
    case False{}:
      Unit{}

def lj.if_and(a: Bool, -b: Bool, -G: Type, x: lj.If(b, lj.If(a, G))) -> lj.If(Bool.and(a, b), G):
  match a:
    case True{}:
      x
    case False{}:
      Unit{}

def lj.and2(-a: Bool, -b: Bool, ha: {a == True{} : Bool}, hb: {b == True{} : Bool}) -> {Bool.and(a, b) == True{} : Bool}:
  %Equal.sym(Bool, a, True{}, ha) : {Bool.and(_, b) == True{} : Bool}
  hb

def lj.not_t(-a: Bool, h: {a == False{} : Bool}) -> {Bool.not(a) == True{} : Bool}:
  %Equal.sym(Bool, a, False{}, h) : {Bool.not(_) == True{} : Bool}
  {==}

def lj.eq_refl(i: Nat) -> {True{} == Nat.is_eq(i, i) : Bool}:
  match i:
    case 0n:
      {==}
    case 1n+p:
      lj.eq_refl(p)

def lj.settled_own(i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -c: Lp.Cond, -b: String, -f: Nat, -x: Lp.Last, -o: Lp.Out, -bl: Bool, -now: Nat, -fu: Bool) -> {Lp.settled.mine(bl, o, i, l, d, c, b, f, x, now, fu) == Lp.step(Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}, Lp.Settled{i, o, bl, now, fu}) : Lp.St & Lp.Act}:
  %lj.eq_refl(i) : {Lp.settled.mine(bl, o, i, l, d, c, b, f, x, now, fu) == Lp.settled(_, Lp.Turn{}, i, l, d, c, b, f, x, o, bl, now, fu) : Lp.St & Lp.Act}
  {==}

def lj.judged_own(i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -c: Lp.Cond, -b: String, -f: Nat, -x: Lp.Last, -ev: Lp.Evid, -bl: Bool, -now: Nat, -fu: Bool) -> {Lp.judged.mine(bl, i, l, d, c, b, f, x, ev, now, fu) == Lp.step(Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Judged{i, ev, bl, now, fu}) : Lp.St & Lp.Act}:
  %lj.eq_refl(i) : {Lp.judged.mine(bl, i, l, d, c, b, f, x, ev, now, fu) == Lp.judged(_, Lp.Judging{}, i, l, d, c, b, f, x, ev, bl, now, fu) : Lp.St & Lp.Act}
  {==}

def lj.settled_judged(c: Lp.Cond, o: Lp.Out, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.has_cond(c), {(S.act(Lp.settled.mine(False{}, o, i, l, d, c, b, f, x, now, fu)), S.phase(S.state(Lp.settled.mine(False{}, o, i, l, d, c, b, f, x, now, fu)))) == (Lp.Judge{i}, Lp.Judging{}) : Lp.Act & Lp.Phase}):
  match c o:
    case Lp.NoCond{} _:
      Unit{}
    case Lp.Until{cmd} Lp.Ran{}:
      {==}
    case Lp.Until{cmd} Lp.Errored{}:
      {==}
    case Lp.While{cmd} Lp.Ran{}:
      {==}
    case Lp.While{cmd} Lp.Errored{}:
      {==}
    case Lp.Stated{u, t} Lp.Ran{}:
      {==}
    case Lp.Stated{u, t} Lp.Errored{}:
      {==}

def lj.confirmed_said(u: Bool, met: Bool, -t: String, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.shows_stop(Lp.Stated{u, t}, Lp.Ruled{met}), {Lp.judged.mine(False{}, i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Ruled{met}, now, fu) == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, Lp.Stated{u, t}, b, f, Lp.Check{i, Lp.Ruled{met}}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act}):
  match u met:
    case True{} True{}:
      {==}
    case True{} False{}:
      Unit{}
    case False{} True{}:
      Unit{}
    case False{} False{}:
      {==}

def lj.confirmed_w(bb: Bool, -cmd: String, -k: Nat, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(Bool.not(bb), {Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Confirmed{}), i, l, d, Lp.While{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu) == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, Lp.While{cmd}, b, f, Lp.Check{i, Lp.Exited{1n+k}}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act}):
  match bb:
    case True{}:
      Unit{}
    case False{}:
      {==}

def lj.confirmed(c: Lp.Cond, ev: Lp.Evid, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.shows_stop(c, ev), {Lp.judged.mine(False{}, i, l, d, c, b, f, x, ev, now, fu) == (Lp.St{Lp.Ended{Lp.Satisfied{}}, i, l, d, c, b, f, Lp.Check{i, ev}}, Lp.Report{Lp.Satisfied{}}) : Lp.St & Lp.Act}):
  match c ev:
    case Lp.NoCond{} _:
      Unit{}
    case Lp.Until{cmd} Lp.Exited{0n}:
      {==}
    case Lp.Until{cmd} Lp.Exited{1n+k}:
      Unit{}
    case Lp.Until{cmd} Lp.NoStatus{}:
      Unit{}
    case Lp.Until{cmd} Lp.TimedOut{}:
      Unit{}
    case Lp.Until{cmd} Lp.SpawnFailed{}:
      Unit{}
    case Lp.Until{cmd} Lp.Cancelled{}:
      Unit{}
    case Lp.Until{cmd} Lp.Ruled{met}:
      Unit{}
    case Lp.Until{cmd} Lp.Unruled{}:
      Unit{}
    case Lp.While{cmd} Lp.Exited{0n}:
      Unit{}
    case Lp.While{cmd} Lp.Exited{1n++k}:
      lj.confirmed_w(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case Lp.While{cmd} Lp.NoStatus{}:
      Unit{}
    case Lp.While{cmd} Lp.TimedOut{}:
      Unit{}
    case Lp.While{cmd} Lp.SpawnFailed{}:
      Unit{}
    case Lp.While{cmd} Lp.Cancelled{}:
      Unit{}
    case Lp.While{cmd} Lp.Ruled{met}:
      Unit{}
    case Lp.While{cmd} Lp.Unruled{}:
      Unit{}
    case Lp.Stated{u, t} Lp.Exited{code}:
      Unit{}
    case Lp.Stated{u, t} Lp.NoStatus{}:
      Unit{}
    case Lp.Stated{u, t} Lp.TimedOut{}:
      Unit{}
    case Lp.Stated{u, t} Lp.SpawnFailed{}:
      Unit{}
    case Lp.Stated{u, t} Lp.Cancelled{}:
      Unit{}
    case Lp.Stated{u, t} Lp.Unruled{}:
      Unit{}
    case Lp.Stated{u, t} Lp.Ruled{met}:
      lj.confirmed_said(u, met, t, i, l, d, b, f, x, now, fu)

def lj.broken_if(-c: Lp.Cond, -ev: Lp.Evid, hc: {S.has_cond(c) == True{} : Bool}, hd: {S.decides(ev) == True{} : Bool}, hs: {S.shows_stop(c, ev) == False{} : Bool}, hg: {S.shows_go(c, ev) == False{} : Bool}) -> {Bool.and(S.has_cond(c), Bool.and(S.decides(ev), Bool.and(Bool.not(S.shows_stop(c, ev)), Bool.not(S.shows_go(c, ev))))) == True{} : Bool}:
  lj.and2(S.has_cond(c), Bool.and(S.decides(ev), Bool.and(Bool.not(S.shows_stop(c, ev)), Bool.not(S.shows_go(c, ev)))), hc, lj.and2(S.decides(ev), Bool.and(Bool.not(S.shows_stop(c, ev)), Bool.not(S.shows_go(c, ev))), hd, lj.and2(Bool.not(S.shows_stop(c, ev)), Bool.not(S.shows_go(c, ev)), lj.not_t(S.shows_stop(c, ev), hs), lj.not_t(S.shows_go(c, ev), hg))))

def lj.broken_u(bb: Bool, -cmd: String, -k: Nat, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(Bool.not(Bool.not(bb)), {(S.act(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Refuted{}), i, l, d, Lp.Until{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)), S.phase(S.state(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Refuted{}), i, l, d, Lp.Until{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)))) == (Lp.Report{Lp.CheckBroke{}}, Lp.Ended{Lp.CheckBroke{}}) : Lp.Act & Lp.Phase}):
  match bb:
    case True{}:
      {==}
    case False{}:
      Unit{}

def lj.broken_w(bb: Bool, -cmd: String, -k: Nat, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(Bool.and(Bool.not(Bool.not(bb)), True{}), {(S.act(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Confirmed{}), i, l, d, Lp.While{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)), S.phase(S.state(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Confirmed{}), i, l, d, Lp.While{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)))) == (Lp.Report{Lp.CheckBroke{}}, Lp.Ended{Lp.CheckBroke{}}) : Lp.Act & Lp.Phase}):
  match bb:
    case True{}:
      {==}
    case False{}:
      Unit{}

def lj.broken_said(u: Bool, met: Bool, -t: String, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(Bool.and(S.has_cond(Lp.Stated{u, t}), Bool.and(S.decides(Lp.Ruled{met}), Bool.and(Bool.not(S.shows_stop(Lp.Stated{u, t}, Lp.Ruled{met})), Bool.not(S.shows_go(Lp.Stated{u, t}, Lp.Ruled{met}))))), {(S.act(Lp.judged.mine(False{}, i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Ruled{met}, now, fu)), S.phase(S.state(Lp.judged.mine(False{}, i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Ruled{met}, now, fu)))) == (Lp.Report{Lp.CheckBroke{}}, Lp.Ended{Lp.CheckBroke{}}) : Lp.Act & Lp.Phase}):
  match u met:
    case True{} True{}:
      Unit{}
    case True{} False{}:
      Unit{}
    case False{} True{}:
      Unit{}
    case False{} False{}:
      Unit{}

def lj.broken(c: Lp.Cond, ev: Lp.Evid, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(Bool.and(S.has_cond(c), Bool.and(S.decides(ev), Bool.and(Bool.not(S.shows_stop(c, ev)), Bool.not(S.shows_go(c, ev))))), {(S.act(Lp.judged.mine(False{}, i, l, d, c, b, f, x, ev, now, fu)), S.phase(S.state(Lp.judged.mine(False{}, i, l, d, c, b, f, x, ev, now, fu)))) == (Lp.Report{Lp.CheckBroke{}}, Lp.Ended{Lp.CheckBroke{}}) : Lp.Act & Lp.Phase}):
  match c ev:
    case Lp.NoCond{} _:
      Unit{}
    case Lp.Until{cmd} Lp.Exited{0n}:
      Unit{}
    case Lp.Until{cmd} Lp.Exited{1n++k}:
      lj.broken_u(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case Lp.Until{cmd} Lp.NoStatus{}:
      {==}
    case Lp.Until{cmd} Lp.TimedOut{}:
      {==}
    case Lp.Until{cmd} Lp.SpawnFailed{}:
      {==}
    case Lp.Until{cmd} Lp.Cancelled{}:
      Unit{}
    case Lp.Until{cmd} Lp.Ruled{met}:
      {==}
    case Lp.Until{cmd} Lp.Unruled{}:
      {==}
    case Lp.While{cmd} Lp.Exited{0n}:
      Unit{}
    case Lp.While{cmd} Lp.Exited{1n++k}:
      lj.broken_w(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case Lp.While{cmd} Lp.NoStatus{}:
      {==}
    case Lp.While{cmd} Lp.TimedOut{}:
      {==}
    case Lp.While{cmd} Lp.SpawnFailed{}:
      {==}
    case Lp.While{cmd} Lp.Cancelled{}:
      Unit{}
    case Lp.While{cmd} Lp.Ruled{met}:
      {==}
    case Lp.While{cmd} Lp.Unruled{}:
      {==}
    case Lp.Stated{u, t} Lp.Exited{code}:
      {==}
    case Lp.Stated{u, t} Lp.NoStatus{}:
      {==}
    case Lp.Stated{u, t} Lp.TimedOut{}:
      {==}
    case Lp.Stated{u, t} Lp.SpawnFailed{}:
      {==}
    case Lp.Stated{u, t} Lp.Cancelled{}:
      Unit{}
    case Lp.Stated{u, t} Lp.Unruled{}:
      {==}
    case Lp.Stated{u, t} Lp.Ruled{met}:
      lj.broken_said(u, met, t, i, l, d, b, f, x, now, fu)

def lj.cancelled(c: Lp.Cond, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.has_cond(c), {Lp.judged.mine(False{}, i, l, d, c, b, f, x, Lp.Cancelled{}, now, fu) == (Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}, Lp.Rest{}) : Lp.St & Lp.Act}):
  match c:
    case Lp.NoCond{}:
      Unit{}
    case Lp.Until{cmd}:
      {==}
    case Lp.While{cmd}:
      {==}
    case Lp.Stated{u, t}:
      {==}

def lj.halt_unsat(t: Bool, fu: Bool, sp: Bool, la: Bool, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -c: Lp.Cond, -b: String, -f: Nat, -x: Lp.Last, -G: Type) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.advance.on(Lp.halt.fails(t, fu, sp, la), i, l, d, c, b, f, x)))), G):
  match t fu sp la:
    case True{} _ _ _:
      Unit{}
    case False{} False{} _ _:
      Unit{}
    case False{} True{} True{} _:
      Unit{}
    case False{} True{} False{} True{}:
      Unit{}
    case False{} True{} False{} False{}:
      Unit{}

def lj.settled_sat(m: Bool, bl: Bool, o: Lp.Out, c: Lp.Cond, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.settled(m, Lp.Turn{}, i, l, d, c, b, f, x, o, bl, now, fu)))), {False{} == True{} : Bool}):
  match m bl o c:
    case False{} _ _ _:
      Unit{}
    case True{} True{} _ _:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.NoCond{}:
      lj.halt_unsat(Lp.tired(0n), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.NoCond{}, b, 0n, x, {False{} == True{} : Bool})
    case True{} False{} Lp.Ran{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.Stated{u, t}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.NoCond{}:
      lj.halt_unsat(Lp.tired(1n+f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.NoCond{}, b, 1n+f, x, {False{} == True{} : Bool})
    case True{} False{} Lp.Errored{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.Stated{u, t}:
      Unit{}

def lj.sat_u(bb: Bool, cmd: String, k: Nat, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Refuted{}), i, l, d, Lp.Until{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)))), {False{} == True{} : Bool}):
  match bb:
    case True{}:
      Unit{}
    case False{}:
      lj.halt_unsat(Lp.tired(f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.Until{cmd}, b, f, Lp.Check{i, Lp.Exited{1n+k}}, {False{} == True{} : Bool})

def lj.sat_w(bb: Bool, -cmd: String, -k: Nat, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Confirmed{}), i, l, d, Lp.While{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu)))), {Bool.not(bb) == True{} : Bool}):
  match bb:
    case True{}:
      Unit{}
    case False{}:
      {==}

def lj.judged_sat_said(u: Bool, met: Bool, +t: String, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.judged(True{}, Lp.Judging{}, i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Ruled{met}, False{}, now, fu)))), {Bool.and(True{}, Bool.and(Bool.not(False{}), S.shows_stop(Lp.Stated{u, t}, Lp.Ruled{met}))) == True{} : Bool}):
  match u met:
    case True{} True{}:
      {==}
    case True{} False{}:
      lj.halt_unsat(Lp.tired(f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.Stated{True{}, t}, b, f, Lp.Check{i, Lp.Ruled{False{}}}, {False{} == True{} : Bool})
    case False{} True{}:
      lj.halt_unsat(Lp.tired(f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.Stated{False{}, t}, b, f, Lp.Check{i, Lp.Ruled{True{}}}, {False{} == True{} : Bool})
    case False{} False{}:
      {==}

def lj.judged_sat(m: Bool, bl: Bool, c: Lp.Cond, ev: Lp.Evid, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_satisfied(S.phase(S.state(Lp.judged(m, Lp.Judging{}, i, l, d, c, b, f, x, ev, bl, now, fu)))), {Bool.and(m, Bool.and(Bool.not(bl), S.shows_stop(c, ev))) == True{} : Bool}):
  match m bl c ev:
    case False{} _ _ _:
      Unit{}
    case True{} True{} _ _:
      Unit{}
    case True{} False{} Lp.NoCond{} _:
      lj.halt_unsat(Lp.tired(f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.NoCond{}, b, f, x, {False{} == True{} : Bool})
    case True{} False{} Lp.Until{cmd} Lp.Exited{0n}:
      {==}
    case True{} False{} Lp.Until{cmd} Lp.Exited{1n++k}:
      lj.sat_u(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.Until{cmd} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Ruled{met}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Exited{0n}:
      lj.halt_unsat(Lp.tired(f), fu, Lp.spent(l), Lp.late(d, now), i, l, d, Lp.While{cmd}, b, f, Lp.Check{i, Lp.Exited{0n}}, {False{} == True{} : Bool})
    case True{} False{} Lp.While{cmd} Lp.Exited{1n++k}:
      lj.sat_w(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.While{cmd} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Ruled{met}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Exited{code}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Ruled{met}:
      lj.judged_sat_said(u, met, t, i, l, d, b, f, x, now, fu)

def lj.sat(+e: Lp.Ev, +s: Lp.St) -> lj.If(S.newly_satisfied(s, e), {S.confirms(s, e) == True{} : Bool}):
  match e s:
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, None{}, now} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_and_f(Bool.not(S.end_is_satisfied(w)), {False{} == True{} : Bool})
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Enter{lim, c2, Some{t}, now} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_and_f(Bool.not(S.end_is_satisfied(w)), {False{} == True{} : Bool})
    case Lp.Stop{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})
    case Lp.Abort{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})
    case Lp.Prompt{t} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      lj.settled_sat(Nat.is_eq(k, i), bl, o, c, i, l, d, b, f, x, now, fu)
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      lj.judged_sat(Nat.is_eq(k, i), bl, c, ev, i, l, d, b, f, x, now, fu)
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})
    case Lp.Restart{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      lj.if_not_self(S.end_is_satisfied(w), {False{} == True{} : Bool})

def lj.settled_auto(m: Bool, bl: Bool, o: Lp.Out, c: Lp.Cond, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.settled(m, Lp.Turn{}, i, l, d, c, b, f, x, o, bl, now, fu))), lj.If(S.has_cond(c), {False{} == True{} : Bool})):
  match m bl o c:
    case False{} _ _ _:
      Unit{}
    case True{} True{} _ _:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.NoCond{}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.NoCond{}, b, 0n, x, now, fu))), Unit, Unit{})
    case True{} False{} Lp.Ran{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.Stated{u, t}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.NoCond{}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.NoCond{}, b, 1n+f, x, now, fu))), Unit, Unit{})
    case True{} False{} Lp.Errored{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.Stated{u, t}:
      Unit{}

def lj.auto_u(bb: Bool, cmd: String, k: Nat, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Refuted{}), i, l, d, Lp.Until{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu))), {Bool.not(bb) == True{} : Bool}):
  match bb:
    case True{}:
      Unit{}
    case False{}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.Until{cmd}, b, f, Lp.Check{i, Lp.Exited{1n+k}}, now, fu))), {True{} == True{} : Bool}, {==})

def lj.auto_w(bb: Bool, -cmd: String, -k: Nat, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -b: String, -f: Nat, -x: Lp.Last, -now: Nat, -fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged.verdict(Lp.judge.nonzero(bb, Lp.Confirmed{}), i, l, d, Lp.While{cmd}, b, f, x, Lp.Exited{1n+k}, now, fu))), {False{} == True{} : Bool}):
  match bb:
    case True{}:
      Unit{}
    case False{}:
      Unit{}

def lj.judged_auto_said(u: Bool, met: Bool, +t: String, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged(True{}, Lp.Judging{}, i, l, d, Lp.Stated{u, t}, b, f, x, Lp.Ruled{met}, False{}, now, fu))), lj.If(S.has_cond(Lp.Stated{u, t}), {Bool.and(True{}, Bool.and(Bool.not(False{}), S.shows_go(Lp.Stated{u, t}, Lp.Ruled{met}))) == True{} : Bool})):
  match u met:
    case True{} True{}:
      Unit{}
    case True{} False{}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.Stated{True{}, t}, b, f, Lp.Check{i, Lp.Ruled{False{}}}, now, fu))), {True{} == True{} : Bool}, {==})
    case False{} True{}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.Stated{False{}, t}, b, f, Lp.Check{i, Lp.Ruled{True{}}}, now, fu))), {True{} == True{} : Bool}, {==})
    case False{} False{}:
      Unit{}

def lj.judged_auto(m: Bool, bl: Bool, c: Lp.Cond, ev: Lp.Evid, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged(m, Lp.Judging{}, i, l, d, c, b, f, x, ev, bl, now, fu))), lj.If(S.has_cond(c), {Bool.and(m, Bool.and(Bool.not(bl), S.shows_go(c, ev))) == True{} : Bool})):
  match m bl c ev:
    case False{} _ _ _:
      Unit{}
    case True{} True{} _ _:
      Unit{}
    case True{} False{} Lp.NoCond{} _:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.NoCond{}, b, f, x, now, fu))), Unit, Unit{})
    case True{} False{} Lp.Until{cmd} Lp.Exited{0n}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Exited{1n++k}:
      lj.auto_u(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.Until{cmd} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Ruled{met}:
      Unit{}
    case True{} False{} Lp.Until{cmd} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Exited{0n}:
      lj.if_any(S.is_submit(S.act(Lp.advance(i, l, d, Lp.While{cmd}, b, f, Lp.Check{i, Lp.Exited{0n}}, now, fu))), {True{} == True{} : Bool}, {==})
    case True{} False{} Lp.While{cmd} Lp.Exited{1n++k}:
      lj.auto_w(Lp.cannot_run(1n+k), cmd, k, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.While{cmd} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Ruled{met}:
      Unit{}
    case True{} False{} Lp.While{cmd} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Exited{code}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.NoStatus{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.TimedOut{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.SpawnFailed{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Cancelled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Unruled{}:
      Unit{}
    case True{} False{} Lp.Stated{u, t} Lp.Ruled{met}:
      lj.judged_auto_said(u, met, t, i, l, d, b, f, x, now, fu)

def lj.auto_tbl(+e: Lp.Ev, +s: Lp.St) -> lj.If(Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e))), lj.If(S.has_cond(S.cond(s)), {S.refutes(s, e) == True{} : Bool})):
  match e s:
    case Lp.Enter{lim, c2, pr, now} _:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      lj.settled_auto(Nat.is_eq(k, i), bl, o, c, i, l, d, b, f, x, now, fu)
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      lj.judged_auto(Nat.is_eq(k, i), bl, c, ev, i, l, d, b, f, x, now, fu)
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}

def lj.auto(+e: Lp.Ev, +s: Lp.St) -> lj.If(Bool.and(S.has_cond(S.cond(s)), Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e)))), {S.refutes(s, e) == True{} : Bool}):
  lj.if_and(S.has_cond(S.cond(s)), Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e))), {S.refutes(s, e) == True{} : Bool}, lj.auto_tbl(e, s))

def lj.enter_first(s: Lp.St, -lim: Lp.Limit, -c: Lp.Cond, -t: String, -now: Nat) -> lj.IfN(S.is_on(S.phase(s)), {(S.does(s, Lp.Enter{lim, c, Some{t}, now}), (S.phase(S.next(s, Lp.Enter{lim, c, Some{t}, now})), (S.body(S.next(s, Lp.Enter{lim, c, Some{t}, now})), S.cond(S.next(s, Lp.Enter{lim, c, Some{t}, now}))))) == (Lp.Submit{1n, t}, (Lp.Turn{}, (t, c))) : Lp.Act & (Lp.Phase & (String & Lp.Cond))}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      {==}

def lj.enter_arms(s: Lp.St, -lim: Lp.Limit, -c: Lp.Cond, -now: Nat) -> lj.IfN(S.is_on(S.phase(s)), {(S.does(s, Lp.Enter{lim, c, None{}, now}), (S.phase(S.next(s, Lp.Enter{lim, c, None{}, now})), (S.cond(S.next(s, Lp.Enter{lim, c, None{}, now})), S.body(S.next(s, Lp.Enter{lim, c, None{}, now}))))) == (Lp.Rest{}, (Lp.Armed{}, (c, ""))) : Lp.Act & (Lp.Phase & (Lp.Cond & String))}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      {==}

def lj.enter_ends(s: Lp.St, -lim: Lp.Limit, -c: Lp.Cond, -pr: Maybe<&2, String>, -now: Nat) -> lj.If(S.is_on(S.phase(s)), {(S.does(s, Lp.Enter{lim, c, pr, now}), S.phase(S.next(s, Lp.Enter{lim, c, pr, now}))) == (Lp.Report{Lp.Stopped{}}, Lp.Ended{Lp.Stopped{}}) : Lp.Act & Lp.Phase}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      Unit{}

def lj.stop_ends(s: Lp.St) -> lj.If(S.is_on(S.phase(s)), {(S.does(s, Lp.Stop{}), S.phase(S.next(s, Lp.Stop{}))) == (Lp.Report{Lp.Stopped{}}, Lp.Ended{Lp.Stopped{}}) : Lp.Act & Lp.Phase}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      Unit{}

def lj.stop_idle(s: Lp.St) -> lj.IfN(S.is_on(S.phase(s)), {Lp.step(s, Lp.Stop{}) == (s, Lp.Rest{}) : Lp.St & Lp.Act}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      {==}

def lj.adv_resends(h: Maybe<&2, Lp.End>, -i: Nat, -l: Maybe<&2, Nat>, -d: Maybe<&2, Nat>, -c: Lp.Cond, -b: String, -f: Nat, -x: Lp.Last) -> lj.If(S.is_submit(S.act(Lp.advance.on(h, i, l, d, c, b, f, x))), {S.act(Lp.advance.on(h, i, l, d, c, b, f, x)) == Lp.Submit{1n+i, b} : Lp.Act}):
  match h:
    case None{}:
      {==}
    case Some{w}:
      Unit{}

def lj.settled_resends(m: Bool, bl: Bool, o: Lp.Out, c: Lp.Cond, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.settled(m, Lp.Turn{}, i, l, d, c, b, f, x, o, bl, now, fu))), {S.act(Lp.settled(m, Lp.Turn{}, i, l, d, c, b, f, x, o, bl, now, fu)) == Lp.Submit{1n+i, b} : Lp.Act}):
  match m bl o c:
    case False{} _ _ _:
      Unit{}
    case True{} True{} _ _:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.NoCond{}:
      lj.adv_resends(Lp.halt(0n, fu, l, d, now), i, l, d, Lp.NoCond{}, b, 0n, x)
    case True{} False{} Lp.Ran{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Ran{} Lp.Stated{u, t}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.NoCond{}:
      lj.adv_resends(Lp.halt(1n+f, fu, l, d, now), i, l, d, Lp.NoCond{}, b, 1n+f, x)
    case True{} False{} Lp.Errored{} Lp.Until{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.While{cmd}:
      Unit{}
    case True{} False{} Lp.Errored{} Lp.Stated{u, t}:
      Unit{}

def lj.verdict_resends(v: Lp.Verdict, -c: Lp.Cond, -ev: Lp.Evid, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged.verdict(v, i, l, d, c, b, f, x, ev, now, fu))), {S.act(Lp.judged.verdict(v, i, l, d, c, b, f, x, ev, now, fu)) == Lp.Submit{1n+i, b} : Lp.Act}):
  match v:
    case Lp.Confirmed{}:
      Unit{}
    case Lp.Refuted{}:
      lj.adv_resends(Lp.halt(f, fu, l, d, now), i, l, d, c, b, f, Lp.Check{i, ev})
    case Lp.Broken{}:
      Unit{}
    case Lp.Unjudged{}:
      Unit{}

def lj.judged_resends(m: Bool, bl: Bool, c: Lp.Cond, +ev: Lp.Evid, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +b: String, +f: Nat, +x: Lp.Last, +now: Nat, +fu: Bool) -> lj.If(S.is_submit(S.act(Lp.judged(m, Lp.Judging{}, i, l, d, c, b, f, x, ev, bl, now, fu))), {S.act(Lp.judged(m, Lp.Judging{}, i, l, d, c, b, f, x, ev, bl, now, fu)) == Lp.Submit{1n+i, b} : Lp.Act}):
  match m bl c:
    case False{} _ _:
      Unit{}
    case True{} True{} _:
      Unit{}
    case True{} False{} Lp.NoCond{}:
      lj.adv_resends(Lp.halt(f, fu, l, d, now), i, l, d, Lp.NoCond{}, b, f, x)
    case True{} False{} Lp.Until{cmd}:
      lj.verdict_resends(Lp.judge(True{}, ev), Lp.Until{cmd}, ev, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.While{cmd}:
      lj.verdict_resends(Lp.judge(False{}, ev), Lp.While{cmd}, ev, i, l, d, b, f, x, now, fu)
    case True{} False{} Lp.Stated{u, t}:
      lj.verdict_resends(Lp.said(u, ev), Lp.Stated{u, t}, ev, i, l, d, b, f, x, now, fu)

def lj.resends(+e: Lp.Ev, +s: Lp.St) -> lj.If(Bool.and(Bool.not(S.is_enter(e)), S.is_submit(S.does(s, e))), {S.does(s, e) == Lp.Submit{1n+S.iter(s), S.body(s)} : Lp.Act}):
  match e s:
    case Lp.Enter{lim, c2, pr, now} _:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Stop{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Abort{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Prompt{t} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      lj.settled_resends(Nat.is_eq(k, i), bl, o, c, i, l, d, b, f, x, now, fu)
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Settled{k, o, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      lj.judged_resends(Nat.is_eq(k, i), bl, c, ev, i, l, d, b, f, x, now, fu)
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Judged{k, ev, bl, now, fu} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      Unit{}
    case Lp.Restart{} Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      Unit{}

def lj.adopted(s: Lp.St, -t: String) -> lj.If(S.is_on(S.phase(s)), {(S.does(s, Lp.Prompt{t}), (S.phase(S.next(s, Lp.Prompt{t})), (S.body(S.next(s, Lp.Prompt{t})), (S.left(S.next(s, Lp.Prompt{t})), S.cond(S.next(s, Lp.Prompt{t})))))) == (Lp.Adopt{1n+S.iter(s)}, (Lp.Turn{}, (t, (S.left(s), S.cond(s))))) : Lp.Act & (Lp.Phase & (String & (Maybe<&2, Nat> & Lp.Cond)))}):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c0, b, f, x}:
      Unit{}
    case Lp.St{Lp.Armed{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Turn{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Judging{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Paused{}, i, l, d, c0, b, f, x}:
      {==}
    case Lp.St{Lp.Ended{w}, i, l, d, c0, b, f, x}:
      Unit{}
