import Base
import ../../bend/child.bend as Ch
import ../../bend/ffi_child.bend as FCh
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def wire_cfg_fits(c: Ch.Cfg) -> Bool:
  match c:
    case Ch.Cfg{s, f}:
      Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(f))

def wire_w_fits(w: Ch.W) -> Bool:
  match w:
    case Ch.W{t, l, n}:
      Bool.and(LawsBase.wire_mfits(t), Bool.and(LawsBase.wire_fits(l), LawsBase.wire_fits(n)))

def wire_obs_fits(o: Ch.Obs) -> Bool:
  match o:
    case Ch.Busy{t}:
      LawsBase.wire_mfits(t)
    case Ch.PollFailed{}:
      True{}
    case Ch.Answered{r}:
      True{}
    case Ch.Broke{}:
      True{}
    case Ch.Gone{}:
      True{}

def wire_ph_fits(p: Ch.Ph) -> Bool:
  match p:
    case Ch.Watching{w}:
      wire_w_fits(w)
    case Ch.Owing{k, n}:
      LawsBase.wire_fits(n)
    case Ch.Ended{}:
      True{}

law child_entry_verdict:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +o: Ch.Obs
  for +m: Ch.Mode
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for ho: {wire_obs_fits(o) == True{} : Bool}
  {FCh.ffi(FCh.put_req(FCh.AskVerdict{c, w, e, o, m})) == FCh.put_call(Ch.verdict(c, w, e, o, m), "") : String}

law child_entry_move:
  for +f: Maybe<&2, Ch.Fate>
  for +n: Nat
  for hn: {LawsBase.wire_fits(n) == True{} : Bool}
  {FCh.ffi(FCh.put_req(FCh.AskMove{f, n})) == FCh.put_move(Ch.owe.next(f, n), "") : String}

law child_entry_abort:
  for +p: Ch.Ph
  for +d: Bool
  for hp: {wire_ph_fits(p) == True{} : Bool}
  {FCh.ffi(FCh.put_req(FCh.AskAbort{p, d})) == FCh.put_ph(Ch.cut.ph(p, d), "") : String}

def ch_spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def ch_spell_w(w: Ch.W, rest: String) -> String:
  match w:
    case Ch.W{t, l, n}:
      ch_spell_mnat(t, Wr.put_nat(l, Wr.put_nat(n, rest)))

def ch_spell_cfg(c: Ch.Cfg, rest: String) -> String:
  match c:
    case Ch.Cfg{s, f}:
      Wr.put_nat(s, Wr.put_nat(f, rest))

def ch_spell_obs(o: Ch.Obs, rest: String) -> String:
  match o:
    case Ch.Busy{t}:
      Wr.put_nat(0n, ch_spell_mnat(t, rest))
    case Ch.PollFailed{}:
      Wr.put_nat(1n, rest)
    case Ch.Answered{r}:
      Wr.put_nat(2n, Wr.put_bool(r, rest))
    case Ch.Broke{}:
      Wr.put_nat(3n, rest)
    case Ch.Gone{}:
      Wr.put_nat(4n, rest)

def ch_spell_mode(m: Ch.Mode, rest: String) -> String:
  match m:
    case Ch.Inbox{}:
      Wr.put_nat(0n, rest)
    case Ch.Silent{}:
      Wr.put_nat(1n, rest)

def ch_spell_report(k: Ch.Report, rest: String) -> String:
  match k:
    case Ch.Completed{}:
      Wr.put_nat(0n, rest)
    case Ch.Failed{}:
      Wr.put_nat(1n, rest)
    case Ch.Cancelled{}:
      Wr.put_nat(2n, rest)
    case Ch.Stalled{}:
      Wr.put_nat(3n, rest)
    case Ch.Unreachable{}:
      Wr.put_nat(4n, rest)

