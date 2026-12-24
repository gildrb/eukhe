import Base
import ../bend/child.bend as Ch
import ../bend/ffi_progress.bend as FPr
import ../bend/wire.bend as Wr
import ../bend/progress.bend as Pr
import ./base.bend as LawsBase

law child_repeat_is_no_work:
  for +seen: List<&2, Nat>
  for +loop: List<&2, Nat>
  for within: Pr.Within(loop, seen)
  {Pr.work(List.append(&2, Nat, seen, loop)) == Pr.work(seen) : Nat}

law child_loop_is_a_stall:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +hist: List<&2, Nat>
  for p: Pr.Peek
  for +ps: List<&2, Pr.Peek>
  for loops: Pr.Loops(p <> ps, hist)
  for tok: {Ch.W.tok(w) == Some{Pr.work(hist)} : Maybe<&2, Nat>}
  for long: {Nat.is_le(Ch.W.left(w), List.length(&2, Pr.Peek, p <> ps)) == True{} : Bool}
  {Ch.Next.watching(Pr.watch(p <> ps, cfg, hist, Ch.Watch{w})) == False{} : Bool}

law child_new_work_is_progress:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +seen: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +x: Nat
  for fresh: {Pr.mem(x, seen) == False{} : Bool}
  for news: Pr.In(x, seg)
  for tok: {Ch.W.tok(w) == Some{Pr.work(seen)} : Maybe<&2, Nat>}
  {Ch.look(cfg, w, e, Ch.Busy{Some{Pr.work(List.append(&2, Nat, seen, seg))}}) == Ch.Watch{Ch.W.fresh(cfg, Some{Pr.work(List.append(&2, Nat, seen, seg))})} : Ch.Next}

law auto_stops_without_progress:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +segs: List<&2, List<&2, Nat>>
  for repeats: Pr.Repeats(seg <> segs, hist)
  for long: {Nat.is_le(Nat.add(cap, cap), List.length(&2, List<&2, Nat>, seg <> segs)) == True{} : Bool}
  exs n: Nat
  {Pr.run(seg <> segs, cap, hist, Pr.Go{s}) == Pr.Stop{n} : Pr.Run}

law auto_progress_continues:
  for +cap: Nat
  for +s: Nat
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +x: Nat
  for fresh: {Pr.mem(x, hist) == False{} : Bool}
  for news: Pr.In(x, seg)
  {Pr.check(cap, s, Pr.grew(hist, seg)) == Pr.Go{0n} : Pr.Run}

law work_counts_new_acts:
  for +xs: List<&2, Nat>
  for +x: Nat
  for fresh: {Pr.mem(x, xs) == False{} : Bool}
  {Pr.work(Nil{}) == 0n : Nat} & {Pr.work(List.append(&2, Nat, xs, [x])) == 1n+Pr.work(xs) : Nat}

law auto_new_act_counts:
  for +hist: List<&2, Nat>
  for +seg: List<&2, Nat>
  for +x: Nat
  for fresh: {Pr.mem(x, hist) == False{} : Bool}
  for news: Pr.In(x, seg)
  {Nat.is_lt(Pr.work(hist), Pr.work(List.append(&2, Nat, hist, seg))) == True{} : Bool}

law auto_judge_held:
  for +u: Nat
  for +cap: Nat
  for p: Maybe<&2, Pr.Prior>
  for +work: Nat
  {Nat.is_le(Pr.Run.stalls(Pr.judge(1n+u, cap, p, work)), 1n+u) == True{} : Bool}

def wire_prior_fits(p: Maybe<&2, Pr.Prior>) -> Bool:
  match p:
    case None{}:
      True{}
    case Some{x}:
      match x:
        case Pr.Prior{s, w}:
          Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(w))

