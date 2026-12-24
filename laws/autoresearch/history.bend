import Base
import ../../bend/autoresearch/dec.bend as ArD
import ../../bend/autoresearch/state.bend as ArS
import ../../bend/autoresearch/step.bend as ArP
import ../../bend/autoresearch/stats.bend as ArT
import ../../spec/autoresearch/segment.bend as SG
import ./model.bend as ArM

def ar_starts.go(evs: List<&2, ArS.Ev>, +s: ArS.St) -> Nat:
  match evs:
    case Nil{}:
      0n
    case +e <> t:
      Nat.add(ArM.ar_one(Bool.and(ArM.ar_is_begin(e), ArM.ar_took(ArP.step(s, e)))), ar_starts.go(t, ArM.ar_after(ArP.step(s, e), s)))

def ar_starts(evs: List<&2, ArS.Ev>) -> Nat:
  ar_starts.go(evs, ArS.St.empty())

def ar_ids.rows(rs: List<&2, ArS.Row>, tail: List<&2, Nat>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      tail
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc} <> t:
      i <> ar_ids.rows(t, tail)

def ar_ids(s: ArS.St) -> List<&2, Nat>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          ar_ids.rows(runs, Nil{})
        case Some{ArS.Pend{id, kvs, fin}}:
          ar_ids.rows(runs, [id])

def ar_upto.go(n: Nat, acc: List<&2, Nat>) -> List<&2, Nat>:
  match n:
    case 0n:
      acc
    case 1n++k:
      ar_upto.go(k, (1n+k) <> acc)

def ar_upto(n: Nat) -> List<&2, Nat>:
  ar_upto.go(n, Nil{})

def ar_status_n(rs: List<&2, ArS.Row>, +logged: Bool) -> Nat:
  match rs:
    case Nil{}:
      0n
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc} <> t:
      Nat.add(ArM.ar_one(Bool.not(Bool.xor(ArS.has(st), logged))), ar_status_n(t, logged))

def ar_pending_n(s: ArS.St) -> Nat:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          0n
        case Some{p}:
          1n

law run_conservation:
  for +evs: List<&2, ArS.Ev>
  {ar_ids(ArM.ar_run(evs)) == ar_upto(ar_starts(evs)) : List<&2, Nat>} & {Nat.add(ar_status_n(ArM.ar_runs(ArM.ar_run(evs)), True{}), Nat.add(ar_status_n(ArM.ar_runs(ArM.ar_run(evs)), False{}), ar_pending_n(ArM.ar_run(evs)))) == ar_starts(evs) : Nat}

def ar_best_ok(s: ArS.St) -> Type:
  match s:
    case ArS.St{cfg, +seg, mode, +runs, pend}:
      match cfg:
        case None{}:
          {SG.none_kept(runs, seg) == True{} : Bool}
        case Some{c}:
          SG.Best(~ArD.Dec.cmp, ArS.Cfg.dir(c), ArS.last(runs, seg), runs, seg)

law best_is_best:
  for +evs: List<&2, ArS.Ev>
  ar_best_ok(ArM.ar_run(evs))

def ar_base_ok(b: Maybe<&2, ArD.Dec>, rs: List<&2, ArS.Row>, +seg: Nat) -> Type:
  match b:
    case None{}:
      {SG.none_kept(rs, seg) == True{} : Bool}
    case Some{x}:
      {SG.has_kept(x, rs, seg) == True{} : Bool}

law baseline_is_kept:
  for +s: ArS.St
  ar_base_ok(ArS.St.baseline(s), ArM.ar_runs(s), ArM.ar_seg(s))

law baseline_stays:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for +x: ArD.Dec
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  for nf: {ArM.ar_is_flag(e) == False{} : Bool}
  for same: {ArM.ar_seg(s2) == ArM.ar_seg(s) : Nat}
  for was: {ArS.St.baseline(s) == Some{x} : Maybe<&2, ArD.Dec>}
  {ArS.St.baseline(s2) == Some{x} : Maybe<&2, ArD.Dec>}

def ar_logged_init(fresh: Bool, nocfg: Bool, n: Nat) -> Nat:
  match fresh:
    case True{}:
      match nocfg:
        case True{}:
          n
        case False{}:
          0n
    case False{}:
      n

