import Base
import ../bend/ffi_orphan.bend as FO
import ../bend/orphan.bend as Or
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law orphan_never_aborts_resumable:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  Or.Sound(Or.run(window, evs))

law orphan_idle_exit_due:
  for +window: Nat
  for +absent: Nat
  {Or.exit_due.at(Some{window}, absent, Or.Idle{}) == Nat.is_le(window, absent) : Bool}

law orphan_work_exit_due:
  for +window: Nat
  for +absent: Nat
  {Or.exit_due.at(Some{window}, absent, Or.Ongoing{}) == Nat.is_le(Nat.add(window, window), absent) : Bool}

law orphan_capped_window_never_expires:
  for +absent: Nat
  for work: Or.Work
  {Or.exit_due.at(None{}, absent, work) == False{} : Bool}

def orphan_exit_spec(work: Or.Work) -> Or.Exit:
  match work:
    case Or.Idle{}:
      Or.Shut{}
    case Or.Ongoing{}:
      Or.Handover{}

law orphan_exit_by_work:
  for work: Or.Work
  {Or.orphan_exit(work) == orphan_exit_spec(work) : Or.Exit}

def orphan_due_by(+window: Nat, busy: Bool, +absent: Nat) -> Bool:
  match busy:
    case False{}:
      Nat.is_le(window, absent)
    case True{}:
      Nat.is_le(Nat.add(window, window), absent)

def orphan_work_of(busy: Bool) -> Or.Work:
  match busy:
    case False{}:
      Or.Idle{}
    case True{}:
      Or.Ongoing{}

def orphan_starts_run(e: Or.Ev) -> Bool:
  match e:
    case Or.RunStart{}:
      True{}
    case Or.RunEnd{}:
      False{}
    case Or.Queue{}:
      False{}
    case Or.Drain{}:
      False{}
    case Or.CompactStart{}:
      False{}
    case Or.CompactEnd{}:
      False{}
    case Or.Gone{g}:
      False{}
    case Or.Back{}:
      False{}

def orphan_ends_run(e: Or.Ev) -> Bool:
  match e:
    case Or.RunStart{}:
      False{}
    case Or.RunEnd{}:
      True{}
    case Or.Queue{}:
      False{}
    case Or.Drain{}:
      False{}
    case Or.CompactStart{}:
      False{}
    case Or.CompactEnd{}:
      False{}
    case Or.Gone{g}:
      False{}
    case Or.Back{}:
      False{}

def orphan_starts_compaction(e: Or.Ev) -> Bool:
  match e:
    case Or.RunStart{}:
      False{}
    case Or.RunEnd{}:
      False{}
    case Or.Queue{}:
      False{}
    case Or.Drain{}:
      False{}
    case Or.CompactStart{}:
      True{}
    case Or.CompactEnd{}:
      False{}
    case Or.Gone{g}:
      False{}
    case Or.Back{}:
      False{}

def orphan_ends_compaction(e: Or.Ev) -> Bool:
  match e:
    case Or.RunStart{}:
      False{}
    case Or.RunEnd{}:
      False{}
    case Or.Queue{}:
      False{}
    case Or.Drain{}:
      False{}
    case Or.CompactStart{}:
      False{}
    case Or.CompactEnd{}:
      True{}
    case Or.Gone{g}:
      False{}
    case Or.Back{}:
      False{}

def orphan_no_run_end(evs: List<&2, Or.Ev>) -> Bool:
  match evs:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(Bool.not(orphan_ends_run(e)), orphan_no_run_end(rest))

def orphan_run_unended(evs: List<&2, Or.Ev>) -> Bool:
  match evs:
    case Nil{}:
      False{}
    case e <> +rest:
      Bool.or(Bool.and(orphan_starts_run(e), orphan_no_run_end(rest)), orphan_run_unended(rest))

def orphan_no_compaction_end(evs: List<&2, Or.Ev>) -> Bool:
  match evs:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(Bool.not(orphan_ends_compaction(e)), orphan_no_compaction_end(rest))

def orphan_compaction_unended(evs: List<&2, Or.Ev>) -> Bool:
  match evs:
    case Nil{}:
      False{}
    case e <> +rest:
      Bool.or(Bool.and(orphan_starts_compaction(e), orphan_no_compaction_end(rest)), orphan_compaction_unended(rest))

