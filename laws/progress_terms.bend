import Base
import ../bend/progress.bend as Pr
import ../bend/child.bend as Ch

def At(+x: Nat, +xs: List<&2, Nat>) -> Type:
  &a: List<&2, Nat> -> &b: List<&2, Nat> -> {xs == List.append(&2, Nat, a, x <> b) : List<&2, Nat>}

def pt_segs(ps: List<&2, Pr.Peek>) -> List<&2, List<&2, Nat>>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      match p:
        case Pr.Peek{seg, dt}:
          seg <> pt_segs(rest)

law progress_in_at:
  for +a: List<&2, Nat>
  for +x: Nat
  for +b: List<&2, Nat>
  Pr.In(x, List.append(&2, Nat, a, x <> b)) & {Pr.mem(x, List.append(&2, Nat, a, x <> b)) == True{} : Bool}

law progress_in_only_at:
  for +x: Nat
  for +xs: List<&2, Nat>
  (Pr.In(x, xs) -> At(x, xs)) & ({Pr.mem(x, xs) == True{} : Bool} -> At(x, xs))

law progress_within_exact:
  for +x: Nat
  for +a: List<&2, Nat>
  for +b: List<&2, Nat>
  for +s: List<&2, Nat>
  Pr.Within(Nil{}, s) & (((Pr.Within([x], s) -> Pr.In(x, s)) & (Pr.In(x, s) -> Pr.Within([x], s))) & ((Pr.Within(List.append(&2, Nat, a, b), s) -> (Pr.Within(a, s) & Pr.Within(b, s))) & ((Pr.Within(a, s) & Pr.Within(b, s)) -> Pr.Within(List.append(&2, Nat, a, b), s))))

law progress_repeats_flat:
  for +segs: List<&2, List<&2, Nat>>
  for +ps: List<&2, Pr.Peek>
  for +hist: List<&2, Nat>
  ((Pr.Repeats(segs, hist) -> Pr.Within(List.concat(&2, Nat, segs), hist)) & (Pr.Within(List.concat(&2, Nat, segs), hist) -> Pr.Repeats(segs, hist))) & ((Pr.Loops(ps, hist) -> Pr.Within(List.concat(&2, Nat, pt_segs(ps)), hist)) & (Pr.Within(List.concat(&2, Nat, pt_segs(ps)), hist) -> Pr.Loops(ps, hist)))

law progress_run_stays:
  for +segs: List<&2, List<&2, Nat>>
  for +cap: Nat
  for +hist: List<&2, Nat>
  for +g: Pr.Run
  for +s: Nat
  {Pr.run(Nil{}, cap, hist, g) == g : Pr.Run} & {Pr.run(segs, cap, hist, Pr.Stop{s}) == Pr.Stop{s} : Pr.Run}

law progress_run_new_work_clears:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  for +x: Nat
  for fresh: {Pr.mem(x, hist) == False{} : Bool}
  for news: Pr.In(x, seg)
  {Pr.run(seg <> segs, cap, hist, Pr.Go{s}) == Pr.run(segs, cap, List.append(&2, Nat, hist, seg), Pr.Go{0n}) : Pr.Run}

law progress_run_repeat_counts:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  for within: Pr.Within(seg, hist)
  for below: {Nat.is_lt(1n+s, Nat.add(cap, cap)) == True{} : Bool}
  for other: {Nat.is_eq(cap, 1n+s) == False{} : Bool}
  {Pr.run(seg <> segs, cap, hist, Pr.Go{s}) == Pr.run(segs, cap, List.append(&2, Nat, hist, seg), Pr.Go{1n+s}) : Pr.Run}

law progress_run_repeat_steers:
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  for within: Pr.Within(seg, hist)
  {Pr.run(seg <> segs, 1n+s, hist, Pr.Go{s}) == Pr.run(segs, 1n+s, List.append(&2, Nat, hist, seg), Pr.Steer{1n+s}) : Pr.Run}

law progress_run_steer_goes_on:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  {Pr.run(seg <> segs, cap, hist, Pr.Steer{s}) == Pr.run(seg <> segs, cap, hist, Pr.Go{s}) : Pr.Run}

law progress_run_repeat_stops:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  for within: Pr.Within(seg, hist)
  for reach: {Nat.is_le(Nat.add(cap, cap), 1n+s) == True{} : Bool}
  {Pr.run(seg <> segs, cap, hist, Pr.Go{s}) == Pr.Stop{1n+s} : Pr.Run}

