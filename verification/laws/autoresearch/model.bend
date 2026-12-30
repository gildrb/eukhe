import Base
import ../../bend/autoresearch/dec.bend as ArD
import ../../bend/autoresearch/line.bend as ArL
import ../../bend/autoresearch/state.bend as ArS
import ../../bend/autoresearch/step.bend as ArP
import ../../bend/autoresearch/stats.bend as ArT
import ../../spec/autoresearch/decimal.bend as SD
import ../../spec/autoresearch/metric_line.bend as SL
import ../../spec/autoresearch/segment.bend as SG
import ../../spec/autoresearch/stats.bend as SS
import ../../spec/autoresearch/step.bend as SP

def ar_after(r: ArS.Res, s: ArS.St) -> ArS.St:
  match r:
    case ArS.Took{s2, e, stop}:
      s2
    case ArS.Refuse{t}:
      s

def ar_run.go(evs: List<&2, ArS.Ev>, +s: ArS.St) -> ArS.St:
  match evs:
    case Nil{}:
      s
    case e <> t:
      ar_run.go(t, ar_after(ArP.step(s, e), s))

def ar_run(evs: List<&2, ArS.Ev>) -> ArS.St:
  ar_run.go(evs, ArS.St.empty())

def ar_cfg(s: ArS.St) -> Maybe<&2, ArS.Cfg>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      c

def ar_seg(s: ArS.St) -> Nat:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      seg

def ar_mode(s: ArS.St) -> ArS.Mode:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      mode

def ar_runs(s: ArS.St) -> List<&2, ArS.Row>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      runs

def ar_pend(s: ArS.St) -> Maybe<&2, ArS.Pend>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      pend

def ar_fin(s: ArS.St) -> Maybe<&2, Bool>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          None{}
        case Some{ArS.Pend{id, kvs, fin}}:
          fin

def ar_name(c: Maybe<&2, ArS.Cfg>) -> String:
  match c:
    case None{}:
      ""
    case Some{k}:
      ArS.Cfg.metric(k)

def ar_passed(f: Maybe<&2, Bool>) -> Bool:
  match f:
    case None{}:
      False{}
    case Some{p}:
      p

def ar_ended(f: Maybe<&2, Bool>) -> Bool:
  match f:
    case None{}:
      False{}
    case Some{p}:
      True{}

def ar_row(+c: Maybe<&2, ArS.Cfg>, seg: Nat, p: ArS.Pend, st: Maybe<&2, ArS.Status>, desc: String) -> ArS.Row:
  match p:
    case ArS.Pend{id, +kvs, +fin}:
      ArS.Row{id, seg, st, ArS.lookup(kvs, ar_name(c)), ArS.others(kvs, ar_name(c)), ar_passed(fin), ar_ended(fin), False{}, desc}

def ar_gone(s: ArS.St) -> List<&2, ArS.Row>:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          Nil{}
        case Some{p}:
          [ar_row(c, seg, p, None{}, "")]

def ar_count_runs(rs: List<&2, ArS.Row>) -> Nat:
  match rs:
    case Nil{}:
      0n
    case r <> t:
      1n+ar_count_runs(t)

def ar_is_log(e: ArS.Ev) -> Bool:
  match e:
    case ArS.Init{c, f, h}:
      False{}
    case ArS.Begin{n}:
      False{}
    case ArS.Line{t}:
      False{}
    case ArS.Finish{n, c, t}:
      False{}
    case ArS.Log{st, d, w, v}:
      True{}
    case ArS.Flag{n, r}:
      False{}
    case ArS.SetMode{m}:
      False{}

def ar_is_flag(e: ArS.Ev) -> Bool:
  match e:
    case ArS.Init{c, f, h}:
      False{}
    case ArS.Begin{n}:
      False{}
    case ArS.Line{t}:
      False{}
    case ArS.Finish{n, c, t}:
      False{}
    case ArS.Log{st, d, w, v}:
      False{}
    case ArS.Flag{n, r}:
      True{}
    case ArS.SetMode{m}:
      False{}

def ar_is_begin(e: ArS.Ev) -> Bool:
  match e:
    case ArS.Init{c, f, h}:
      False{}
    case ArS.Begin{n}:
      True{}
    case ArS.Line{t}:
      False{}
    case ArS.Finish{n, c, t}:
      False{}
    case ArS.Log{st, d, w, v}:
      False{}
    case ArS.Flag{n, r}:
      False{}
    case ArS.SetMode{m}:
      False{}

