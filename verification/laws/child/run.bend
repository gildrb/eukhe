import Base
import ../../bend/child.bend as Ch
import ../../bend/ffi_child.bend as FCh
import ./entry.bend as Entry

def chr_open(s: Ch.St) -> Bool:
  match s:
    case Ch.St{ph, cut, open, inbox}:
      open

def chr_cut(s: Ch.St) -> Maybe<&2, Bool>:
  match s:
    case Ch.St{ph, cut, open, inbox}:
      cut

def chr_deletes(cut: Maybe<&2, Bool>) -> Bool:
  match cut:
    case None{}:
      False{}
    case Some{d}:
      d

def chr_on(+cfg: Ch.Cfg, ph: Ch.Ph, cut: Maybe<&2, Bool>, open: Bool, xs: List<&2, Ch.Sub>, e: Ch.Ev) -> List<&2, Ch.Sub>:
  Ch.St.inbox(Ch.step(cfg, Ch.St{ph, cut, open, xs}, e))

def chr_has(inbox: List<&2, Ch.Sub>, +n: Nat) -> Bool:
  match inbox:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Ch.Sub{i, f}:
          Bool.or(Nat.is_eq(i, n), chr_has(rest, n))

def chr_newest_is(inbox: List<&2, Ch.Sub>, n: Nat) -> Bool:
  match inbox:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Ch.Sub{i, f}:
          Nat.is_eq(i, n)

def chr_settled(f: Ch.Fate) -> Bool:
  match f:
    case Ch.Queued{}:
      False{}
    case Ch.Withdrawn{}:
      True{}
    case Ch.Placed{}:
      True{}
    case Ch.Read{}:
      True{}

def chr_parents(e: Ch.Ev) -> Bool:
  match e:
    case Ch.Poll{dt, o}:
      False{}
    case Ch.Deliver{m}:
      True{}
    case Ch.Withdraw{m}:
      True{}
    case Ch.Abort{}:
      True{}
    case Ch.Shut{}:
      True{}
    case Ch.Reopen{}:
      True{}
    case Ch.Cut{del}:
      False{}
    case Ch.Collect{}:
      True{}

def chr_called(c: Ch.Call) -> Ch.Ph:
  match c:
    case Ch.Watches{w}:
      Ch.Watching{w}
    case Ch.Reports{k}:
      Ch.Owing{k, 1n}
    case Ch.Settles{why}:
      Ch.Ended{}

def chr_moved(mv: Ch.Move, k: Ch.Report, n: Nat) -> Ch.Ph:
  match mv:
    case Ch.Submit{m}:
      Ch.Owing{k, m}
    case Ch.Await{}:
      Ch.Owing{k, n}
    case Ch.Resubmit{m}:
      Ch.Owing{k, m}
    case Ch.Delivered{}:
      Ch.Ended{}

def chr_sent(sent: Bool, n: Nat, inbox: List<&2, Ch.Sub>) -> List<&2, Ch.Sub>:
  match sent:
    case True{}:
      Ch.Sub{n, Ch.Queued{}} <> inbox
    case False{}:
      inbox

law child_run_folds:
  for +cfg: Ch.Cfg
  for +s: Ch.St
  for +evs: List<&2, Ch.Ev>
  for +e: Ch.Ev
  {Ch.run(Nil{}, cfg, s) == s : Ch.St} &
  {Ch.run(List.append(&2, Ch.Ev, evs, [e]), cfg, s) == Ch.step(cfg, Ch.run(evs, cfg, s), e) : Ch.St}

law child_watch_takes_the_call:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +open: Bool
  for +inbox: List<&2, Ch.Sub>
  for +dt: Nat
  for +o: Ch.Obs
  {Ch.step(cfg, Ch.St{Ch.Watching{w}, None{}, open, inbox}, Ch.Poll{dt, o}) == Ch.St{chr_called(Ch.verdict(cfg, w, 1n+dt, o, Ch.Inbox{})), None{}, open, inbox} : Ch.St}

