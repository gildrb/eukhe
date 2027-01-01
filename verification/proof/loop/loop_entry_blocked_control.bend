import Base
import ../../bend/loop.bend as Lp
import ../../bend/ffi_loop.bend as FLp
import ../../laws/loop/entry.bend as LoopEntry
import ../../laws/loop/model.bend as Loop
import ./base/bounds.bend as LALoopBounds
import ./loop_ffi_decides.bend as PLoopFfiDecides
import ./loop_settled_turn_awaits_its_check.bend as PLoopSettledTurnAwaitsItsCheck

def lbc.step(+s: Lp.St, +e: Lp.Ev, -after: Lp.St, -act: Lp.Act,
  eq: {(after, act) == Lp.step(s, e) : Lp.St & Lp.Act}) -> LoopEntry.lp_entry_step(s, e, after, act):
  h =>
    %Equal.sym(Lp.St & Lp.Act, (after, act), Lp.step(s, e), eq) : {FLp.ffi(LoopEntry.lp_spell_req(FLp.Step{s, e}, "")) == LoopEntry.lp_spell_stepped(_) : String}
    LoopEntry.loop_ffi_decides(FLp.Step{s, e}, h)

def LoopEntry.loop_entry_blocked_control(i, l, d, c, b, f, x, o, ev, now, fu):
  +turn = {Lp.St{Lp.Turn{}, i, l, d, c, b, f, x} : Lp.St}
  +judging = {Lp.St{Lp.Judging{}, i, l, d, c, b, f, x} : Lp.St}
  -stopped = {Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x} : Lp.St}
  -paused = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
  settled = lbc.step(turn, Lp.Settled{i, o, True{}, now, fu}, turn, Lp.Defer{},
    LALoopBounds.lb.turn_mine(i, l, d, c, b, f, x, o, True{}, now, fu))
  judged = lbc.step(judging, Lp.Judged{i, ev, True{}, now, fu}, judging, Lp.Defer{},
    LALoopBounds.lb.judging_mine(i, l, d, c, b, f, x, ev, True{}, now, fu))
  stop_turn = lbc.step(turn, Lp.Stop{}, stopped, Lp.Report{Lp.Stopped{}}, {==})
  stop_check = lbc.step(judging, Lp.Stop{}, stopped, Lp.Report{Lp.Stopped{}}, {==})
  pause_turn = lbc.step(turn, Lp.Abort{}, paused, Lp.Rest{}, {==})
  pause_check = lbc.step(judging, Lp.Abort{}, paused, Lp.Rest{}, {==})
  +ready = {Lp.Settled{i, Lp.Ran{}, False{}, now, fu} : Lp.Ev}
  -next = {Lp.St{Lp.Judging{}, i, l, d, c, b, 0n, x} : Lp.St}
  (settled, (judged, (stop_turn, (stop_check, (pause_turn, (pause_check, hc =>
    ran = Pair.fst(
      {Lp.step(turn, ready) == (next, Lp.Judge{i}) : Lp.St & Lp.Act},
      {Lp.step(turn, Lp.Settled{i, Lp.Errored{}, False{}, now, fu}) == (Lp.St{Lp.Judging{}, i, l, d, c, b, 1n+f, x}, Lp.Judge{i}) : Lp.St & Lp.Act},
      Loop.loop_settled_turn_awaits_its_check(i, l, d, c, b, f, x, now, fu, hc))
    lbc.step(turn, ready, next, Lp.Judge{i}, Equal.sym(Lp.St & Lp.Act, Lp.step(turn, ready), (next, Lp.Judge{i}), ran))))))))