def ar_took(r: ArS.Res) -> Bool:
  match r:
    case ArS.Took{s2, e, stop}:
      True{}
    case ArS.Refuse{t}:
      False{}

def ar_one(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

law metric_order_exact:
  for +a: ArD.Dec
  for +b: ArD.Dec
  for wa: {SD.Wf(a) == True{} : Bool}
  for wb: {SD.Wf(b) == True{} : Bool}
  {ArD.Dec.cmp(a, b) == SD.order(a, b) : Cmp}

def ar_flip(c: Cmp) -> Cmp:
  match c:
    case LT{}:
      GT{}
    case EQ{}:
      EQ{}
    case GT{}:
      LT{}

law metric_order_reverse:
  for +a: ArD.Dec
  for +b: ArD.Dec
  {ArD.Dec.cmp(b, a) == ar_flip(ArD.Dec.cmp(a, b)) : Cmp}

law metric_order_self:
  for +a: ArD.Dec
  {ArD.Dec.cmp(a, a) == EQ{} : Cmp}

law metric_order_example:
  {[ArD.Dec.cmp(ArD.Dec{False{}, [1n, 2n, 5n], 1n}, ArD.Dec{False{}, [1n, 3n], 0n}), ArD.Dec.cmp(ArD.Dec{False{}, [9n, 9n, 5n], 1n}, ArD.Dec{False{}, [1n, 0n, 0n], 0n}), ArD.Dec.cmp(ArD.Dec{True{}, [5n], 1n}, ArD.Dec{False{}, [], 0n}), ArD.Dec.cmp(ArD.Dec{True{}, [2n], 0n}, ArD.Dec{True{}, [1n, 5n], 1n}), ArD.Dec.cmp(ArD.Dec{False{}, [1n, 0n], 2n}, ArD.Dec{False{}, [1n], 1n}), ArD.Dec.cmp(ArD.Dec{True{}, [0n], 0n}, ArD.Dec{False{}, [], 0n})] == [LT{}, LT{}, LT{}, LT{}, EQ{}, EQ{}] : List<&2, Cmp>}

law metric_line_reads:
  for +p: ArL.Parts
  for ok: {SL.ok(p) == True{} : Bool}
  SL.Means(ArL.metric(SL.line(p)), p)

law metric_line_sound:
  for +s: String
  for +kv: ArL.Kv
  for got: {ArL.metric(s) == Some{kv} : Maybe<&2, ArL.Kv>}
  exs p: ArL.Parts
  {SL.line(p) == s : String} & {SL.ok(p) == True{} : Bool}

law metric_print_round_trip:
  for +name: String
  for +d: ArD.Dec
  for okn: {Bool.and(SL.nonempty(name), SL.all_name(name)) == True{} : Bool}
  for c: {SD.Canon(d) == True{} : Bool}
  for fit: {Nat.is_le(SL.dlen(ArD.Dec.ds(d)), 15n) == True{} : Bool}
  {ArL.metric(String.append("METRIC ", String.append(name, SCon{'=', ArD.show(d)}))) == Some{ArL.Kv{name, d}} : Maybe<&2, ArL.Kv>}

def ar_value_text(p: ArL.Parts) -> String:
  match p:
    case ArL.Parts{sp, name, neg, int, frac, trail}:
      SL.spell_sign(neg, SL.spell_ds(int, SL.spell_frac(frac, "")))

def ar_some_nz(ds: List<&2, Nat>) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> t:
      Bool.or(Nat.is_ne(d, 0n), ar_some_nz(t))

def ar_int_canon(int: List<&2, Nat>) -> Bool:
  match int:
    case Nil{}:
      False{}
    case d <> t:
      match d:
        case 0n:
          match t:
            case Nil{}:
              True{}
            case e <> u:
              False{}
        case 1n+k:
          True{}

def ar_frac_canon(frac: Maybe<&2, List<&2, Nat>>) -> Bool:
  match frac:
    case None{}:
      True{}
    case Some{fs}:
      SD.last_nz(fs)

def ar_canon_parts(p: ArL.Parts) -> Bool:
  match p:
    case ArL.Parts{sp, name, neg, +int, +frac, trail}:
      Bool.and(Bool.and(SL.nonempty_ds(int), SD.digits_ok(int)), Bool.and(SL.frac_ok(frac), Bool.and(ar_int_canon(int), Bool.and(ar_frac_canon(frac), Bool.or(Bool.not(neg), ar_some_nz(List.append(&2, Nat, int, SL.frac_of(frac))))))))

law metric_print_canonical:
  for +d: ArD.Dec
  for c: {SD.Canon(d) == True{} : Bool}
  exs p: ArL.Parts
  {ArD.show(d) == ar_value_text(p) : String} & {ar_canon_parts(p) == True{} : Bool} & {SD.same(d, SL.raw(p)) == True{} : Bool}

law metric_line_example:
  {[ArL.metric("METRIC ms=-0012.500 "), ArL.metric("METRIC\tp.x-1=0.0050\r"), ArL.metric("METRIC ms=-0.000"), ArL.metric("METRIC ms=1."), ArL.metric("METRICms=1"), ArL.metric("METRIC ms=1 x"), ArL.metric("METRIC ms=1234567890123456"), ArL.metric("METRIC ms=1e3"), ArL.metric("total: 3")] == [Some{ArL.Kv{"ms", ArD.Dec{True{}, [1n, 2n, 5n], 1n}}}, Some{ArL.Kv{"p.x-1", ArD.Dec{False{}, [5n], 3n}}}, Some{ArL.Kv{"ms", ArD.Dec{False{}, [], 0n}}}, None{}, None{}, None{}, None{}, None{}, None{}] : List<&2, Maybe<&2, ArL.Kv>>}

def ar_pick(b: Bool, x: Maybe<&2, ArD.Dec>, y: Maybe<&2, ArD.Dec>) -> Maybe<&2, ArD.Dec>:
  match b:
    case True{}:
      x
    case False{}:
      y

law metric_last_wins:
  for +kvs: List<&2, ArL.Kv>
  for +n: String
  for +d: ArD.Dec
  for +x: String
  {ArS.lookup(ArS.put(kvs, n, d), x) == ar_pick(String.eq(n, x), Some{d}, ArS.lookup(kvs, x)) : Maybe<&2, ArD.Dec>}

def ar_running(s: ArS.St) -> Bool:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          False{}
        case Some{ArS.Pend{id, kvs, fin}}:
          Bool.not(ar_ended(fin))

law output_needs_run:
  for +s: ArS.St
  for +t: String
  for +neg: Bool
  for +code: Nat
  for +timeout: Bool
  for idle: {ar_running(s) == False{} : Bool}
  {[ArP.step(s, ArS.Line{t}), ArP.step(s, ArS.Finish{neg, code, timeout})] == [ArS.Refuse{"autoresearch: no run is in progress"}, ArS.Refuse{"autoresearch: no run is in progress"}] : List<&2, ArS.Res>}

law keep_needs_pass:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Log{ArS.Keep{}, desc, why, devs}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {ar_fin(s) == Some{True{}} : Maybe<&2, Bool>}

law crash_needs_failure:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Log{ArS.Crash{}, desc, why, devs}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {ar_fin(s) == Some{False{}} : Maybe<&2, Bool>}

law checks_need_pass:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Log{ArS.Checks{}, desc, why, devs}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {ar_fin(s) == Some{True{}} : Maybe<&2, Bool>}

def ar_log_refusal(s: ArS.St) -> String:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match pend:
        case None{}:
          "autoresearch.log: no run to log; call autoresearch.run() first"
        case Some{p}:
          "autoresearch.log: the run has not finished"

law log_needs_pending:
  for +s: ArS.St
  for +st: ArS.Status
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for no: {ar_fin(s) == None{} : Maybe<&2, Bool>}
  {ArP.step(s, ArS.Log{st, desc, why, devs}) == ArS.Refuse{ar_log_refusal(s)} : ArS.Res}

def ar_keep_beats.m(m: Maybe<&2, ArD.Dec>, +dir: ArS.Dir, runs: List<&2, ArS.Row>, +seg: Nat) -> Type:
  match m:
    case None{}:
      Empty
    case Some{+x}:
      {SG.all_beaten(~ArD.Dec.cmp, dir, x, runs, seg) == True{} : Bool}

def ar_keep_beats(s: ArS.St) -> Type:
  match s:
    case ArS.St{cfg, +seg, mode, runs, pend}:
      match cfg:
        case None{}:
          Empty
        case Some{+c}:
          match pend:
            case None{}:
              Empty
            case Some{ArS.Pend{id, kvs, fin}}:
              ar_keep_beats.m(ArS.lookup(kvs, ArS.Cfg.metric(c)), ArS.Cfg.dir(c), runs, seg)

law keep_is_better:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Log{ArS.Keep{}, desc, why, devs}) == ArS.Took{s2, eff, stop} : ArS.Res}
  ar_keep_beats(s)