def ar_logged_next(+s: ArS.St, e: ArS.Ev) -> Nat:
  match e:
    case ArS.Init{c, f, h}:
      ar_logged_init(f, ArM.ar_no_cfg(s), ArS.St.logged(s))
    case ArS.Begin{n}:
      ArS.St.logged(s)
    case ArS.Line{t}:
      ArS.St.logged(s)
    case ArS.Finish{n, c, t}:
      ArS.St.logged(s)
    case ArS.Log{st, d, w, v}:
      1n+ArS.St.logged(s)
    case ArS.Flag{n, r}:
      ArS.St.logged(s)
    case ArS.SetMode{m}:
      ArS.St.logged(s)

law logged_counts_logs:
  for +evs: List<&2, ArS.Ev>
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(ArM.ar_run(evs), e) == ArS.Took{s2, eff, stop} : ArS.Res}
  {ArS.St.logged(s2) == ar_logged_next(ArM.ar_run(evs), e) : Nat}

def ar_snap_best_ok(s: ArS.St) -> Type:
  match s:
    case ArS.St{cfg, +seg, mode, +runs, pend}:
      match cfg:
        case None{}:
          {SG.none_kept(runs, seg) == True{} : Bool}
        case Some{+c}:
          SG.Best(~ArD.Dec.cmp, ArS.Cfg.dir(c), ArS.St.best(ArS.St{Some{c}, seg, mode, runs, pend}), runs, seg)

law snapshot_best_is_best:
  for +evs: List<&2, ArS.Ev>
  ar_snap_best_ok(ArM.ar_run(evs))

def ar_better.of(c: Maybe<&2, ArS.Cfg>, b2: Maybe<&2, ArD.Dec>, b: Maybe<&2, ArD.Dec>) -> Type:
  match c:
    case None{}:
      Empty
    case Some{k}:
      match b2:
        case None{}:
          Empty
        case Some{+x}:
          match b:
            case None{}:
              Unit
            case Some{y}:
              {SG.is_better(~ArD.Dec.cmp, ArS.Cfg.dir(k), x, y) == True{} : Bool}

def ar_not_worse(+s: ArS.St, +s2: ArS.St) -> Type:
  {ArS.St.best(s2) == ArS.St.best(s) : Maybe<&2, ArD.Dec>} | ar_better.of(ArM.ar_cfg(s2), ArS.St.best(s2), ArS.St.best(s))

law best_never_worse:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  for nf: {ArM.ar_is_flag(e) == False{} : Bool}
  for same: {ArM.ar_seg(s2) == ArM.ar_seg(s) : Nat}
  ar_not_worse(s, s2)

def ar_session() -> List<&2, ArS.Ev>:
  [ArS.Init{ArS.Cfg{"speed", "faster", "ms", "ms", ArS.Lower{}, [], [], [], Some{4n}}, False{}, True{}}, ArS.Begin{1n}, ArS.Line{"METRIC ms=10"}, ArS.Line{"METRIC ms=12.50"}, ArS.Line{"METRIC mem=3"}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Keep{}, "a", None{}, 0n}, ArS.Begin{2n}, ArS.Line{"METRIC ms=13"}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Discard{}, "b", None{}, 0n}, ArS.Begin{3n}, ArS.Line{"METRIC ms=11"}, ArS.Finish{True{}, 1n, False{}}, ArS.Log{ArS.Crash{}, "c", None{}, 0n}, ArS.Begin{4n}, ArS.Line{"METRIC ms=-0.5"}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Keep{}, "d", Some{"moved"}, 2n}]

def ar_ex() -> ArS.St:
  ArM.ar_run(ar_session())

def ar_ex_fifth() -> ArS.St:
  ArM.ar_run(List.append(&2, ArS.Ev, ar_session(), [ArS.Begin{5n}, ArS.Line{"METRIC ms=9"}, ArS.Finish{False{}, 0n, False{}}]))

def ar_ex_flagged() -> ArS.St:
  ArM.ar_run(List.append(&2, ArS.Ev, ar_session(), [ArS.Flag{4n, "noise"}]))

