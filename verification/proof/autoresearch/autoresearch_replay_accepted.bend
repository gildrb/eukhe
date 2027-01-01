import Base
import ../../bend/ffi_autoresearch.bend as F
import ../../bend/autoresearch/state.bend as S
import ../../laws/autoresearch/model.bend as M
import ../../laws/autoresearch/entry.bend as AutoresearchEntry
import ./base/entry.bend as LAE
import ./autoresearch_entry_answers.bend as PAnswers
import ./step_refines_spec.bend as PRefines

def replay.took(eff: S.Eff, stop: Bool, -s: S.St) -> {AutoresearchEntry.ar_took_reply(AutoresearchEntry.ar_w_res(S.Took{s, eff, stop})) == True{} : Bool}:
  match eff stop:
    case S.Nothing{} False{}:
      {==}
    case S.Nothing{} True{}:
      {==}
    case S.Commit{} False{}:
      {==}
    case S.Commit{} True{}:
      {==}
    case S.Reset{} False{}:
      {==}
    case S.Reset{} True{}:
      {==}

def replay.event(+r: S.Res, +s: S.St, +e: S.Ev, +qs: List<&2, F.Q>, +accepted: List<&2, F.Q>, -expected: S.St, +more: List<&2, F.Q>, answer: {F.step(F.Live{s}, AutoresearchEntry.ar_w_ev(e)) == (F.Live{M.ar_after(r, s)}, AutoresearchEntry.ar_w_res(r)) : F.St & String}, ih: AutoresearchEntry.ar_recovery(qs, accepted, F.Live{M.ar_after(r, s)}, expected, more)) -> AutoresearchEntry.ar_recovery(F.QEv{e} <> qs, AutoresearchEntry.ar_retain(r, e, accepted), F.Live{s}, expected, more):
  match r:
    case S.Refuse{why}:
      %Equal.sym(F.St & String, F.step(F.Live{s}, AutoresearchEntry.ar_w_ev(e)), (F.Live{s}, AutoresearchEntry.ar_w_res(S.Refuse{why})), answer) : {AutoresearchEntry.ar_record(AutoresearchEntry.ar_took_reply(AutoresearchEntry.ar_reply_of(_)), e, AutoresearchEntry.ar_journal(qs, AutoresearchEntry.ar_state(_))) == accepted : List<&2, F.Q>} & {AutoresearchEntry.ar_all_took(AutoresearchEntry.ar_replies(accepted, F.Live{s})) == True{} : Bool} & AutoresearchEntry.ar_resume(more, AutoresearchEntry.ar_feed(accepted, F.Live{s}), AutoresearchEntry.ar_feed(qs, AutoresearchEntry.ar_state(_)), expected)
      ih
    case S.Took{next, eff, stop}:
      (recorded, tail) = ih
      %Equal.sym(F.St & String, F.step(F.Live{s}, AutoresearchEntry.ar_w_ev(e)), (F.Live{next}, AutoresearchEntry.ar_w_res(S.Took{next, eff, stop})), answer) : {AutoresearchEntry.ar_record(AutoresearchEntry.ar_took_reply(AutoresearchEntry.ar_reply_of(_)), e, AutoresearchEntry.ar_journal(qs, AutoresearchEntry.ar_state(_))) == F.QEv{e} <> accepted : List<&2, F.Q>} & {AutoresearchEntry.ar_all_took(AutoresearchEntry.ar_reply_of(_) <> AutoresearchEntry.ar_replies(accepted, AutoresearchEntry.ar_state(_))) == True{} : Bool} & AutoresearchEntry.ar_resume(more, AutoresearchEntry.ar_feed(accepted, AutoresearchEntry.ar_state(_)), AutoresearchEntry.ar_feed(qs, AutoresearchEntry.ar_state(_)), expected)
      %Equal.sym(Bool, AutoresearchEntry.ar_took_reply(AutoresearchEntry.ar_w_res(S.Took{next, eff, stop})), True{}, replay.took(eff, stop, next)) : {AutoresearchEntry.ar_record(_, e, AutoresearchEntry.ar_journal(qs, F.Live{next})) == F.QEv{e} <> accepted : List<&2, F.Q>} & {Bool.and(_, AutoresearchEntry.ar_all_took(AutoresearchEntry.ar_replies(accepted, F.Live{next}))) == True{} : Bool} & AutoresearchEntry.ar_resume(more, AutoresearchEntry.ar_feed(accepted, F.Live{next}), AutoresearchEntry.ar_feed(qs, F.Live{next}), expected)
      (Equal.cong(List<&2, F.Q>, List<&2, F.Q>, xs => F.QEv{e} <> xs, AutoresearchEntry.ar_journal(qs, F.Live{next}), accepted, recorded), tail)