law child_first_report_goes_out:
  for +cfg: Ch.Cfg
  for +d1: Nat
  for +o1: Ch.Obs
  for +d2: Nat
  for +o2: Ch.Obs
  for reports: {Ch.Call.reports(Ch.verdict(cfg, Ch.W.fresh(cfg, None{}), 1n+d1, o1, Ch.Inbox{})) == True{} : Bool}
  {Ch.St.reached(Ch.run([Ch.Poll{d1, o1}, Ch.Poll{d2, o2}, Ch.Deliver{1n}], cfg, Ch.St.init(cfg))) == 1n : Nat}

law child_owing_submits_once:
  for +cfg: Ch.Cfg
  for +k: Ch.Report
  for +n: Nat
  for +open: Bool
  for +inbox: List<&2, Ch.Sub>
  for +dt: Nat
  for +o: Ch.Obs
  for none: {chr_has(inbox, n) == False{} : Bool}
  {Ch.St.ph(Ch.step(cfg, Ch.St{Ch.Owing{k, n}, None{}, open, inbox}, Ch.Poll{dt, o})) == chr_moved(Ch.owe.next(None{}, n), k, n) : Ch.Ph} &
  {Ch.St.inbox(Ch.step(cfg, Ch.St{Ch.Owing{k, n}, None{}, open, inbox}, Ch.Poll{dt, o})) == chr_sent(open, n, inbox) : List<&2, Ch.Sub>}

law child_owing_follows_its_submission:
  for +cfg: Ch.Cfg
  for +k: Ch.Report
  for +n: Nat
  for +open: Bool
  for +pre: List<&2, Ch.Sub>
  for +f: Ch.Fate
  for +rest: List<&2, Ch.Sub>
  for +dt: Nat
  for +o: Ch.Obs
  for newest: {chr_has(pre, n) == False{} : Bool}
  {Ch.St.ph(Ch.step(cfg, Ch.St{Ch.Owing{k, n}, None{}, open, List.append(&2, Ch.Sub, pre, Ch.Sub{n, f} <> rest)}, Ch.Poll{dt, o})) == chr_moved(Ch.owe.next(Some{f}, n), k, n) : Ch.Ph} &
  {Ch.St.inbox(Ch.step(cfg, Ch.St{Ch.Owing{k, n}, None{}, open, List.append(&2, Ch.Sub, pre, Ch.Sub{n, f} <> rest)}, Ch.Poll{dt, o})) == List.append(&2, Ch.Sub, pre, Ch.Sub{n, f} <> rest) : List<&2, Ch.Sub>}

law child_ended_stays_ended:
  for +cfg: Ch.Cfg
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +inbox: List<&2, Ch.Sub>
  for +e: Ch.Ev
  for +dt: Nat
  for +o: Ch.Obs
  {Ch.St.ph(Ch.step(cfg, Ch.St{Ch.Ended{}, cut, open, inbox}, e)) == Ch.Ended{} : Ch.Ph} &
  {Ch.St.inbox(Ch.step(cfg, Ch.St{Ch.Ended{}, cut, open, inbox}, Ch.Poll{dt, o})) == inbox : List<&2, Ch.Sub>}

law child_step_clears_the_mark:
  for +cfg: Ch.Cfg
  for +s: Ch.St
  for +dt: Nat
  for +o: Ch.Obs
  {chr_cut(Ch.step(cfg, s, Ch.Poll{dt, o})) == None{} : Maybe<&2, Bool>} &
  {chr_open(Ch.step(cfg, s, Ch.Poll{dt, o})) == chr_open(s) : Bool}

law child_abort_runs_at_the_next_step:
  for +cfg: Ch.Cfg
  for +s: Ch.St
  for +del: Bool
  for +dt: Nat
  for +o: Ch.Obs
  {Ch.St.ph(Ch.step(cfg, s, Ch.Cut{del})) == Ch.St.ph(s) : Ch.Ph} &
  {Ch.St.ph(Ch.run([Ch.Cut{del}, Ch.Poll{dt, o}], cfg, s)) == Ch.cut.ph(Ch.St.ph(s), Bool.or(chr_deletes(chr_cut(s)), del)) : Ch.Ph} &
  {Ch.St.inbox(Ch.run([Ch.Cut{del}, Ch.Poll{dt, o}], cfg, s)) == Ch.St.inbox(s) : List<&2, Ch.Sub>} &
  {chr_cut(Ch.run([Ch.Cut{del}, Ch.Poll{dt, o}], cfg, s)) == None{} : Maybe<&2, Bool>}