def orphan_one_queue(e: Or.Ev) -> Nat:
  match e:
    case Or.RunStart{}:
      0n
    case Or.RunEnd{}:
      0n
    case Or.Queue{}:
      1n
    case Or.Drain{}:
      0n
    case Or.CompactStart{}:
      0n
    case Or.CompactEnd{}:
      0n
    case Or.Gone{g}:
      0n
    case Or.Back{}:
      0n

def orphan_one_drain(e: Or.Ev) -> Nat:
  match e:
    case Or.RunStart{}:
      0n
    case Or.RunEnd{}:
      0n
    case Or.Queue{}:
      0n
    case Or.Drain{}:
      1n
    case Or.CompactStart{}:
      0n
    case Or.CompactEnd{}:
      0n
    case Or.Gone{g}:
      0n
    case Or.Back{}:
      0n

def orphan_queues(evs: List<&2, Or.Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> rest:
      Nat.add(orphan_one_queue(e), orphan_queues(rest))

def orphan_drains(evs: List<&2, Or.Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> rest:
      Nat.add(orphan_one_drain(e), orphan_drains(rest))

def orphan_queued_most(evs: List<&2, Or.Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case +e <> +rest:
      Nat.max(Nat.sub(orphan_queues(e <> rest), orphan_drains(e <> rest)), orphan_queued_most(rest))

def orphan_gone_ms(e: Or.Ev) -> Nat:
  match e:
    case Or.RunStart{}:
      0n
    case Or.RunEnd{}:
      0n
    case Or.Queue{}:
      0n
    case Or.Drain{}:
      0n
    case Or.CompactStart{}:
      0n
    case Or.CompactEnd{}:
      0n
    case Or.Gone{g}:
      g
    case Or.Back{}:
      0n

def orphan_answers(e: Or.Ev) -> Bool:
  match e:
    case Or.RunStart{}:
      False{}
    case Or.RunEnd{}:
      False{}
    case Or.Queue{}:
      False{}
    case Or.Drain{}:
      False{}
    case Or.CompactStart{}:
      False{}
    case Or.CompactEnd{}:
      False{}
    case Or.Gone{g}:
      False{}
    case Or.Back{}:
      True{}

def orphan_no_answer(evs: List<&2, Or.Ev>) -> Bool:
  match evs:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(Bool.not(orphan_answers(e)), orphan_no_answer(rest))

def orphan_unanswered_ms(evs: List<&2, Or.Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> +rest:
      Nat.add(Bool.pick(Nat, orphan_no_answer(rest), orphan_gone_ms(e), 0n), orphan_unanswered_ms(rest))

def orphan_declared(+evs: List<&2, Or.Ev>) -> Or.W:
  Or.W{orphan_run_unended(evs), orphan_queued_most(evs), orphan_compaction_unended(evs), orphan_unanswered_ms(evs)}

def orphan_declared_busy(+evs: List<&2, Or.Ev>) -> Bool:
  Bool.or(orphan_run_unended(evs), Bool.or(orphan_compaction_unended(evs), Nat.is_lt(0n, orphan_queued_most(evs))))

def orphan_exited(s: Or.St) -> Bool:
  match s:
    case Or.Live{w}:
      False{}
    case Or.Exited{d}:
      True{}

law orphan_live_by_history:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  for +w: Or.W
  for live: {Or.run(window, evs) == Or.Live{w} : Or.St}
  {w == orphan_declared(evs) : Or.W}

law orphan_live_not_due:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  for +e: Or.Ev
  for +w: Or.W
  for live: {Or.run(window, List.append(&2, Or.Ev, evs, [e])) == Or.Live{w} : Or.St}
  {orphan_due_by(window, orphan_declared_busy(List.append(&2, Or.Ev, evs, [e])), orphan_unanswered_ms(List.append(&2, Or.Ev, evs, [e]))) == False{} : Bool}

law orphan_exits_when_due:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  for +e: Or.Ev
  for +w: Or.W
  for live: {Or.run(window, evs) == Or.Live{w} : Or.St}
  {orphan_exited(Or.run(window, List.append(&2, Or.Ev, evs, [e]))) == orphan_due_by(window, orphan_declared_busy(List.append(&2, Or.Ev, evs, [e])), orphan_unanswered_ms(List.append(&2, Or.Ev, evs, [e]))) : Bool}

law orphan_exit_holds_work:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  for +e: Or.Ev
  for +w: Or.W
  for live: {Or.run(window, evs) == Or.Live{w} : Or.St}
  for +d: Or.Out
  for out: {Or.run(window, List.append(&2, Or.Ev, evs, [e])) == Or.Exited{d} : Or.St}
  {d == Or.Out{orphan_exit_spec(orphan_work_of(orphan_declared_busy(List.append(&2, Or.Ev, evs, [e])))), orphan_work_of(orphan_declared_busy(List.append(&2, Or.Ev, evs, [e]))), orphan_declared_busy(List.append(&2, Or.Ev, evs, [e])), False{}} : Or.Out}

law orphan_exited_stays:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  for +e: Or.Ev
  for +d: Or.Out
  for out: {Or.run(window, evs) == Or.Exited{d} : Or.St}
  {Or.run(window, List.append(&2, Or.Ev, evs, [e])) == Or.Exited{d} : Or.St}

law orphan_starts_live:
  for +window: Nat
  {Or.run(window, Nil{}) == Or.Live{Or.W{False{}, 0n, False{}, 0n}} : Or.St}

law orphan_history_example:
  {[Or.run(2n, [Or.CompactStart{}, Or.CompactEnd{}, Or.Gone{2n}]), Or.run(2n, [Or.CompactStart{}, Or.Gone{2n}]), Or.run(2n, [Or.CompactStart{}, Or.Gone{4n}]), Or.run(2n, [Or.RunStart{}, Or.CompactStart{}, Or.CompactEnd{}]), Or.run(2n, [Or.Queue{}, Or.Queue{}, Or.Drain{}])] == [Or.Exited{Or.Out{Or.Shut{}, Or.Idle{}, False{}, False{}}}, Or.Live{Or.W{False{}, 0n, True{}, 2n}}, Or.Exited{Or.Out{Or.Handover{}, Or.Ongoing{}, True{}, False{}}}, Or.Live{Or.W{True{}, 0n, False{}, 0n}}, Or.Live{Or.W{False{}, 1n, False{}, 0n}}] : List<&2, Or.St>}

law orphan_wire_req_window:
  for +w: Nat
  for hw: {LawsBase.wire_fits(w) == True{} : Bool}
  for +a: Nat
  for ha: {LawsBase.wire_fits(a) == True{} : Bool}
  for +k: Or.Work
  for rest: String
  {FO.get_req(FO.put_req(FO.Req{Some{w}, a, k}, rest)) == Wr.Got{FO.Req{Some{w}, a, k}, rest} : Wr.Dec<FO.Req>}

law orphan_wire_req_no_window:
  for +a: Nat
  for ha: {LawsBase.wire_fits(a) == True{} : Bool}
  for +k: Or.Work
  for rest: String
  {FO.get_req(FO.put_req(FO.Req{None{}, a, k}, rest)) == Wr.Got{FO.Req{None{}, a, k}, rest} : Wr.Dec<FO.Req>}

law orphan_wire_reply:
  for +d: Bool
  for +e: Or.Exit
  for rest: String
  {FO.get_reply(FO.put_reply(FO.Reply{d, e}, rest)) == Wr.Got{FO.Reply{d, e}, rest} : Wr.Dec<FO.Reply>}

law orphan_ffi_decides:
  for +s: String
  for +m: Maybe<&2, Nat>
  for +a: Nat
  for +k: Or.Work
  for h: {FO.get_req(s) == Wr.Got{FO.Req{m, a, k}, ""} : Wr.Dec<FO.Req>}
  {FO.ffi(s) == FO.put_reply(FO.Reply{Or.exit_due.at(m, a, k), Or.orphan_exit(k)}, "") : String}

law orphan_ffi_malformed:
  for +s: String
  for h: {FO.get_req(s) == Wr.Bad{} : Wr.Dec<FO.Req>}
  {FO.ffi(s) == Wr.err("orphan: malformed request") : String}

law orphan_ffi_left_over:
  for +s: String
  for +q: FO.Req
  for +r: String
  for h: {FO.get_req(s) == Wr.Got{q, r} : Wr.Dec<FO.Req>}
  for ne: {String.is_empty(r) == False{} : Bool}
  {FO.ffi(s) == Wr.err("orphan: input left over") : String}

def orphan_spell_mwindow(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def orphan_spell_work(k: Or.Work, rest: String) -> String:
  match k:
    case Or.Idle{}:
      Wr.put_nat(0n, rest)
    case Or.Ongoing{}:
      Wr.put_nat(1n, rest)

def orphan_spell_exit(e: Or.Exit, rest: String) -> String:
  match e:
    case Or.Shut{}:
      Wr.put_nat(0n, rest)
    case Or.Handover{}:
      Wr.put_nat(1n, rest)

def orphan_spell_req(q: FO.Req, rest: String) -> String:
  match q:
    case FO.Req{m, a, k}:
      orphan_spell_mwindow(m, Wr.put_nat(a, orphan_spell_work(k, rest)))

def orphan_req_fits(q: FO.Req) -> Bool:
  match q:
    case FO.Req{m, a, k}:
      Bool.and(LawsBase.wire_mfits(m), LawsBase.wire_fits(a))

def orphan_due_spec(m: Maybe<&2, Nat>, +a: Nat, k: Or.Work) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+w}:
      match k:
        case Or.Idle{}:
          Nat.is_le(w, a)
        case Or.Ongoing{}:
          Nat.is_le(Nat.add(w, w), a)

def orphan_spell_answer(q: FO.Req) -> String:
  match q:
    case FO.Req{m, +a, +k}:
      Wr.put_bool(orphan_due_spec(m, a, k), orphan_spell_exit(orphan_exit_spec(k), ""))

law orphan_ffi_answers_spelled:
  for +q: FO.Req
  for fits: {orphan_req_fits(q) == True{} : Bool}
  {FO.ffi(orphan_spell_req(q, "")) == orphan_spell_answer(q) : String}

law orphan_ffi_left_over_spelled:
  for +q: FO.Req
  for fits: {orphan_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FO.ffi(orphan_spell_req(q, SCon{c, t})) == Wr.err("orphan: input left over") : String}

law orphan_ffi_unknown_work:
  for +m: Maybe<&2, Nat>
  for +a: Nat
  for fits: {Bool.and(LawsBase.wire_mfits(m), LawsBase.wire_fits(a)) == True{} : Bool}
  for +n: Nat
  for +rest: String
  {FO.ffi(orphan_spell_mwindow(m, Wr.put_nat(a, Wr.put_nat(2n+n, rest)))) == Wr.err("orphan: malformed request") : String}

law orphan_ffi_unknown_window:
  for +n: Nat
  for +rest: String
  {FO.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("orphan: malformed request") : String}

law orphan_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FO.ffi(s)) == False{} : Bool}
  exs q: FO.Req
  {(s, (orphan_req_fits(q), FO.ffi(s))) == (orphan_spell_req(q, ""), (True{}, orphan_spell_answer(q))) : String & (Bool & String)}

law orphan_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FO.ffi(s), Wr.err("orphan: malformed request")) == False{} : Bool}
  exs q: FO.Req
  exs rest: String
  {(s, orphan_req_fits(q)) == (orphan_spell_req(q, rest), True{}) : String & Bool}

