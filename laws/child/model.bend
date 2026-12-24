import Base
import ../../bend/child.bend as Ch

law child_stalls_in_time:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +h: Ch.Hush
  for +hs: List<&2, Ch.Hush>
  for long: {Nat.is_le(Ch.W.left(w), List.length(&2, Ch.Hush, h <> hs)) == True{} : Bool}
  {Ch.Next.watching(Ch.hush(h <> hs, cfg, Ch.Watch{w})) == False{} : Bool}

law child_unreachable_in_time:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +d: Nat
  for +ds: List<&2, Nat>
  for long: {Nat.is_le(Ch.W.tries(w), List.length(&2, Nat, d <> ds)) == True{} : Bool}
  {Ch.Next.watching(Ch.hush(Ch.misses(d <> ds), cfg, Ch.Watch{w})) == False{} : Bool}

law child_clock_bounded:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +o: Ch.Obs
  for full: {Ch.within(cfg, Ch.Watch{w}) == True{} : Bool}
  {Ch.within(cfg, Ch.look(cfg, w, e, o)) == True{} : Bool}

law child_progress_is_not_a_stall:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +x: Nat
  for news: {Ch.moved(Ch.W.tok(w), Some{x}) == True{} : Bool}
  {Ch.look(cfg, w, e, Ch.Busy{Some{x}}) == Ch.Watch{Ch.W.fresh(cfg, Some{x})} : Ch.Next}

law child_first_token_is_progress:
  for +s: Nat
  for +f: Nat
  for +l: Nat
  for +n: Nat
  for +e: Nat
  for +x: Nat
  {Ch.look(Ch.Cfg{s, f}, Ch.W{None{}, l, n}, e, Ch.Busy{Some{x}}) == Ch.Watch{Ch.W{Some{x}, s, f}} : Ch.Next}

def ChildSpent(over: Bool, tok: Maybe<&2, Nat>, +l: Nat, +e: Nat, +n: Nat) -> Ch.Next:
  match over:
    case True{}:
      Ch.Owe{Ch.Stalled{}}
    case False{}:
      Ch.Watch{Ch.W{tok, Nat.sub(l, e), n}}

def ChildSpends(tok: Maybe<&2, Nat>, +l: Nat, +e: Nat, +n: Nat) -> Ch.Next:
  ChildSpent(Nat.is_le(l, e), tok, l, e, n)

law child_quiet_poll_spends_time:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  {Ch.look(cfg, w, e, Ch.Busy{Ch.W.tok(w)}) == ChildSpends(Ch.W.tok(w), Ch.W.left(w), e, Ch.Cfg.fails(cfg)) : Ch.Next}

law child_tokenless_poll_spends_time:
  for +s: Nat
  for +f: Nat
  for +tok: Maybe<&2, Nat>
  for +l: Nat
  for +n: Nat
  for +e: Nat
  {Ch.look(Ch.Cfg{s, f}, Ch.W{tok, l, n}, e, Ch.Busy{None{}}) == ChildSpends(tok, l, e, f) : Ch.Next}

def ChildMissed(last: Bool, tok: Maybe<&2, Nat>, +l: Nat, +e: Nat, +n: Nat) -> Ch.Next:
  match last:
    case True{}:
      Ch.Owe{Ch.Unreachable{}}
    case False{}:
      ChildSpends(tok, l, e, Nat.sub(n, 1n))

def ChildMisses(w: Ch.W, +e: Nat) -> Ch.Next:
  match w:
    case Ch.W{tok, +l, +n}:
      ChildMissed(Nat.is_le(n, 1n), tok, l, e, n)

law child_failed_poll_spends_try_and_time:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  {Ch.look(cfg, w, e, Ch.PollFailed{}) == ChildMisses(w, e) : Ch.Next}

law child_settled_child_ends_the_watch:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  {Ch.look(cfg, w, e, Ch.Answered{True{}}) == Ch.Quiet{} : Ch.Next} &
  {Ch.look(cfg, w, e, Ch.Answered{False{}}) == Ch.Owe{Ch.Completed{}} : Ch.Next} &
  {Ch.look(cfg, w, e, Ch.Broke{}) == Ch.Owe{Ch.Failed{}} : Ch.Next} &
  {Ch.look(cfg, w, e, Ch.Gone{}) == Ch.Owe{Ch.Failed{}} : Ch.Next}

law child_token_is_progress:
  for +cfg: Ch.Cfg
  for +tok: Maybe<&2, Nat>
  for +l: Nat
  for +n: Nat
  for +e: Nat
  for +x: Nat
  {Ch.look(cfg, Ch.W{None{}, l, n}, e, Ch.Busy{Some{x}}) == Ch.Watch{Ch.W.fresh(cfg, Some{x})} : Ch.Next} &
  {Ch.look(cfg, Ch.W{tok, l, n}, e, Ch.Busy{None{}}) == ChildSpends(tok, l, e, Ch.Cfg.fails(cfg)) : Ch.Next}