law child_parent_never_moves_the_task:
  for +cfg: Ch.Cfg
  for +s: Ch.St
  for +e: Ch.Ev
  for parents: {chr_parents(e) == True{} : Bool}
  {Ch.St.ph(Ch.step(cfg, s, e)) == Ch.St.ph(s) : Ch.Ph} &
  {chr_cut(Ch.step(cfg, s, e)) == chr_cut(s) : Maybe<&2, Bool>}

law child_only_close_and_reopen_set_openness:
  for +cfg: Ch.Cfg
  for +s: Ch.St
  for +m: Nat
  for +del: Bool
  {chr_open(Ch.step(cfg, s, Ch.Shut{})) == False{} : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Reopen{})) == True{} : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Deliver{m})) == chr_open(s) : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Withdraw{m})) == chr_open(s) : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Abort{})) == chr_open(s) : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Collect{})) == chr_open(s) : Bool} &
  {chr_open(Ch.step(cfg, s, Ch.Cut{del})) == chr_open(s) : Bool} &
  {Ch.St.inbox(Ch.step(cfg, s, Ch.Reopen{})) == Ch.St.inbox(s) : List<&2, Ch.Sub>}

law child_parent_settles_each_alone:
  for +cfg: Ch.Cfg
  for +ph: Ch.Ph
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +xs: List<&2, Ch.Sub>
  for +ys: List<&2, Ch.Sub>
  for +m: Nat
  {chr_on(cfg, ph, cut, open, List.append(&2, Ch.Sub, xs, ys), Ch.Deliver{m}) == List.append(&2, Ch.Sub, chr_on(cfg, ph, cut, open, xs, Ch.Deliver{m}), chr_on(cfg, ph, cut, open, ys, Ch.Deliver{m})) : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, List.append(&2, Ch.Sub, xs, ys), Ch.Withdraw{m}) == List.append(&2, Ch.Sub, chr_on(cfg, ph, cut, open, xs, Ch.Withdraw{m}), chr_on(cfg, ph, cut, open, ys, Ch.Withdraw{m})) : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, List.append(&2, Ch.Sub, xs, ys), Ch.Abort{}) == List.append(&2, Ch.Sub, chr_on(cfg, ph, cut, open, xs, Ch.Abort{}), chr_on(cfg, ph, cut, open, ys, Ch.Abort{})) : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, List.append(&2, Ch.Sub, xs, ys), Ch.Shut{}) == List.append(&2, Ch.Sub, chr_on(cfg, ph, cut, open, xs, Ch.Shut{}), chr_on(cfg, ph, cut, open, ys, Ch.Shut{})) : List<&2, Ch.Sub>}

law child_parent_settles_the_named:
  for +cfg: Ch.Cfg
  for +ph: Ch.Ph
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +i: Nat
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Deliver{i}) == [Ch.Sub{i, Ch.Placed{}}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Withdraw{i}) == [Ch.Sub{i, Ch.Withdrawn{}}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Abort{}) == [Ch.Sub{i, Ch.Withdrawn{}}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Shut{}) == [Ch.Sub{i, Ch.Withdrawn{}}] : List<&2, Ch.Sub>}

law child_parent_spares_the_unnamed:
  for +cfg: Ch.Cfg
  for +ph: Ch.Ph
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +i: Nat
  for +m: Nat
  for other: {Nat.is_eq(i, m) == False{} : Bool}
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Deliver{m}) == [Ch.Sub{i, Ch.Queued{}}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, Ch.Queued{}}], Ch.Withdraw{m}) == [Ch.Sub{i, Ch.Queued{}}] : List<&2, Ch.Sub>}

law child_settled_stays_settled:
  for +cfg: Ch.Cfg
  for +ph: Ch.Ph
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +i: Nat
  for +f: Ch.Fate
  for +m: Nat
  for settled: {chr_settled(f) == True{} : Bool}
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, f}], Ch.Deliver{m}) == [Ch.Sub{i, f}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, f}], Ch.Withdraw{m}) == [Ch.Sub{i, f}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, f}], Ch.Abort{}) == [Ch.Sub{i, f}] : List<&2, Ch.Sub>} &
  {chr_on(cfg, ph, cut, open, [Ch.Sub{i, f}], Ch.Shut{}) == [Ch.Sub{i, f}] : List<&2, Ch.Sub>}