law orphan_ffi_tags_example:
  {[FO.ffi("1,2,5,0,"), FO.ffi("1,2,1,0,"), FO.ffi("1,2,4,1,"), FO.ffi("1,2,3,1,"), FO.ffi("0,9,0,"), FO.ffi("1,2,5,2,"), FO.ffi("2,5,0,"), FO.ffi("1,2,5,0,x")] == ["T0,", "F0,", "T1,", "F1,", "F0,", Wr.err("orphan: malformed request"), Wr.err("orphan: malformed request"), Wr.err("orphan: input left over")] : List<&2, String>}

def ongoing_spec(work: Or.Work) -> Bool:
  match work:
    case Or.Idle{}:
      False{}
    case Or.Ongoing{}:
      True{}

def same_bool_spec(a: Bool, b: Bool) -> Bool:
  match a:
    case True{}:
      b
    case False{}:
      Bool.not(b)

def sound_spec(s: Or.St) -> Bool:
  match s:
    case Or.Live{w}:
      True{}
    case Or.Exited{d}:
      match d:
        case Or.Out{e, work, busy, aborted}:
          Bool.and(Bool.not(aborted), same_bool_spec(busy, ongoing_spec(work)))

law orphan_sound_iff:
  for +s: Or.St
  (Or.Sound(s) -> {sound_spec(s) == True{} : Bool}) & ({sound_spec(s) == True{} : Bool} -> Or.Sound(s))