def ch_spell_mreport(m: Maybe<&2, Ch.Report>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{k}:
      Wr.put_nat(1n, ch_spell_report(k, rest))

def ch_spell_call(c: Ch.Call, rest: String) -> String:
  match c:
    case Ch.Watches{w}:
      Wr.put_nat(0n, ch_spell_w(w, rest))
    case Ch.Reports{k}:
      Wr.put_nat(1n, ch_spell_report(k, rest))
    case Ch.Settles{why}:
      Wr.put_nat(2n, ch_spell_mreport(why, rest))

def ch_spell_fate(f: Ch.Fate, rest: String) -> String:
  match f:
    case Ch.Queued{}:
      Wr.put_nat(0n, rest)
    case Ch.Withdrawn{}:
      Wr.put_nat(1n, rest)
    case Ch.Placed{}:
      Wr.put_nat(2n, rest)
    case Ch.Read{}:
      Wr.put_nat(3n, rest)

def ch_spell_mfate(f: Maybe<&2, Ch.Fate>, rest: String) -> String:
  match f:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, ch_spell_fate(x, rest))

def ch_spell_move(m: Ch.Move, rest: String) -> String:
  match m:
    case Ch.Submit{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case Ch.Await{}:
      Wr.put_nat(1n, rest)
    case Ch.Resubmit{n}:
      Wr.put_nat(2n, Wr.put_nat(n, rest))
    case Ch.Delivered{}:
      Wr.put_nat(3n, rest)

def ch_spell_ph(p: Ch.Ph, rest: String) -> String:
  match p:
    case Ch.Watching{w}:
      Wr.put_nat(0n, ch_spell_w(w, rest))
    case Ch.Owing{k, n}:
      Wr.put_nat(1n, ch_spell_report(k, Wr.put_nat(n, rest)))
    case Ch.Ended{}:
      Wr.put_nat(2n, rest)

def ch_spell_req(r: FCh.Req, rest: String) -> String:
  match r:
    case FCh.AskVerdict{c, w, e, o, m}:
      Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, ch_spell_obs(o, ch_spell_mode(m, rest))))))
    case FCh.AskMove{f, n}:
      Wr.put_nat(1n, ch_spell_mfate(f, Wr.put_nat(n, rest)))
    case FCh.AskAbort{p, d}:
      Wr.put_nat(2n, ch_spell_ph(p, Wr.put_bool(d, rest)))

def ch_req_fits(r: FCh.Req) -> Bool:
  match r:
    case FCh.AskVerdict{c, w, e, o, m}:
      Bool.and(wire_cfg_fits(c), Bool.and(wire_w_fits(w), Bool.and(LawsBase.wire_fits(e), wire_obs_fits(o))))
    case FCh.AskMove{f, n}:
      LawsBase.wire_fits(n)
    case FCh.AskAbort{p, d}:
      wire_ph_fits(p)

def ch_spell_answer(r: FCh.Req) -> String:
  match r:
    case FCh.AskVerdict{+c, +w, +e, o, m}:
      ch_spell_call(Ch.verdict(c, w, e, o, m), "")
    case FCh.AskMove{f, +n}:
      ch_spell_move(Ch.owe.next(f, n), "")
    case FCh.AskAbort{p, d}:
      ch_spell_ph(Ch.cut.ph(p, d), "")

law child_entry_answers_spelled:
  for +r: FCh.Req
  for fits: {ch_req_fits(r) == True{} : Bool}
  {FCh.ffi(ch_spell_req(r, "")) == ch_spell_answer(r) : String}

law child_entry_left_over:
  for +r: FCh.Req
  for fits: {ch_req_fits(r) == True{} : Bool}
  for +c: Char
  for +t: String
  {FCh.ffi(ch_spell_req(r, SCon{c, t})) == Wr.err("child: input left over") : String}

law child_entry_unknown_request:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(3n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(3n+n, rest)) == Wr.err("child: unknown request") : String}

law child_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCh.ffi(s)) == False{} : Bool}
  exs r: FCh.Req
  {(s, (ch_req_fits(r), FCh.ffi(s))) == (ch_spell_req(r, ""), (True{}, ch_spell_answer(r))) : String & (Bool & String)}