law child_read_reads_the_owed_report:
  for +cfg: Ch.Cfg
  for +w: Ch.W
  for +k: Ch.Report
  for +n: Nat
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +inbox: List<&2, Ch.Sub>
  {chr_on(cfg, Ch.Watching{w}, cut, open, inbox, Ch.Collect{}) == inbox : List<&2, Ch.Sub>} &
  {chr_on(cfg, Ch.Ended{}, cut, open, inbox, Ch.Collect{}) == inbox : List<&2, Ch.Sub>} &
  {chr_on(cfg, Ch.Owing{k, n}, cut, open, Ch.Sub{n, Ch.Queued{}} <> inbox, Ch.Collect{}) == Ch.Sub{n, Ch.Read{}} <> inbox : List<&2, Ch.Sub>} &
  {chr_on(cfg, Ch.Owing{k, n}, cut, open, Ch.Sub{n, Ch.Withdrawn{}} <> inbox, Ch.Collect{}) == Ch.Sub{n, Ch.Read{}} <> inbox : List<&2, Ch.Sub>} &
  {chr_on(cfg, Ch.Owing{k, n}, cut, open, Ch.Sub{n, Ch.Placed{}} <> inbox, Ch.Collect{}) == Ch.Sub{n, Ch.Placed{}} <> inbox : List<&2, Ch.Sub>} &
  {chr_on(cfg, Ch.Owing{k, n}, cut, open, Ch.Sub{n, Ch.Read{}} <> inbox, Ch.Collect{}) == Ch.Sub{n, Ch.Read{}} <> inbox : List<&2, Ch.Sub>}

law child_read_stands_for_a_missing_submission:
  for +cfg: Ch.Cfg
  for +k: Ch.Report
  for +n: Nat
  for +cut: Maybe<&2, Bool>
  for +open: Bool
  for +inbox: List<&2, Ch.Sub>
  for missing: {chr_newest_is(inbox, n) == False{} : Bool}
  {chr_on(cfg, Ch.Owing{k, n}, cut, open, inbox, Ch.Collect{}) == Ch.Sub{n, Ch.Read{}} <> inbox : List<&2, Ch.Sub>}

type ChrLedger is Data:
  Monitoring{w: Ch.W}
  Debt{k: Ch.Report, prior: Nat, current: Maybe<&2, Ch.Fate>}
  SilentEnd{}
  Receipted{prior: Nat, placed: Bool}

def chr_archive(n: Nat) -> List<&2, Ch.Sub>:
  match n:
    case 0n:
      Nil{}
    case 1n++p:
      Ch.Sub{1n+p, Ch.Withdrawn{}} <> chr_archive(p)

def chr_attempt(+n: Nat, f: Maybe<&2, Ch.Fate>) -> List<&2, Ch.Sub>:
  match f:
    case None{}:
      chr_archive(n)
    case Some{x}:
      Ch.Sub{1n+n, x} <> chr_archive(n)

def chr_receipt(+n: Nat, placed: Bool) -> List<&2, Ch.Sub>:
  match placed:
    case True{}:
      chr_attempt(n, Some{Ch.Placed{}})
    case False{}:
      chr_attempt(n, Some{Ch.Read{}})

def chr_snapshot(l: ChrLedger, cut: Maybe<&2, Bool>, open: Bool) -> Ch.St:
  match l:
    case Monitoring{w}:
      Ch.St{Ch.Watching{w}, cut, open, Nil{}}
    case Debt{k, +n, f}:
      Ch.St{Ch.Owing{k, 1n+n}, cut, open, chr_attempt(n, f)}
    case SilentEnd{}:
      Ch.St{Ch.Ended{}, cut, open, Nil{}}
    case Receipted{+n, placed}:
      Ch.St{Ch.Ended{}, cut, open, chr_receipt(n, placed)}