def ow_drain(q: Nat) -> Nat:
  match q:
    case 0n:
      0n
    case 1n+p:
      p

def ow_apply(w: Or.W, e: Or.Ev) -> Or.W:
  match w:
    case Or.W{r, q, c, a}:
      match e:
        case Or.RunStart{}:
          Or.W{True{}, q, c, a}
        case Or.RunEnd{}:
          Or.W{False{}, q, c, a}
        case Or.Queue{}:
          Or.W{r, 1n+q, c, a}
        case Or.Drain{}:
          Or.W{r, ow_drain(q), c, a}
        case Or.CompactStart{}:
          Or.W{r, q, True{}, a}
        case Or.CompactEnd{}:
          Or.W{r, q, False{}, a}
        case Or.Gone{g}:
          Or.W{r, q, c, Nat.add(g, a)}
        case Or.Back{}:
          Or.W{r, q, c, 0n}

def or_due(m: Maybe<&2, Nat>, +a: Nat, k: Or.Work) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+w}:
      match k:
        case Or.Idle{}:
          Nat.is_le(w, a)
        case Or.Ongoing{}:
          Nat.is_le(Nat.add(w, w), a)

def ow_out(k: Or.Work) -> Or.Out:
  match k:
    case Or.Idle{}:
      Or.Out{Or.Shut{}, Or.Idle{}, False{}, False{}}
    case Or.Ongoing{}:
      Or.Out{Or.Handover{}, Or.Ongoing{}, True{}, False{}}