law child_entry_tags_example:
  {[FCh.ffi("0,5,2,0,5,1,1,1,0,"), FCh.ffi("1,0,1,"), FCh.ffi("2,1,2,1,F"), FCh.ffi("0,5,2,0,5,1,1,5,0,"), FCh.ffi("3,")] == ["1,4,", "0,1,", "1,2,1,", "E child: bad poll", "E child: unknown request"] : List<&2, String>}

def ch_named_error(+a: String) -> Bool:
  Bool.or(String.eq(a, Wr.err("child: bad request")), Bool.or(String.eq(a, Wr.err("child: unknown request")), Bool.or(String.eq(a, Wr.err("child: bad settings")), Bool.or(String.eq(a, Wr.err("child: bad clock")), Bool.or(String.eq(a, Wr.err("child: bad elapsed ms")), Bool.or(String.eq(a, Wr.err("child: bad poll")), Bool.or(String.eq(a, Wr.err("child: bad mode")), Bool.or(String.eq(a, Wr.err("child: input left over")), Bool.or(String.eq(a, Wr.err("child: bad fate")), Bool.or(String.eq(a, Wr.err("child: bad id")), Bool.or(String.eq(a, Wr.err("child: bad phase")), String.eq(a, Wr.err("child: bad delete flag")))))))))))))

law child_entry_errors_named:
  for +s: String
  for err: {LawsBase.wire_opens_err(FCh.ffi(s)) == True{} : Bool}
  {ch_named_error(FCh.ffi(s)) == True{} : Bool}

law child_entry_unknown_token:
  for +c: Ch.Cfg
  for +n: Nat
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for fit: {LawsBase.wire_fits(2n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, Wr.put_nat(2n+n, rest)))) == Wr.err("child: bad clock") : String}

law child_entry_unknown_poll:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +n: Nat
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for fit: {LawsBase.wire_fits(5n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, Wr.put_nat(5n+n, rest)))))) == Wr.err("child: bad poll") : String}

law child_entry_unknown_mode:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +o: Ch.Obs
  for +n: Nat
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for ho: {wire_obs_fits(o) == True{} : Bool}
  for fit: {LawsBase.wire_fits(2n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, ch_spell_obs(o, Wr.put_nat(2n+n, rest))))))) == Wr.err("child: bad mode") : String}

law child_entry_unknown_mfate:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(2n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(1n, Wr.put_nat(2n+n, rest))) == Wr.err("child: bad fate") : String}

law child_entry_unknown_fate:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(4n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(1n, Wr.put_nat(1n, Wr.put_nat(4n+n, rest)))) == Wr.err("child: bad fate") : String}

law child_entry_unknown_phase:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(3n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(2n, Wr.put_nat(3n+n, rest))) == Wr.err("child: bad phase") : String}

law child_entry_unknown_report:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(5n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(2n, Wr.put_nat(1n, Wr.put_nat(5n+n, rest)))) == Wr.err("child: bad phase") : String}

law child_entry_errors_example:
  {[FCh.ffi(""), FCh.ffi("0,"), FCh.ffi("0,5,2,"), FCh.ffi("0,5,2,0,5,1,"), FCh.ffi("0,5,2,0,5,1,1,"), FCh.ffi("0,5,2,0,5,1,1,1,"), FCh.ffi("1,"), FCh.ffi("1,0,"), FCh.ffi("2,"), FCh.ffi("2,2,")] == [Wr.err("child: bad request"), Wr.err("child: bad settings"), Wr.err("child: bad clock"), Wr.err("child: bad elapsed ms"), Wr.err("child: bad poll"), Wr.err("child: bad mode"), Wr.err("child: bad fate"), Wr.err("child: bad id"), Wr.err("child: bad phase"), Wr.err("child: bad delete flag")] : List<&2, String>}

type ChSetCut is Data:
  SetAtStall{}
  SetAtFails{s: Nat}

def ch_cut_set(k: ChSetCut, rest: String) -> String:
  match k:
    case SetAtStall{}:
      rest
    case SetAtFails{s}:
      Wr.put_nat(s, rest)

def ch_cut_set_fits(k: ChSetCut) -> Bool:
  match k:
    case SetAtStall{}:
      True{}
    case SetAtFails{s}:
      LawsBase.wire_fits(s)