def ar_justified(w: Maybe<&2, String>) -> Bool:
  match w:
    case None{}:
      False{}
    case Some{t}:
      SL.nonempty(t)

law keep_needs_justification:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Log{ArS.Keep{}, desc, why, devs}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {Bool.or(Nat.is_eq(devs, 0n), ar_justified(why)) == True{} : Bool}

def ar_logged(s: ArS.St, st: ArS.Status, desc: String, s2: ArS.St) -> Type:
  match s:
    case ArS.St{+c, +seg, mode, runs, pend}:
      match pend:
        case None{}:
          Empty
        case Some{p}:
          {ar_runs(s2) == ArS.snoc(runs, [ar_row(c, seg, p, Some{st}, desc)]) : List<&2, ArS.Row>} & {ar_pend(s2) == None{} : Maybe<&2, ArS.Pend>} & {ar_cfg(s2) == c : Maybe<&2, ArS.Cfg>} & {ar_seg(s2) == seg : Nat}

def ar_accepts(+s: ArS.St, st: ArS.Status, desc: String, r: ArS.Res, eff: ArS.Eff) -> Type:
  match r:
    case ArS.Took{s2, e, stop}:
      {e == eff : ArS.Eff} & ar_logged(s, st, desc, s2)
    case ArS.Refuse{t}:
      Empty