def ow_work(w: Or.W) -> Or.Work:
  match w:
    case Or.W{r, q, c, a}:
      match r:
        case True{}:
          Or.Ongoing{}
        case False{}:
          match q:
            case 0n:
              match c:
                case True{}:
                  Or.Ongoing{}
                case False{}:
                  Or.Idle{}
            case 1n+p:
              Or.Ongoing{}

def ow_check.put(due: Bool, +w: Or.W) -> Or.St:
  match due:
    case True{}:
      Or.Exited{ow_out(ow_work(w))}
    case False{}:
      Or.Live{w}

def ow_check(+window: Nat, +w: Or.W) -> Or.St:
  match w:
    case Or.W{r, q, c, +a}:
      ow_check.put(or_due(Some{window}, a, ow_work(Or.W{r, q, c, a})), Or.W{r, q, c, a})

def ow_step(+window: Nat, s: Or.St, e: Or.Ev) -> Or.St:
  match s:
    case Or.Live{w}:
      ow_check(window, ow_apply(w, e))
    case Or.Exited{d}:
      Or.Exited{d}

law orphan_step_spec:
  for +window: Nat
  for +s: Or.St
  for +e: Or.Ev
  {Or.step(window, s, e) == ow_step(window, s, e) : Or.St}

def ow_go(+window: Nat, evs: List<&2, Or.Ev>, s: Or.St) -> Or.St:
  match evs:
    case Nil{}:
      s
    case e <> rest:
      ow_go(window, rest, ow_step(window, s, e))

def ow_run(+window: Nat, evs: List<&2, Or.Ev>) -> Or.St:
  ow_go(window, evs, Or.Live{Or.W{False{}, 0n, False{}, 0n}})

law orphan_run_spec:
  for +window: Nat
  for +evs: List<&2, Or.Ev>
  {Or.run(window, evs) == ow_run(window, evs) : Or.St}