type ChClockCut is Data:
  ClkAtTag{}
  ClkAtToken{}
  ClkAtLeft{t: Maybe<&2, Nat>}
  ClkAtTries{t: Maybe<&2, Nat>, l: Nat}

def ch_cut_clock(k: ChClockCut, rest: String) -> String:
  match k:
    case ClkAtTag{}:
      rest
    case ClkAtToken{}:
      Wr.put_nat(1n, rest)
    case ClkAtLeft{t}:
      ch_spell_mnat(t, rest)
    case ClkAtTries{t, l}:
      ch_spell_mnat(t, Wr.put_nat(l, rest))

def ch_cut_clock_fits(k: ChClockCut) -> Bool:
  match k:
    case ClkAtTag{}:
      True{}
    case ClkAtToken{}:
      True{}
    case ClkAtLeft{t}:
      LawsBase.wire_mfits(t)
    case ClkAtTries{t, l}:
      Bool.and(LawsBase.wire_mfits(t), LawsBase.wire_fits(l))

type ChPollCut is Data:
  PollAtTag{}
  PollAtBusyTag{}
  PollAtBusyToken{}

def ch_cut_poll(k: ChPollCut, rest: String) -> String:
  match k:
    case PollAtTag{}:
      rest
    case PollAtBusyTag{}:
      Wr.put_nat(0n, rest)
    case PollAtBusyToken{}:
      Wr.put_nat(0n, Wr.put_nat(1n, rest))

type ChFateCut is Data:
  FateAtPresence{}
  FateAtTag{}

def ch_cut_fate(k: ChFateCut, rest: String) -> String:
  match k:
    case FateAtPresence{}:
      rest
    case FateAtTag{}:
      Wr.put_nat(1n, rest)

type ChPhaseCut is Data:
  PhAtTag{}
  PhAtClock{c: ChClockCut}
  PhAtReport{}
  PhAtOwedId{r: Ch.Report}

def ch_cut_phase(k: ChPhaseCut, rest: String) -> String:
  match k:
    case PhAtTag{}:
      rest
    case PhAtClock{c}:
      Wr.put_nat(0n, ch_cut_clock(c, rest))
    case PhAtReport{}:
      Wr.put_nat(1n, rest)
    case PhAtOwedId{r}:
      Wr.put_nat(1n, ch_spell_report(r, rest))

def ch_cut_phase_fits(k: ChPhaseCut) -> Bool:
  match k:
    case PhAtTag{}:
      True{}
    case PhAtClock{c}:
      ch_cut_clock_fits(c)
    case PhAtReport{}:
      True{}
    case PhAtOwedId{r}:
      True{}

law child_entry_bad_request:
  for +rest: String
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(rest) == Wr.err("child: bad request") : String}

law child_entry_bad_settings:
  for +k: ChSetCut
  for +rest: String
  for fit: {ch_cut_set_fits(k) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(0n, ch_cut_set(k, rest))) == Wr.err("child: bad settings") : String}

law child_entry_bad_clock:
  for +c: Ch.Cfg
  for +k: ChClockCut
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for fit: {ch_cut_clock_fits(k) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_cut_clock(k, rest)))) == Wr.err("child: bad clock") : String}

law child_entry_bad_elapsed:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, rest)))) == Wr.err("child: bad elapsed ms") : String}

law child_entry_bad_poll:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +k: ChPollCut
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, ch_cut_poll(k, rest)))))) == Wr.err("child: bad poll") : String}

law child_entry_bad_answered:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for bad: {Wr.get_bool(rest) == Wr.Bad{} : Wr.Dec<Bool>}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, Wr.put_nat(2n, rest)))))) == Wr.err("child: bad poll") : String}

law child_entry_unknown_busy_token:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +n: Nat
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for fit: {LawsBase.wire_fits(2n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, Wr.put_nat(0n, Wr.put_nat(2n+n, rest))))))) == Wr.err("child: bad poll") : String}