law keep_accepted:
  for +s: ArS.St
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for fin: {ar_fin(s) == Some{True{}} : Maybe<&2, Bool>}
  for beats: ar_keep_beats(s)
  for just: {Bool.or(Nat.is_eq(devs, 0n), ar_justified(why)) == True{} : Bool}
  ar_accepts(s, ArS.Keep{}, desc, ArP.step(s, ArS.Log{ArS.Keep{}, desc, why, devs}), ArS.Commit{})

def ar_log_allowed(fin: Maybe<&2, Bool>, st: ArS.Status) -> Bool:
  match fin:
    case None{}:
      False{}
    case Some{p}:
      match st:
        case ArS.Keep{}:
          False{}
        case ArS.Discard{}:
          True{}
        case ArS.Crash{}:
          Bool.not(p)
        case ArS.Checks{}:
          p

law log_accepted:
  for +s: ArS.St
  for +st: ArS.Status
  for +desc: String
  for +why: Maybe<&2, String>
  for +devs: Nat
  for ok: {ar_log_allowed(ar_fin(s), st) == True{} : Bool}
  ar_accepts(s, st, desc, ArP.step(s, ArS.Log{st, desc, why, devs}), ArS.Reset{})

def ar_effect(e: ArS.Ev) -> ArS.Eff:
  match e:
    case ArS.Init{c, f, h}:
      ArS.Nothing{}
    case ArS.Begin{n}:
      ArS.Nothing{}
    case ArS.Line{t}:
      ArS.Nothing{}
    case ArS.Finish{n, c, t}:
      ArS.Nothing{}
    case ArS.Log{st, d, w, v}:
      match st:
        case ArS.Keep{}:
          ArS.Commit{}
        case ArS.Discard{}:
          ArS.Reset{}
        case ArS.Crash{}:
          ArS.Reset{}
        case ArS.Checks{}:
          ArS.Reset{}
    case ArS.Flag{n, r}:
      ArS.Nothing{}
    case ArS.SetMode{m}:
      ArS.Nothing{}

law effect_matches_status:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  {eff == ar_effect(e) : ArS.Eff}

def ar_capped.max(m: Maybe<&2, Nat>, +n: Nat) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{k}:
      Nat.is_le(k, n)

def ar_capped(c: Maybe<&2, ArS.Cfg>, +n: Nat) -> Bool:
  match c:
    case None{}:
      False{}
    case Some{k}:
      ar_capped.max(ArS.Cfg.max(k), n)

def ar_mode_after(e: ArS.Ev, stop: Bool, mode: ArS.Mode) -> ArS.Mode:
  match e:
    case ArS.Init{c, f, h}:
      ArS.On{}
    case ArS.Begin{n}:
      mode
    case ArS.Line{t}:
      mode
    case ArS.Finish{n, c, t}:
      mode
    case ArS.Log{st, d, w, v}:
      match stop:
        case True{}:
          ArS.Off{}
        case False{}:
          mode
    case ArS.Flag{n, r}:
      mode
    case ArS.SetMode{m}:
      m