law autoresearch_example:
  {(ArM.ar_mode(ar_ex()), ArS.St.baseline(ar_ex()), ArS.St.best(ar_ex()), ArS.St.logged(ar_ex()), ArT.St.confidence(ar_ex())) == (ArS.Off{}, Some{ArD.Dec{False{}, [1n, 2n, 5n], 1n}}, Some{ArD.Dec{True{}, [5n], 1n}}, 4n, Some{130n}) : ArS.Mode & Maybe<&2, ArD.Dec> & Maybe<&2, ArD.Dec> & Nat & Maybe<&2, Nat>} & {ArP.step(ar_ex_fifth(), ArS.Log{ArS.Keep{}, "e", None{}, 0n}) == ArS.Refuse{"autoresearch.log: 9 is not better than the best kept -0.5 (lower is better); log discard"} : ArS.Res} & {(ArS.St.best(ar_ex_flagged()), ArT.St.confidence(ar_ex_flagged())) == (Some{ArD.Dec{False{}, [1n, 2n, 5n], 1n}}, None{}) : Maybe<&2, ArD.Dec> & Maybe<&2, Nat>}

def ar_seg_run(n: Nat, line: String) -> List<&2, ArS.Ev>:
  [ArS.Begin{n}, ArS.Line{line}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Keep{}, "k", None{}, 0n}]

def ar_seg_cfg() -> ArS.Cfg:
  ArS.Cfg{"speed", "faster", "ms", "ms", ArS.Lower{}, [], [], [], None{}}

def ar_ex_seg() -> ArS.St:
  ArM.ar_run(List.concat(&2, ArS.Ev, [[ArS.Init{ar_seg_cfg(), False{}, True{}}], ar_seg_run(1n, "METRIC ms=10"), [ArS.Init{ar_seg_cfg(), True{}, True{}}], ar_seg_run(2n, "METRIC ms=5"), ar_seg_run(3n, "METRIC ms=4"), ar_seg_run(4n, "METRIC ms=3")]))

law baseline_segment_example:
  {(ArM.ar_seg(ar_ex_seg()), ArS.St.baseline(ar_ex_seg()), ArS.St.best(ar_ex_seg()), ArT.St.confidence(ar_ex_seg())) == (1n, Some{ArD.Dec{False{}, [5n], 0n}}, Some{ArD.Dec{False{}, [3n], 0n}}, Some{20n}) : Nat & Maybe<&2, ArD.Dec> & Maybe<&2, ArD.Dec> & Maybe<&2, Nat>}

def ar_ex_flag_keep() -> ArS.St:
  ArM.ar_run(List.concat(&2, ArS.Ev, [[ArS.Init{ar_seg_cfg(), False{}, True{}}], ar_seg_run(1n, "METRIC ms=10"), ar_seg_run(2n, "METRIC ms=1"), [ArS.Flag{2n, "noise"}, ArS.Begin{3n}, ArS.Line{"METRIC ms=9"}, ArS.Finish{False{}, 0n, False{}}]]))

def ar_took_eff(r: ArS.Res) -> Maybe<&2, ArS.Eff>:
  match r:
    case ArS.Took{s2, e, stop}:
      Some{e}
    case ArS.Refuse{t}:
      None{}

def ar_ex_flag_keep_log() -> ArS.Res:
  ArP.step(ar_ex_flag_keep(), ArS.Log{ArS.Keep{}, "faster", None{}, 0n})

law keep_after_flag_example:
  {(ArS.St.best(ar_ex_flag_keep()), ar_took_eff(ar_ex_flag_keep_log()), ArS.St.best(ArM.ar_after(ar_ex_flag_keep_log(), ar_ex_flag_keep())), ArM.ar_mode(ArM.ar_after(ar_ex_flag_keep_log(), ar_ex_flag_keep()))) == (Some{ArD.Dec{False{}, [1n, 0n], 0n}}, Some{ArS.Commit{}}, Some{ArD.Dec{False{}, [9n], 0n}}, ArS.On{}) : Maybe<&2, ArD.Dec> & Maybe<&2, ArS.Eff> & Maybe<&2, ArD.Dec> & ArS.Mode}

def ar_cap_cfg() -> ArS.Cfg:
  ArS.Cfg{"speed", "faster", "ms", "ms", ArS.Lower{}, [], [], [], Some{2n}}

def ar_cap_evs() -> List<&2, ArS.Ev>:
  [ArS.Init{ar_cap_cfg(), False{}, True{}}, ArS.Begin{1n}, ArS.Line{"METRIC ms=10"}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Discard{}, "a", None{}, 0n}, ArS.Init{ar_cap_cfg(), True{}, True{}}, ArS.Begin{2n}, ArS.Line{"METRIC ms=9"}, ArS.Finish{False{}, 0n, False{}}]