law child_other_token_is_progress:
  for +cfg: Ch.Cfg
  for +y: Nat
  for +l: Nat
  for +n: Nat
  for +e: Nat
  for +x: Nat
  for other: {Nat.is_eq(y, x) == False{} : Bool}
  {Ch.look(cfg, Ch.W{Some{y}, l, n}, e, Ch.Busy{Some{x}}) == Ch.Watch{Ch.W.fresh(cfg, Some{x})} : Ch.Next}

law child_settled_poll:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  {[Ch.look(cfg, w, e, Ch.Answered{True{}}), Ch.look(cfg, w, e, Ch.Answered{False{}}), Ch.look(cfg, w, e, Ch.Broke{}), Ch.look(cfg, w, e, Ch.Gone{})] == [Ch.Quiet{}, Ch.Owe{Ch.Completed{}}, Ch.Owe{Ch.Failed{}}, Ch.Owe{Ch.Failed{}}] : List<&2, Ch.Next>}

law child_one_live:
  for +cfg: Ch.Cfg
  for +evs: List<&2, Ch.Ev>
  {Nat.is_le(Ch.live(Ch.St.inbox(Ch.run(evs, cfg, Ch.St.init(cfg)))), 1n) == True{} : Bool}

law child_report_once:
  for +cfg: Ch.Cfg
  for +evs: List<&2, Ch.Ev>
  {Nat.is_le(Ch.St.placed(Ch.run(evs, cfg, Ch.St.init(cfg))), 1n) == True{} : Bool}

law child_resubmits_per_abort:
  for +cfg: Ch.Cfg
  for +evs: List<&2, Ch.Ev>
  {Nat.is_le(List.length(&2, Ch.Sub, Ch.St.inbox(Ch.run(evs, cfg, Ch.St.init(cfg)))), Nat.add(Ch.cuts(evs), 1n)) == True{} : Bool}

law child_delivered_once:
  for +cfg: Ch.Cfg
  for +evs: List<&2, Ch.Ev>
  for +d1: Nat
  for +o1: Ch.Obs
  for +d2: Nat
  for +o2: Ch.Obs
  for +d3: Nat
  for +o3: Ch.Obs
  for owing: {Ch.Ph.owing(Ch.St.ph(Ch.run(evs, cfg, Ch.St.init(cfg)))) == True{} : Bool}
  for +m: Nat
  for waits: {Ch.St.owed(Ch.run([Ch.Reopen{}, Ch.Poll{d1, o1}, Ch.Poll{d2, o2}, Ch.Poll{d3, o3}], cfg, Ch.run(evs, cfg, Ch.St.init(cfg)))) == m : Nat}
  {Ch.St.reached(Ch.run([Ch.Reopen{}, Ch.Poll{d1, o1}, Ch.Poll{d2, o2}, Ch.Poll{d3, o3}, Ch.Deliver{m}], cfg, Ch.run(evs, cfg, Ch.St.init(cfg)))) == 1n : Nat}

law child_read_never_wakes:
  for +cfg: Ch.Cfg
  for +evs: List<&2, Ch.Ev>
  for +later: List<&2, Ch.Ev>
  for read: {Ch.St.read(Ch.run(evs, cfg, Ch.St.init(cfg))) == 1n : Nat}
  {Nat.add(Ch.St.queued(Ch.run(later, cfg, Ch.run(evs, cfg, Ch.St.init(cfg)))), Ch.St.placed(Ch.run(later, cfg, Ch.run(evs, cfg, Ch.St.init(cfg))))) == 0n : Nat}

def ChildActed(x: Ch.Next, m: Ch.Mode) -> Ch.Call:
  match x:
    case Ch.Watch{w}:
      Ch.Watches{w}
    case Ch.Owe{k}:
      match m:
        case Ch.Inbox{}:
          Ch.Reports{k}
        case Ch.Silent{}:
          Ch.Settles{Some{k}}
    case Ch.Quiet{}:
      Ch.Settles{None{}}

def ChildMove(f: Maybe<&2, Ch.Fate>, +n: Nat) -> Ch.Move:
  match f:
    case None{}:
      Ch.Submit{n}
    case Some{x}:
      match x:
        case Ch.Queued{}:
          Ch.Await{}
        case Ch.Withdrawn{}:
          Ch.Resubmit{1n+n}
        case Ch.Placed{}:
          Ch.Delivered{}
        case Ch.Read{}:
          Ch.Delivered{}

def ChildAbort(ph: Ch.Ph, del: Bool) -> Ch.Ph:
  match ph:
    case Ch.Watching{w}:
      match del:
        case True{}:
          Ch.Owing{Ch.Cancelled{}, 1n}
        case False{}:
          Ch.Ended{}
    case Ch.Owing{k, n}:
      Ch.Owing{k, n}
    case Ch.Ended{}:
      Ch.Ended{}

law child_silent_never_reports:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for o: Ch.Obs
  {Ch.Call.reports(Ch.verdict(cfg, w, e, o, Ch.Silent{})) == False{} : Bool}

law child_report_move_is_owe:
  for f: Maybe<&2, Ch.Fate>
  for k: Ch.Report
  for +n: Nat
  for open: Bool
  for inbox: List<&2, Ch.Sub>
  {Ch.owe.do(Ch.owe.next(f, n), k, n, open, inbox) == Ch.owe(f, k, n, open, inbox) : Ch.St}