law child_entry_bad_mode:
  for +c: Ch.Cfg
  for +w: Ch.W
  for +e: Nat
  for +o: Ch.Obs
  for +rest: String
  for hc: {wire_cfg_fits(c) == True{} : Bool}
  for hw: {wire_w_fits(w) == True{} : Bool}
  for he: {LawsBase.wire_fits(e) == True{} : Bool}
  for ho: {wire_obs_fits(o) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(0n, ch_spell_cfg(c, ch_spell_w(w, Wr.put_nat(e, ch_spell_obs(o, rest)))))) == Wr.err("child: bad mode") : String}

law child_entry_bad_fate:
  for +k: ChFateCut
  for +rest: String
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(1n, ch_cut_fate(k, rest))) == Wr.err("child: bad fate") : String}

law child_entry_bad_id:
  for +f: Maybe<&2, Ch.Fate>
  for +rest: String
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(1n, ch_spell_mfate(f, rest))) == Wr.err("child: bad id") : String}

law child_entry_bad_phase:
  for +k: ChPhaseCut
  for +rest: String
  for fit: {ch_cut_phase_fits(k) == True{} : Bool}
  for bad: {Wr.get_nat(rest) == Wr.Bad{} : Wr.Dec<Nat>}
  {FCh.ffi(Wr.put_nat(2n, ch_cut_phase(k, rest))) == Wr.err("child: bad phase") : String}

law child_entry_unknown_watched_token:
  for +n: Nat
  for +rest: String
  for fit: {LawsBase.wire_fits(2n+n) == True{} : Bool}
  {FCh.ffi(Wr.put_nat(2n, Wr.put_nat(0n, Wr.put_nat(2n+n, rest)))) == Wr.err("child: bad phase") : String}

law child_entry_bad_delete_flag:
  for +p: Ch.Ph
  for +rest: String
  for hp: {wire_ph_fits(p) == True{} : Bool}
  for bad: {Wr.get_bool(rest) == Wr.Bad{} : Wr.Dec<Bool>}
  {FCh.ffi(Wr.put_nat(2n, ch_spell_ph(p, rest))) == Wr.err("child: bad delete flag") : String}

law child_quiet_poll_example:
  {[FCh.ffi("0,5,2,1,7,1,2,1,0,1,7,0,"), FCh.ffi("0,5,2,1,7,3,2,1,0,1,7,0,"), FCh.ffi("0,5,2,1,7,3,3,1,1,0,")] == ["1,3,", "0,1,7,2,2,", "0,1,7,2,2,"] : List<&2, String>}

law child_entry_malformed_example:
  {[FCh.ffi("x"), FCh.ffi("0,x"), FCh.ffi("0,5,x"), FCh.ffi("0,5,2,7,"), FCh.ffi("0,5,2,1,x"), FCh.ffi("0,5,2,0,x"), FCh.ffi("0,5,2,0,5,x"), FCh.ffi("0,5,2,0,5,1,x"), FCh.ffi("0,5,2,0,5,1,1,x"), FCh.ffi("0,5,2,0,5,1,1,0,x"), FCh.ffi("0,5,2,0,5,1,1,2,x"), FCh.ffi("0,5,2,0,5,1,1,1,x"), FCh.ffi("1,x"), FCh.ffi("1,1,x"), FCh.ffi("1,0,7"), FCh.ffi("2,x"), FCh.ffi("2,0,x"), FCh.ffi("2,1,x"), FCh.ffi("2,1,0,x"), FCh.ffi("2,2,x")] == [Wr.err("child: bad request"), Wr.err("child: bad settings"), Wr.err("child: bad settings"), Wr.err("child: bad clock"), Wr.err("child: bad clock"), Wr.err("child: bad clock"), Wr.err("child: bad clock"), Wr.err("child: bad elapsed ms"), Wr.err("child: bad poll"), Wr.err("child: bad poll"), Wr.err("child: bad poll"), Wr.err("child: bad mode"), Wr.err("child: bad fate"), Wr.err("child: bad fate"), Wr.err("child: bad id"), Wr.err("child: bad phase"), Wr.err("child: bad phase"), Wr.err("child: bad phase"), Wr.err("child: bad phase"), Wr.err("child: bad delete flag")] : List<&2, String>}
