import Base
import ../../bend/loop.bend as Lp
import ../../spec/loop/loop.bend as S
import ../../laws/loop/history.bend as LoopHistory
import ../base/logic/logic.bend as Logic
import ./base/history.bend as H
import ./loop_entry_blocked_control.bend as EntryControl

def ls.step(+s: Lp.St, +e: Lp.Ev, -t: Lp.St, -a: Lp.Act,
  +eq: {(t, a) == Lp.step(s, e) : Lp.St & Lp.Act}) -> LoopHistory.lp_control_step(s, e, t, a):
  (Equal.sym(Lp.St & Lp.Act, (t, a), Lp.step(s, e), eq), EntryControl.lbc.step(s, e, t, a, eq))

def ls.no_enter(h: List<&2, Lp.Ev>, u: {S.unattended(h) == True{} : Bool}) -> {S.no_enter(h) == True{} : Bool}:
  match h:
    case Nil{}:
      {==}
    case Con{Lp.Enter{lim, c, pr, now}, t}:
      u
    case Con{Lp.Prompt{b}, t}:
      Logic.absurd({S.no_enter(t) == True{} : Bool}, u)
    case Con{Lp.Stop{}, t}:
      ls.no_enter(t, u)
    case Con{Lp.Abort{}, t}:
      ls.no_enter(t, u)
    case Con{Lp.Settled{k, o, bl, now, fu}, t}:
      ls.no_enter(t, u)
    case Con{Lp.Judged{k, ev, bl, now, fu}, t}:
      ls.no_enter(t, u)
    case Con{Lp.Restart{}, t}:
      ls.no_enter(t, u)

def ls.rest(h: List<&2, Lp.Ev>, +s: Lp.St, +off: {S.is_on(S.phase(s)) == False{} : Bool},
  +ne: {S.no_enter(h) == True{} : Bool}) -> LoopHistory.lp_rest_suffix(h, s):
  match h:
    case Nil{}:
      Unit{}
    case Con{+e, +t}:
      head = H.lh.and_l(Bool.not(S.is_enter(e)), S.no_enter(t), ne)
      tail = H.lh.and_r(Bool.not(S.is_enter(e)), S.no_enter(t), ne)
      (ls.step(s, e, s, Lp.Rest{}, H.lh.off_step(s, e, off, head)), ls.rest(t, s, off, tail))

def ls.stop(+p: Lp.Phase, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +c: Lp.Cond, +b: String, +f: Nat, +x: Lp.Last,
  h: List<&2, Lp.Ev>, ne: {S.no_enter(h) == True{} : Bool},
  eq: {(Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) == Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Stop{}) : Lp.St & Lp.Act}) ->
  LoopHistory.lp_stop_trace(Lp.St{p, i, l, d, c, b, f, x}, h):
  +ended = {Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x} : Lp.St}
  (ls.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Stop{}, ended, Lp.Report{Lp.Stopped{}}, eq), ls.rest(h, ended, {==}, ne))

def ls.paused(h: List<&2, Lp.Ev>, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +c: Lp.Cond, +f: Nat, +x: Lp.Last,
  u: {S.unattended(h) == True{} : Bool}) -> LoopHistory.lp_paused_suffix(h, Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}):
  match h:
    case Nil{}:
      Unit{}
    case Con{Lp.Enter{lim, c2, pr, now}, t}:
      Logic.absurd(LoopHistory.lp_paused_suffix(Lp.Enter{lim, c2, pr, now} <> t, Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}), u)
    case Con{Lp.Prompt{b}, t}:
      Logic.absurd(LoopHistory.lp_paused_suffix(Lp.Prompt{b} <> t, Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}), u)
    case Con{Lp.Stop{}, +t}:
      ls.stop(Lp.Paused{}, i, l, d, c, "", f, x, t, ls.no_enter(t, u), {==})
    case Con{Lp.Abort{}, t}:
      +s = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
      (ls.step(s, Lp.Abort{}, s, Lp.Rest{}, {==}), ls.paused(t, i, l, d, c, f, x, u))
    case Con{Lp.Settled{k, o, bl, now, fu}, t}:
      +s = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
      (ls.step(s, Lp.Settled{k, o, bl, now, fu}, s, Lp.Rest{}, {==}), ls.paused(t, i, l, d, c, f, x, u))
    case Con{Lp.Judged{k, ev, bl, now, fu}, t}:
      +s = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
      (ls.step(s, Lp.Judged{k, ev, bl, now, fu}, s, Lp.Rest{}, {==}), ls.paused(t, i, l, d, c, f, x, u))
    case Con{Lp.Restart{}, t}:
      +s = {Lp.St{Lp.Paused{}, i, l, d, c, "", f, x} : Lp.St}
      (ls.step(s, Lp.Restart{}, s, Lp.Rest{}, {==}), ls.paused(t, i, l, d, c, f, x, u))

def ls.active(+p: Lp.Phase, +i: Nat, +l: Maybe<&2, Nat>, +d: Maybe<&2, Nat>, +c: Lp.Cond, +b: String, +f: Nat, +x: Lp.Last,
  +h: List<&2, Lp.Ev>,
  stop: {(Lp.St{Lp.Ended{Lp.Stopped{}}, i, l, d, c, b, f, x}, Lp.Report{Lp.Stopped{}}) == Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Stop{}) : Lp.St & Lp.Act},
  abort: {(Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}, Lp.Rest{}) == Lp.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Abort{}) : Lp.St & Lp.Act}) ->
  LoopHistory.lp_control_trace(True{}, Lp.St{p, i, l, d, c, b, f, x}, h):
  (ne => ls.stop(p, i, l, d, c, b, f, x, h, ne, stop),
   u => (ls.step(Lp.St{p, i, l, d, c, b, f, x}, Lp.Abort{}, Lp.St{Lp.Paused{}, i, l, d, c, "", f, x}, Lp.Rest{}, abort),
         ls.paused(h, i, l, d, c, f, x, u)))

def ls.inactive(+s: Lp.St, +h: List<&2, Lp.Ev>, +off: {S.is_on(S.phase(s)) == False{} : Bool}) -> LoopHistory.lp_control_trace(False{}, s, h):
  (ne => ls.rest(Lp.Stop{} <> h, s, off, ne), u => ls.rest(Lp.Abort{} <> h, s, off, ls.no_enter(h, u)))

def LoopHistory.loop_stopped_suffix(s, h):
  match s:
    case Lp.St{Lp.Off{}, i, l, d, c, b, f, x}:
      ls.inactive(Lp.St{Lp.Off{}, i, l, d, c, b, f, x}, h, {==})
    case Lp.St{Lp.Armed{}, i, l, d, c, b, f, x}:
      ls.active(Lp.Armed{}, i, l, d, c, b, f, x, h, {==}, {==})
    case Lp.St{Lp.Turn{}, i, l, d, c, b, f, x}:
      ls.active(Lp.Turn{}, i, l, d, c, b, f, x, h, {==}, {==})
    case Lp.St{Lp.Judging{}, i, l, d, c, b, f, x}:
      ls.active(Lp.Judging{}, i, l, d, c, b, f, x, h, {==}, {==})
    case Lp.St{Lp.Paused{}, i, l, d, c, b, f, x}:
      ls.active(Lp.Paused{}, i, l, d, c, b, f, x, h, {==}, {==})
    case Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}:
      ls.inactive(Lp.St{Lp.Ended{w}, i, l, d, c, b, f, x}, h, {==})