def chr_placed(f: Maybe<&2, Ch.Fate>) -> Bool:
  match f:
    case Some{Ch.Placed{}}:
      True{}
    case _:
      False{}

def chr_final(l: ChrLedger, deleted: Bool) -> List<&2, Ch.Sub>:
  match l:
    case Monitoring{w}:
      match deleted:
        case True{}:
          chr_receipt(0n, False{})
        case False{}:
          Nil{}
    case Debt{k, +n, f}:
      chr_receipt(n, chr_placed(f))
    case SilentEnd{}:
      Nil{}
    case Receipted{+n, placed}:
      chr_receipt(n, placed)

def chr_due(l: ChrLedger, deleted: Bool) -> Ch.Ph:
  match l:
    case Monitoring{w}:
      match deleted:
        case True{}:
          Ch.Owing{Ch.Cancelled{}, 1n}
        case False{}:
          Ch.Ended{}
    case Debt{k, n, f}:
      Ch.Owing{k, 1n+n}
    case SilentEnd{}:
      Ch.Ended{}
    case Receipted{n, placed}:
      Ch.Ended{}

def chr_sealed(+cfg: Ch.Cfg, +s: Ch.St, +later: List<&2, Ch.Ev>, open: Bool, +xs: List<&2, Ch.Sub>) -> Type:
  {s == Ch.St{Ch.Ended{}, None{}, open, xs} : Ch.St} &
  {Ch.St.ph(Ch.run(later, cfg, s)) == Ch.Ended{} : Ch.Ph} &
  {Ch.St.inbox(Ch.run(later, cfg, s)) == xs : List<&2, Ch.Sub>}

def chr_close(+cfg: Ch.Cfg, +s: Ch.St, +l: ChrLedger, +deleted: Bool, +open: Bool, dt: Nat, obs: Ch.Obs, later: List<&2, Ch.Ev>) -> Type:
  {s == Ch.St{chr_due(l, deleted), None{}, open, Ch.St.inbox(chr_snapshot(l, None{}, open))} : Ch.St} &
  {Ch.run([Ch.Collect{}], cfg, s) == Ch.St{chr_due(l, deleted), None{}, open, chr_final(l, deleted)} : Ch.St} &
  chr_sealed(cfg, Ch.run([Ch.Collect{}, Ch.Poll{dt, obs}], cfg, s), later, open, chr_final(l, deleted))

def chr_no_resubmit(xs: List<&2, Ch.Sub>) -> Type:
  match xs:
    case Nil{}:
      Unit
    case Ch.Sub{n, f} <> rest:
      +q = {FCh.AskMove{Some{f}, n} : FCh.Req}
      @fits:{Entry.ch_req_fits(q) == True{} : Bool} -> {FCh.ffi(Entry.ch_spell_req(q, "")) == "3," : String}

def chr_safety(+cfg: Ch.Cfg, +s: Ch.St, +del: Bool, dt: Nat, obs: Ch.Obs, ack: Nat, reply: Ch.Obs, later: List<&2, Ch.Ev>) -> Type:
  +deleted = Bool.or(chr_deletes(chr_cut(s)), del)
  +ph = Ch.St.ph(s)
  (&l:ChrLedger -> {s == chr_snapshot(l, chr_cut(s), chr_open(s)) : Ch.St} &
    chr_close(cfg, Ch.run([Ch.Cut{del}, Ch.Poll{dt, obs}], cfg, s), l, deleted, chr_open(s), ack, reply, later) &
    chr_no_resubmit(chr_final(l, deleted)) &
    (@fits:{Entry.wire_ph_fits(ph) == True{} : Bool} -> {FCh.ffi(Entry.ch_spell_req(FCh.AskAbort{ph, deleted}, "")) == Entry.ch_spell_ph(chr_due(l, deleted), "") : String}))

law child_settlement_safety:
  for +cfg: Ch.Cfg
  for +prefix: List<&2, Ch.Ev>
  for +del: Bool
  for dt: Nat
  for obs: Ch.Obs
  for ack: Nat
  for reply: Ch.Obs
  for later: List<&2, Ch.Ev>
  chr_safety(cfg, Ch.run(prefix, cfg, Ch.St.init(cfg)), del, dt, obs, ack, reply, later)
