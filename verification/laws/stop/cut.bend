import Base
import ../../bend/stop.bend as S
import ../../bend/ffi_stop.bend as FS
import ../../bend/run/state.bend as RnState
import ../../bend/run/step.bend as RnStep
import ../../bend/run/recovery.bend as RnRecovery
import ../../bend/run/request.bend as RnRequest
import ../stop.bend as LawsStop
import ../../spec/harness/stop.bend as StSpec

def cut_reply(text: Bool, b: Bool, p: Bool, +rc: RnRecovery.RCfg, +k: RnRecovery.Rk, +row: Nat, +w: Nat, +ca: Nat, +pr: Nat, +o: Nat, +cu: Bool, lo: Bool) -> RnState.Reply:
  +f = FS.facts(True{}, text, b, p, w, ca, pr, o, cu)
  LawsStop.stop_reply(S.walk(f), f, rc, k, row, w, ca, pr, o, cu, lo)

def kept(p: S.Pick) -> Bool:
  match p:
    case S.Stands{}:
      True{}
    case S.Goes{d}:
      False{}
    case S.Drops{}:
      False{}

law stop_cut_empty_never_stands:
  for b: Bool
  for p: Bool
  for sp: Bool
  for cu: Bool
  {S.walk(S.Facts{True{}, False{}, b, p, sp, cu}) == S.Goes{S.LengthStop{}} : S.Pick}

law stop_cut_text_stands_with_room:
  for b: Bool
  for p: Bool
  for cu: Bool
  {S.walk(S.Facts{True{}, True{}, b, p, False{}, cu}) == S.Stands{} : S.Pick}

law stop_cut_spent_never_kept:
  for b: Bool
  for p: Bool
  {S.walk(S.Facts{True{}, True{}, b, p, True{}, True{}}) == S.Goes{S.LengthStop{}} : S.Pick} &
  {S.walk(S.Facts{True{}, True{}, b, p, True{}, False{}}) == S.Drops{} : S.Pick}

law stop_cut_unknown_window_never_kept:
  for t: Bool
  for b: Bool
  for p: Bool
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for cu: Bool
  {kept(S.walk(FS.facts(True{}, t, b, p, 0n, ca, pr, o, cu))) == False{} : Bool} &
  {S.walk(FS.facts(True{}, True{}, b, p, 0n, ca, pr, o, True{})) == S.Goes{S.LengthStop{}} : S.Pick} &
  {S.walk(FS.facts(True{}, True{}, b, p, 0n, ca, pr, o, False{})) == S.Drops{} : S.Pick}

law stop_cut_kept_answers_once:
  for +cfg: RnState.Cfg
  for b: Bool
  for p: Bool
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +cu: Bool
  for lo: Bool
  for room: {StSpec.ran_out(w, ca, pr, o) == False{} : Bool}
  for +fin: RnState.Fin
  for +got: RnState.Got
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +pl: Nat
  for +more: List<&2, RnState.Ev>
  for +t: RnRequest.Reqs
  {RnStep.run.go(RnState.Go{cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, pl}) == RnState.St{RnState.Answered{}, r, c, a, n, pl} : RnState.St} &
  {LawsStop.answers.go(RnState.Go{cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, pl}) == 1n : Nat} &
  {RnRequest.reqs.go(RnState.Go{cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, cu, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, pl}, t) == t : RnRequest.Reqs}

law stop_cut_dropped_ends_the_run:
  for +cfg: RnState.Cfg
  for b: Bool
  for p: Bool
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for lo: Bool
  for spent: {StSpec.ran_out(w, ca, pr, o) == True{} : Bool}
  for +fin: RnState.Fin
  for +got: RnState.Got
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +pl: Nat
  for +more: List<&2, RnState.Ev>
  for +t: RnRequest.Reqs
  {S.walk(FS.facts(True{}, True{}, b, p, w, ca, pr, o, False{})) == S.Drops{} : S.Pick} &
  {RnStep.run.go(RnState.Go{cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, False{}, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, pl}) == RnState.St{RnState.Answered{}, r, c, a, n, pl} : RnState.St} &
  {RnRequest.reqs.go(RnState.Go{cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, False{}, lo), fin, got} <> more, cfg, RnState.St{RnState.Call{}, r, c, a, n, pl}, t) == t : RnRequest.Reqs}

law stop_cut_full_compacts:
  for +cfg: RnState.Cfg
  for b: Bool
  for p: Bool
  for +rc: RnRecovery.RCfg
  for +k: RnRecovery.Rk
  for +row: Nat
  for +w: Nat
  for +ca: Nat
  for +pr: Nat
  for +o: Nat
  for +cu: Bool
  for lo: Bool
  for full: {StSpec.full(w, ca, pr, o, cu) == True{} : Bool}
  for +r: Nat
  for +c: Nat
  for +a: Nat
  for +n: Nat
  for +pl: Nat
  {RnStep.call(cfg, cut_reply(True{}, b, p, rc, k, row, w, ca, pr, o, cu, lo), r, 1n+c, a, n, pl) == RnState.St{RnState.Compact{True{}}, r, c, a, n, pl} : RnState.St}

law stop_cut_example:
  {[cut_reply(True{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 262144n, 32768n, 69000n, 4096n, True{}, False{}), cut_reply(False{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 262144n, 32768n, 69000n, 4096n, True{}, False{}), cut_reply(True{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 200000n, 64000n, 180000n, 15000n, True{}, False{}), cut_reply(True{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 200000n, 64000n, 180000n, 15000n, False{}, False{}), cut_reply(True{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 0n, 32768n, 69000n, 4096n, True{}, False{}), cut_reply(True{}, False{}, False{}, RnRecovery.RCfg{3n, 2n, 2n, 5n}, RnRecovery.Free{}, 0n, 0n, 32768n, 69000n, 4096n, False{}, False{})] == [RnState.Plain{}, RnState.Error{False{}, True{}}, RnState.Overflow{True{}}, RnState.Plain{}, RnState.Overflow{True{}}, RnState.Plain{}] : List<&2, RnState.Reply>} &
  {[S.walk(FS.facts(True{}, True{}, False{}, False{}, 262144n, 32768n, 69000n, 4096n, True{})), S.walk(FS.facts(True{}, True{}, False{}, False{}, 200000n, 64000n, 180000n, 15000n, True{})), S.walk(FS.facts(True{}, True{}, False{}, False{}, 200000n, 64000n, 180000n, 15000n, False{})), S.walk(FS.facts(True{}, True{}, False{}, False{}, 0n, 32768n, 69000n, 4096n, True{})), S.walk(FS.facts(True{}, True{}, False{}, False{}, 0n, 32768n, 69000n, 4096n, False{}))] == [S.Stands{}, S.Goes{S.LengthStop{}}, S.Drops{}, S.Goes{S.LengthStop{}}, S.Drops{}] : List<&2, S.Pick>} &
  {[StSpec.ran_out(262144n, 32768n, 69000n, 4096n), StSpec.ran_out(200000n, 64000n, 180000n, 15000n), StSpec.ran_out(0n, 32768n, 69000n, 4096n)] == [False{}, True{}, True{}] : List<&2, Bool>}