def ar_ex_cap() -> ArS.St:
  ArM.ar_run(ar_cap_evs())

def ar_ex_cap_log() -> ArS.Res:
  ArP.step(ar_ex_cap(), ArS.Log{ArS.Keep{}, "b", None{}, 0n})

def ar_ex_cap2() -> ArS.St:
  ArM.ar_run(List.append(&2, ArS.Ev, ar_cap_evs(), [ArS.Log{ArS.Keep{}, "b", None{}, 0n}, ArS.Begin{3n}, ArS.Line{"METRIC ms=8"}, ArS.Finish{False{}, 0n, False{}}]))

def ar_ex_cap2_log() -> ArS.Res:
  ArP.step(ar_ex_cap2(), ArS.Log{ArS.Discard{}, "c", None{}, 0n})

def ar_took_stop(r: ArS.Res) -> Maybe<&2, Bool>:
  match r:
    case ArS.Took{s2, e, stop}:
      Some{stop}
    case ArS.Refuse{t}:
      None{}

law cap_segment_example:
  {(ar_took_eff(ar_ex_cap_log()), ar_took_stop(ar_ex_cap_log()), ArM.ar_mode(ArM.ar_after(ar_ex_cap_log(), ar_ex_cap())), ArS.St.logged(ArM.ar_after(ar_ex_cap_log(), ar_ex_cap())), ar_took_stop(ar_ex_cap2_log()), ArM.ar_mode(ArM.ar_after(ar_ex_cap2_log(), ar_ex_cap2())), ArS.St.logged(ArM.ar_after(ar_ex_cap2_log(), ar_ex_cap2()))) == (Some{ArS.Commit{}}, Some{False{}}, ArS.On{}, 1n, Some{True{}}, ArS.Off{}, 2n) : Maybe<&2, ArS.Eff> & Maybe<&2, Bool> & ArS.Mode & Nat & Maybe<&2, Bool> & ArS.Mode & Nat}

def ar_ex_pending() -> ArS.St:
  ArM.ar_run([ArS.Init{ar_seg_cfg(), False{}, True{}}, ArS.Begin{1n}, ArS.Line{"METRIC ms=10"}])

law start_abandons_example:
  {ArP.step(ar_ex_pending(), ArS.Begin{2n}) == ArS.Took{ArS.St{Some{ar_seg_cfg()}, 0n, ArS.On{}, [ArS.Row{1n, 0n, None{}, Some{ArD.Dec{False{}, [1n, 0n], 0n}}, Nil{}, False{}, False{}, False{}, ""}], Some{ArS.Pend{2n, Nil{}, None{}}}}, ArS.Nothing{}, False{}} : ArS.Res}

def ar_ex_seg_best() -> ArS.St:
  ArM.ar_run(List.concat(&2, ArS.Ev, [[ArS.Init{ar_seg_cfg(), False{}, True{}}], ar_seg_run(1n, "METRIC ms=1"), [ArS.Init{ar_seg_cfg(), True{}, True{}}], ar_seg_run(2n, "METRIC ms=10"), ar_seg_run(3n, "METRIC ms=9"), [ArS.Begin{4n}, ArS.Line{"METRIC ms=8"}, ArS.Finish{False{}, 0n, False{}}, ArS.Log{ArS.Discard{}, "d", None{}, 0n}]]))

law best_segment_example:
  {(ArM.ar_seg(ar_ex_seg_best()), ArS.St.baseline(ar_ex_seg_best()), ArS.St.best(ar_ex_seg_best()), ArS.St.logged(ar_ex_seg_best()), ArT.St.confidence(ar_ex_seg_best())) == (1n, Some{ArD.Dec{False{}, [1n, 0n], 0n}}, Some{ArD.Dec{False{}, [9n], 0n}}, 3n, Some{10n}) : Nat & Maybe<&2, ArD.Dec> & Maybe<&2, ArD.Dec> & Nat & Maybe<&2, Nat>}

law logged_is_segment:
  for +s: ArS.St
  {ArS.St.logged(s) == SG.logged_count(ArM.ar_runs(s), ArM.ar_seg(s)) : Nat}

law baseline_is_first:
  for +s: ArS.St
  {ArS.St.baseline(s) == SG.first_kept(ArM.ar_runs(s), ArM.ar_seg(s)) : Maybe<&2, ArD.Dec>}