law auto_entry:
  for +t: Nat
  for +cap: Nat
  for +p: Maybe<&2, Pr.Prior>
  for +work: Nat
  for ht: {LawsBase.wire_fits(t) == True{} : Bool}
  for hc: {LawsBase.wire_fits(cap) == True{} : Bool}
  for hp: {wire_prior_fits(p) == True{} : Bool}
  for hw: {LawsBase.wire_fits(work) == True{} : Bool}
  {FPr.ffi(FPr.put_req(t, cap, p, work)) == FPr.put_run(Pr.judge(t, cap, p, work), "") : String}

type gs.Req is Data:
  gs.Req{t: Nat, cap: Nat, p: Maybe<&2, Pr.Prior>, work: Nat}

def gs_spell_prior(p: Maybe<&2, Pr.Prior>, rest: String) -> String:
  match p:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      match x:
        case Pr.Prior{s, w}:
          Wr.put_nat(1n, Wr.put_nat(s, Wr.put_nat(w, rest)))

def gs_spell_req(q: gs.Req) -> String:
  match q:
    case gs.Req{t, cap, p, work}:
      Wr.put_nat(t, Wr.put_nat(cap, gs_spell_prior(p, Wr.put_nat(work, ""))))

def gs_reply(tag: Nat, stalls: Nat) -> String:
  Wr.put_nat(tag, Wr.put_nat(stalls, ""))

def gs_fits(q: gs.Req) -> Bool:
  match q:
    case gs.Req{t, cap, p, work}:
      Bool.and(LawsBase.wire_fits(t), Bool.and(LawsBase.wire_fits(cap), Bool.and(wire_prior_fits(p), LawsBase.wire_fits(work))))

law auto_entry_first_check:
  for +t: Nat
  for +cap: Nat
  for +work: Nat
  for h: {gs_fits(gs.Req{t, cap, None{}, work}) == True{} : Bool}
  {FPr.ffi(gs_spell_req(gs.Req{t, cap, None{}, work})) == gs_reply(0n, 0n) : String}

law auto_entry_new_work:
  for +t: Nat
  for +cap: Nat
  for +s: Nat
  for +w: Nat
  for +work: Nat
  for h: {gs_fits(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work}) == True{} : Bool}
  for grew: {Nat.is_lt(w, work) == True{} : Bool}
  {FPr.ffi(gs_spell_req(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work})) == gs_reply(0n, 0n) : String}

law auto_entry_stall_goes:
  for +t: Nat
  for +cap: Nat
  for +s: Nat
  for +w: Nat
  for +work: Nat
  for h: {gs_fits(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work}) == True{} : Bool}
  for same: {Nat.is_lt(w, work) == False{} : Bool}
  for below: {Nat.is_lt(s, t) == True{} : Bool}
  for under: {Nat.is_lt(1n+s, Nat.add(cap, cap)) == True{} : Bool}
  for other: {Nat.is_eq(cap, 1n+s) == False{} : Bool}
  {FPr.ffi(gs_spell_req(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work})) == gs_reply(0n, 1n+s) : String}

law auto_entry_stall_steers:
  for +t: Nat
  for +s: Nat
  for +w: Nat
  for +work: Nat
  for h: {gs_fits(gs.Req{t, 1n+s, Some{Pr.Prior{s, w}}, work}) == True{} : Bool}
  for same: {Nat.is_lt(w, work) == False{} : Bool}
  for below: {Nat.is_lt(s, t) == True{} : Bool}
  {FPr.ffi(gs_spell_req(gs.Req{t, 1n+s, Some{Pr.Prior{s, w}}, work})) == gs_reply(2n, 1n+s) : String}

law auto_entry_stall_stops:
  for +t: Nat
  for +cap: Nat
  for +s: Nat
  for +w: Nat
  for +work: Nat
  for h: {gs_fits(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work}) == True{} : Bool}
  for same: {Nat.is_lt(w, work) == False{} : Bool}
  for below: {Nat.is_lt(s, t) == True{} : Bool}
  for reached: {Nat.is_le(Nat.add(cap, cap), 1n+s) == True{} : Bool}
  {FPr.ffi(gs_spell_req(gs.Req{t, cap, Some{Pr.Prior{s, w}}, work})) == gs_reply(1n, 1n+s) : String}