law cap_stops:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  {stop == Bool.and(ar_is_log(e), ar_capped(ar_cfg(s2), ArS.St.logged(s2))) : Bool} & {ar_mode(s2) == ar_mode_after(e, stop, ar_mode(s)) : ArS.Mode}

def ar_no_cfg(s: ArS.St) -> Bool:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      match c:
        case None{}:
          True{}
        case Some{k}:
          False{}

law init_needs_harness:
  for +s: ArS.St
  for +c: ArS.Cfg
  for +fresh: Bool
  for +harness: Bool
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Init{c, fresh, harness}) == ArS.Took{s2, eff, stop} : ArS.Res}
  for new: {Bool.or(ar_no_cfg(s), fresh) == True{} : Bool}
  {harness == True{} : Bool}

def ar_cap_ok(m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{n}:
      Nat.is_ne(n, 0n)

def ar_bump(s: ArS.St, e: ArS.Ev) -> Nat:
  match e:
    case ArS.Init{c, f, h}:
      match f:
        case True{}:
          ar_one(Bool.not(ar_no_cfg(s)))
        case False{}:
          0n
    case ArS.Begin{n}:
      0n
    case ArS.Line{t}:
      0n
    case ArS.Finish{n, c, t}:
      0n
    case ArS.Log{st, d, w, v}:
      0n
    case ArS.Flag{n, r}:
      0n
    case ArS.SetMode{m}:
      0n

def ar_dir_eq(a: ArS.Dir, b: ArS.Dir) -> Bool:
  match a b:
    case ArS.Lower{} ArS.Lower{}:
      True{}
    case ArS.Lower{} ArS.Higher{}:
      False{}
    case ArS.Higher{} ArS.Lower{}:
      False{}
    case ArS.Higher{} ArS.Higher{}:
      True{}

law init_keeps_metric:
  for +s: ArS.St
  for +o: ArS.Cfg
  for +c: ArS.Cfg
  for +harness: Bool
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for old: {ar_cfg(s) == Some{o} : Maybe<&2, ArS.Cfg>}
  for ok: {ArP.step(s, ArS.Init{c, False{}, harness}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {Bool.and(String.eq(ArS.Cfg.metric(o), ArS.Cfg.metric(c)), ar_dir_eq(ArS.Cfg.dir(o), ArS.Cfg.dir(c))) == True{} : Bool}

law segment_monotone:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  {ar_seg(s2) == Nat.add(ar_seg(s), ar_bump(s, e)) : Nat}

def ar_flagged.at(r: ArS.Row, +id: Nat) -> Bool:
  match r:
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc}:
      Bool.and(Nat.is_eq(i, id), fl)

def ar_flagged(rs: List<&2, ArS.Row>, +id: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> t:
      Bool.or(ar_flagged.at(r, id), ar_flagged(t, id))

def ar_logged_id.at(r: ArS.Row, +id: Nat) -> Bool:
  match r:
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc}:
      Bool.and(Nat.is_eq(i, id), ArS.has(st))

def ar_logged_id(rs: List<&2, ArS.Row>, +id: Nat) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> t:
      Bool.or(ar_logged_id.at(r, id), ar_logged_id(t, id))

law flag_monotone:
  for +s: ArS.St
  for +e: ArS.Ev
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for +id: Nat
  for ok: {ArP.step(s, e) == ArS.Took{s2, eff, stop} : ArS.Res}
  for was: {ar_flagged(ar_runs(s), id) == True{} : Bool}
  {ar_flagged(ar_runs(s2), id) == True{} : Bool}

law flag_marks:
  for +s: ArS.St
  for +n: Nat
  for +reason: String
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Flag{n, reason}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {Bool.and(SL.nonempty(reason), Bool.and(ar_logged_id(ar_runs(s), n), ar_flagged(ar_runs(s2), n))) == True{} : Bool}

def ar_unflag.rows(rs: List<&2, ArS.Row>) -> List<&2, ArS.Row>:
  match rs:
    case Nil{}:
      Nil{}
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc} <> t:
      match fl:
        case True{}:
          ar_unflag.rows(t)
        case False{}:
          ArS.Row{i, sg, st, m, ms, ps, fn, False{}, desc} <> ar_unflag.rows(t)

def ar_unflag(s: ArS.St) -> ArS.St:
  match s:
    case ArS.St{c, seg, mode, runs, pend}:
      ArS.St{c, seg, mode, ar_unflag.rows(runs), pend}

law flagged_excluded:
  for +s: ArS.St
  {(ArS.St.baseline(s), (ArS.St.best(s), ArT.St.confidence(s))) == (ArS.St.baseline(ar_unflag(s)), (ArS.St.best(ar_unflag(s)), ArT.St.confidence(ar_unflag(s)))) : Maybe<&2, ArD.Dec> & Maybe<&2, ArD.Dec> & Maybe<&2, Nat>}

def ar_counted.at(r: ArS.Row, +seg: Nat) -> Nat:
  match r:
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc}:
      ar_one(Bool.and(Nat.is_eq(sg, seg), Bool.and(ArS.has(st), Bool.and(Bool.not(fl), Maybe.is_some(&2, ArD.Dec, m)))))