law progress_watch_stays:
  for +ps: List<&2, Pr.Peek>
  for +cfg: Ch.Cfg
  for +hist: List<&2, Nat>
  for +v: Ch.Next
  for +k: Ch.Report
  {Pr.watch(Nil{}, cfg, hist, v) == v : Ch.Next} & {Pr.watch(ps, cfg, hist, Ch.Owe{k}) == Ch.Owe{k} : Ch.Next} & {Pr.watch(ps, cfg, hist, Ch.Quiet{}) == Ch.Quiet{} : Ch.Next}

law progress_watch_new_work_restarts:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +dt: Nat
  for +ps: List<&2, Pr.Peek>
  for +x: Nat
  for fresh: {Pr.mem(x, hist) == False{} : Bool}
  for news: Pr.In(x, seg)
  for tok: {Ch.W.tok(w) == Some{Pr.work(hist)} : Maybe<&2, Nat>}
  {Pr.watch(Pr.Peek{seg, dt} <> ps, cfg, hist, Ch.Watch{w}) == Pr.watch(ps, cfg, List.append(&2, Nat, hist, seg), Ch.Watch{Ch.W.fresh(cfg, Some{Pr.work(List.append(&2, Nat, hist, seg))})}) : Ch.Next}

law progress_watch_repeat_keeps_token:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +dt: Nat
  for +ps: List<&2, Pr.Peek>
  for within: Pr.Within(seg, hist)
  {Pr.watch(Pr.Peek{seg, dt} <> ps, cfg, hist, Ch.Watch{w}) == Pr.watch(ps, cfg, List.append(&2, Nat, hist, seg), Ch.look(cfg, w, 1n+dt, Ch.Busy{Some{Pr.work(hist)}})) : Ch.Next}

def run_spec(segs: List<&2, List<&2, Nat>>, +cap: Nat, +hist: List<&2, Nat>, g: Pr.Run) -> Pr.Run:
  match segs:
    case Nil{}:
      g
    case +seg <> rest:
      match g:
        case Pr.Go{s}:
          run_spec(rest, cap, List.append(&2, Nat, hist, seg), Pr.check(cap, s, Pr.grew(hist, seg)))
        case Pr.Stop{s}:
          Pr.Stop{s}
        case Pr.Steer{s}:
          run_spec(rest, cap, List.append(&2, Nat, hist, seg), Pr.check(cap, s, Pr.grew(hist, seg)))

def mem_spec(+x: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case h <> t:
      Bool.or(Nat.is_eq(h, x), mem_spec(x, t))

def stalls_spec(g: Pr.Run) -> Nat:
  match g:
    case Pr.Go{s}:
      s
    case Pr.Stop{s}:
      s
    case Pr.Steer{s}:
      s

def watch_spec.at(+cfg: Ch.Cfg, t: Nat, +dt: Nat, x: Ch.Next) -> Ch.Next:
  match x:
    case Ch.Watch{w}:
      Ch.look(cfg, w, 1n+dt, Ch.Busy{Some{t}})
    case Ch.Owe{k}:
      Ch.Owe{k}
    case Ch.Quiet{}:
      Ch.Quiet{}

def watch_spec(ps: List<&2, Pr.Peek>, +cfg: Ch.Cfg, +hist: List<&2, Nat>, x: Ch.Next) -> Ch.Next:
  match ps:
    case Nil{}:
      x
    case p <> rest:
      match p:
        case Pr.Peek{+seg, +dt}:
          watch_spec(rest, cfg, List.append(&2, Nat, hist, seg), watch_spec.at(cfg, Pr.work(List.append(&2, Nat, hist, seg)), dt, x))

law progress_terms_exact:
  for +x: Nat
  for +xs: List<&2, Nat>
  for +g: Pr.Run
  for +segs: List<&2, List<&2, Nat>>
  for +cap: Nat
  for +hist: List<&2, Nat>
  for +ps: List<&2, Pr.Peek>
  for +cfg: Ch.Cfg
  for +v: Ch.Next
  {Pr.mem(x, xs) == mem_spec(x, xs) : Bool} & {Pr.Run.stalls(g) == stalls_spec(g) : Nat} & {Pr.run(segs, cap, hist, g) == run_spec(segs, cap, hist, g) : Pr.Run} & {Pr.watch(ps, cfg, hist, v) == watch_spec(ps, cfg, hist, v) : Ch.Next}