law auto_entry_reads_only_requests:
  for +s: String
  for other: {String.eq(FPr.ffi(s), Wr.err("progress: malformed request")) == False{} : Bool}
  exs q: gs.Req
  {(s, gs_fits(q)) == (gs_spell_req(q), True{}) : String & Bool}

law auto_entry_example:
  {[FPr.ffi("100,3,0,5,"), FPr.ffi("100,3,1,2,5,5,"), FPr.ffi("100,3,1,3,5,5,"), FPr.ffi("100,3,1,5,5,5,"), FPr.ffi("100,3,1,2,5,6,"), FPr.ffi("100,3,2,5,"), FPr.ffi("100,3,0,5,x")] == ["0,0,", "2,3,", "0,4,", "1,6,", "0,0,", Wr.err("progress: malformed request"), Wr.err("progress: malformed request")] : List<&2, String>}

law auto_req_fits_example:
  {[gs_fits(gs.Req{5n, 3n, None{}, 5n}), gs_fits(gs.Req{5n, 3n, Some{Pr.Prior{2n, 5n}}, 5n})] == [True{}, True{}] : List<&2, Bool>}

def gj_stall.go(steer: Bool, n: Nat) -> Pr.Run:
  match steer:
    case True{}:
      Pr.Steer{n}
    case False{}:
      Pr.Go{n}

def gj_stall.at(stop: Bool, steer: Bool, n: Nat) -> Pr.Run:
  match stop:
    case True{}:
      Pr.Stop{n}
    case False{}:
      gj_stall.go(steer, n)

def gj_stall(+cap: Nat, +n: Nat) -> Pr.Run:
  gj_stall.at(Nat.is_le(Nat.add(cap, cap), 1n+n), Nat.is_eq(cap, 1n+n), 1n+n)

def gj_grew(grew: Bool, +cap: Nat, +n: Nat) -> Pr.Run:
  match grew:
    case True{}:
      Pr.Go{0n}
    case False{}:
      gj_stall(cap, n)

def gj_pred(t: Nat) -> Nat:
  match t:
    case 0n:
      0n
    case 1n+u:
      u

def gj_held.at(below: Bool, s: Nat, +t: Nat) -> Nat:
  match below:
    case True{}:
      s
    case False{}:
      gj_pred(t)

def gj_held(+t: Nat, +s: Nat) -> Nat:
  gj_held.at(Nat.is_lt(s, t), s, t)

def gj_spec(+t: Nat, +cap: Nat, p: Maybe<&2, Pr.Prior>, +work: Nat) -> Pr.Run:
  match p:
    case None{}:
      Pr.Go{0n}
    case Some{x}:
      match x:
        case Pr.Prior{+s, w}:
          gj_grew(Nat.is_lt(w, work), cap, gj_held(t, s))

law auto_judge_exact:
  for +t: Nat
  for +cap: Nat
  for +p: Maybe<&2, Pr.Prior>
  for +work: Nat
  {Pr.judge(t, cap, p, work) == gj_spec(t, cap, p, work) : Pr.Run}

def gc_same(b: Bool, +t: Nat, +cap: Nat, +s: Nat, +w: Nat, +work: Nat) -> Pr.Run:
  match b:
    case True{}:
      Pr.judge(t, cap, Some{Pr.Prior{s, w}}, work)
    case False{}:
      Pr.Go{0n}

def gc_spec(+t: Nat, +cap: Nat, m: Maybe<&2, Pr.Last>, +work: Nat) -> Pr.Run:
  match m:
    case None{}:
      Pr.Go{0n}
    case Some{x}:
      match x:
        case Pr.Last{r, s, w}:
          gc_same(r, t, cap, s, w, work)

law auto_compared_check:
  for +t: Nat
  for +cap: Nat
  for +m: Maybe<&2, Pr.Last>
  for +work: Nat
  {Pr.judge(t, cap, Pr.compared(m), work) == gc_spec(t, cap, m, work) : Pr.Run}