def ar_counted(rs: List<&2, ArS.Row>, +seg: Nat) -> Nat:
  match rs:
    case Nil{}:
      0n
    case r <> t:
      Nat.add(ar_counted.at(r, seg), ar_counted(t, seg))

law confidence_none_below_3:
  for +s: ArS.St
  for few: {Nat.is_lt(ar_counted(ar_runs(s), ar_seg(s)), 3n) == True{} : Bool}
  {ArT.St.confidence(s) == None{} : Maybe<&2, Nat>}

def ar_vals.at(ok: Bool, m: Maybe<&2, ArD.Dec>, r: List<&2, ArD.Dec>) -> List<&2, ArD.Dec>:
  match ok:
    case False{}:
      r
    case True{}:
      match m:
        case None{}:
          r
        case Some{x}:
          x <> r

def ar_vals(rs: List<&2, ArS.Row>, +seg: Nat) -> List<&2, ArD.Dec>:
  match rs:
    case Nil{}:
      Nil{}
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc} <> t:
      ar_vals.at(Bool.and(Nat.is_eq(sg, seg), Bool.and(ArS.has(st), Bool.not(fl))), m, ar_vals(t, seg))

def ar_mwf(m: Maybe<&2, ArD.Dec>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{d}:
      SD.Wf(d)

def ar_rows_wf(rs: List<&2, ArS.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case ArS.Row{i, sg, st, m, ms, ps, fn, fl, desc} <> t:
      Bool.and(ar_mwf(m), ar_rows_wf(t))

law confidence_exact:
  for +s: ArS.St
  for wf: {ar_rows_wf(ar_runs(s)) == True{} : Bool}
  {ArT.St.confidence(s) == SS.confidence(ar_vals(ar_runs(s), ar_seg(s)), ArS.St.baseline(s), ArS.St.best(s)) : Maybe<&2, Nat>}

def ar_put(kvs: List<&2, ArL.Kv>, m: Maybe<&2, ArL.Kv>) -> List<&2, ArL.Kv>:
  match m:
    case None{}:
      kvs
    case Some{ArL.Kv{n, d}}:
      ArS.put(kvs, n, d)

law line_sets_metric:
  for +c: Maybe<&2, ArS.Cfg>
  for +seg: Nat
  for +mode: ArS.Mode
  for +runs: List<&2, ArS.Row>
  for +id: Nat
  for +kvs: List<&2, ArL.Kv>
  for +t: String
  {ArP.step(ArS.St{c, seg, mode, runs, Some{ArS.Pend{id, kvs, None{}}}}, ArS.Line{t}) == ArS.Took{ArS.St{c, seg, mode, runs, Some{ArS.Pend{id, ar_put(kvs, ArL.metric(t)), None{}}}}, ArS.Nothing{}, False{}} : ArS.Res}

law init_sets:
  for +s: ArS.St
  for +c: ArS.Cfg
  for +fresh: Bool
  for +harness: Bool
  for +s2: ArS.St
  for +eff: ArS.Eff
  for +stop: Bool
  for ok: {ArP.step(s, ArS.Init{c, fresh, harness}) == ArS.Took{s2, eff, stop} : ArS.Res}
  {Bool.and(Bool.and(SL.nonempty(ArS.Cfg.metric(c)), SL.all_name(ArS.Cfg.metric(c))), ar_cap_ok(ArS.Cfg.max(c))) == True{} : Bool} & {s2 == ArS.St{Some{c}, Nat.add(ar_seg(s), ar_bump(s, ArS.Init{c, fresh, harness})), ArS.On{}, ArS.snoc(ar_runs(s), ar_gone(s)), None{}} : ArS.St}

law step_refines_spec:
  for +s: ArS.St
  for +e: ArS.Ev
  {ArP.step(s, e) == SP.step(~ArD.Dec.cmp, ~ArL.metric, ~ArD.show, s, e) : ArS.Res}