def replay.answer(+s: S.St, +e: S.Ev, fits: {AutoresearchEntry.ar_fits_ev(e) == True{} : Bool}) -> {F.step(F.Live{s}, AutoresearchEntry.ar_w_ev(e)) == (F.Live{M.ar_after(AutoresearchEntry.ar_frozen(s, e), s)}, AutoresearchEntry.ar_w_res(AutoresearchEntry.ar_frozen(s, e))) : F.St & String}:
  %M.step_refines_spec(s, e) : {F.step(F.Live{s}, AutoresearchEntry.ar_w_ev(e)) == (F.Live{M.ar_after(_, s)}, AutoresearchEntry.ar_w_res(_)) : F.St & String}
  AutoresearchEntry.autoresearch_entry_answers(s, F.QEv{e}, fits)

def replay.go(qs: List<&2, F.Q>, +s: S.St, +more: List<&2, F.Q>, fits: {AutoresearchEntry.ar_all_fit(qs) == True{} : Bool}) -> AutoresearchEntry.ar_recovery(qs, AutoresearchEntry.ar_accepted(qs, s), F.Live{s}, AutoresearchEntry.ar_frozen_end(qs, s), more):
  match qs:
    case Nil{}:
      ({==}, ({==}, ({==}, ({==}, ({==}, {==})))))
    case F.QSnap{} <> +rest:
      %Equal.sym(F.St & String, F.step(F.Live{s}, AutoresearchEntry.ar_w_req(F.QSnap{})), (F.Live{s}, AutoresearchEntry.ar_w_snap(s)), AutoresearchEntry.autoresearch_entry_answers(s, F.QSnap{}, {==})) : {AutoresearchEntry.ar_journal(rest, AutoresearchEntry.ar_state(_)) == AutoresearchEntry.ar_accepted(rest, s) : List<&2, F.Q>} & {AutoresearchEntry.ar_all_took(AutoresearchEntry.ar_replies(AutoresearchEntry.ar_accepted(rest, s), F.Live{s})) == True{} : Bool} & AutoresearchEntry.ar_resume(more, AutoresearchEntry.ar_feed(AutoresearchEntry.ar_accepted(rest, s), F.Live{s}), AutoresearchEntry.ar_feed(rest, AutoresearchEntry.ar_state(_)), AutoresearchEntry.ar_frozen_end(rest, s))
      replay.go(rest, s, more, fits)
    case F.QEv{+e} <> +rest:
      +f = fits
      +r = AutoresearchEntry.ar_frozen(s, e)
      +next = M.ar_after(r, s)
      answer = replay.answer(s, e, LAE.ae.l(AutoresearchEntry.ar_fits_ev(e), AutoresearchEntry.ar_all_fit(rest), f))
      ih = replay.go(rest, next, more, LAE.ae.r(AutoresearchEntry.ar_fits_ev(e), AutoresearchEntry.ar_all_fit(rest), f))
      replay.event(r, s, e, rest, AutoresearchEntry.ar_accepted(rest, next), AutoresearchEntry.ar_frozen_end(rest, next), more, answer, ih)

def AutoresearchEntry.autoresearch_replay_accepted(history, more, fits):
  replay.go(history, S.St.empty(), more, fits)
