import Base
import ../bend/doc_seen.bend as Ds
import ../bend/ffi_doc_seen.bend as Fds
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def seen.Inside(+n: Nat, iv: Ds.Iv) -> Bool:
  match iv:
    case Ds.Iv{lo, hi}:
      Bool.and(Nat.is_le(lo, n), Nat.is_le(n, hi))

def seen.In(+n: Nat, ivs: List<&2, Ds.Iv>) -> Bool:
  match ivs:
    case Nil{}:
      False{}
    case iv <> rest:
      Bool.or(seen.Inside(n, iv), seen.In(n, rest))

def seen.Sub(xs: List<&2, Nat>, +ivs: List<&2, Ds.Iv>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(seen.In(x, ivs), seen.Sub(rest, ivs))

def seen.NatIn(+n: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, n), seen.NatIn(n, rest))

def seen.Unseen.keep(+a: Ds.At, rest: List<&2, Ds.At>, s: Bool) -> List<&2, Ds.At>:
  match s:
    case True{}:
      rest
    case False{}:
      a <> rest

def seen.Unseen(+seen: List<&2, Ds.Iv>, ats: List<&2, Ds.At>) -> List<&2, Ds.At>:
  match ats:
    case Nil{}:
      Nil{}
    case +a <> rest:
      seen.Unseen.keep(a, seen.Unseen(seen, rest), seen.In(Ds.At.line(a), seen))

def seen.Fit(w: Maybe<&2, Nat>) -> Bool:
  match w:
    case None{}:
      False{}
    case Some{x}:
      Nat.is_le(x, Ds.cols)

def seen.Fits(us: List<&2, Ds.At>) -> Bool:
  match us:
    case Nil{}:
      True{}
    case a <> rest:
      match a:
        case Ds.At{n, w}:
          Bool.and(seen.Fit(w), seen.Fits(rest))

law edit_only_seen_lines:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for ok: {Ds.Step.applied(Ds.edit(seen, ats)) == True{} : Bool}
  {seen.Sub(Ds.lines(ats), seen) == True{} : Bool}

law edit_seen_applies:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for all: {seen.Sub(Ds.lines(ats), seen) == True{} : Bool}
  {Ds.Step.applied(Ds.edit(seen, ats)) == True{} : Bool}

law reveal_then_retry:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for few: {Nat.is_le(List.length(&2, Ds.At, ats), Ds.cap) == True{} : Bool}
  {Ds.Step.applied(Ds.edit(Ds.Step.seen(Ds.edit(seen, ats)), ats)) == seen.Fits(seen.Unseen(seen, ats)) : Bool}

law edit_reveal_marks:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for +n: Nat
  {seen.In(n, Ds.Step.seen(Ds.edit(seen, ats))) == Bool.or(seen.In(n, seen), Bool.and(Ds.Check.whole(Ds.check(seen, ats)), seen.NatIn(n, Ds.Check.unseen(Ds.check(seen, ats))))) : Bool}

law reject_names_unseen:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  {Ds.Check.unseen(Ds.check(seen, ats)) == Ds.lines(seen.Unseen(seen, ats)) : List<&2, Nat>}

law reject_one_seen:
  for +seen: List<&2, Ds.Iv>
  for +n: Nat
  for w: Maybe<&2, Nat>
  for s: {seen.In(n, seen) == True{} : Bool}
  {Ds.check(seen, [Ds.At{n, w}]) == Ds.Check{[], [], True{}} : Ds.Check}

law reject_one_past_end:
  for +seen: List<&2, Ds.Iv>
  for +n: Nat
  for u: {seen.In(n, seen) == False{} : Bool}
  {Ds.check(seen, [Ds.At{n, None{}}]) == Ds.Check{[n], [], False{}} : Ds.Check}

law reject_one_short:
  for +seen: List<&2, Ds.Iv>
  for +n: Nat
  for +x: Nat
  for u: {seen.In(n, seen) == False{} : Bool}
  for short: {Nat.is_le(x, 512n) == True{} : Bool}
  {Ds.check(seen, [Ds.At{n, Some{x}}]) == Ds.Check{[n], [Ds.Show{n, None{}}], True{}} : Ds.Check}

law reject_one_long:
  for +seen: List<&2, Ds.Iv>
  for +n: Nat
  for +x: Nat
  for u: {seen.In(n, seen) == False{} : Bool}
  for long: {Nat.is_le(x, 512n) == False{} : Bool}
  {Ds.check(seen, [Ds.At{n, Some{x}}]) == Ds.Check{[n], [Ds.Show{n, Some{512n}}], False{}} : Ds.Check}

law reject_joins:
  for +seen: List<&2, Ds.Iv>
  for +xs: List<&2, Ds.At>
  for +ys: List<&2, Ds.At>
  for few: {Nat.is_le(List.length(&2, Ds.At, seen.Unseen(seen, List.append(&2, Ds.At, xs, ys))), 40n) == True{} : Bool}
  {Ds.Check.shown(Ds.check(seen, List.append(&2, Ds.At, xs, ys))) == List.append(&2, Ds.Show, Ds.Check.shown(Ds.check(seen, xs)), Ds.Check.shown(Ds.check(seen, ys))) : List<&2, Ds.Show>} & {Ds.Check.whole(Ds.check(seen, List.append(&2, Ds.At, xs, ys))) == Bool.and(Ds.Check.whole(Ds.check(seen, xs)), Ds.Check.whole(Ds.check(seen, ys))) : Bool}

law reject_shows_first_40:
  for +seen: List<&2, Ds.Iv>
  for +xs: List<&2, Ds.At>
  for +ys: List<&2, Ds.At>
  for full: {List.length(&2, Ds.At, seen.Unseen(seen, xs)) == 40n : Nat}
  {Ds.Check.shown(Ds.check(seen, List.append(&2, Ds.At, xs, ys))) == Ds.Check.shown(Ds.check(seen, xs)) : List<&2, Ds.Show>}

law reject_many_not_whole:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for many: {Nat.is_le(List.length(&2, Ds.At, seen.Unseen(seen, ats)), 40n) == False{} : Bool}
  {Ds.Check.whole(Ds.check(seen, ats)) == False{} : Bool}

law reveal_example:
  {Ds.check([Ds.Iv{1n, 1n}], [Ds.At{1n, Some{3n}}, Ds.At{2n, None{}}, Ds.At{3n, Some{513n}}, Ds.At{4n, Some{512n}}]) == Ds.Check{[2n, 3n, 4n], [Ds.Show{3n, Some{512n}}, Ds.Show{4n, None{}}], False{}} : Ds.Check}

law retry_few_witness:
  exs ats: List<&2, Ds.At>
  {Nat.is_le(List.length(&2, Ds.At, ats), Ds.cap) == True{} : Bool}

law retry_applies_example:
  {Ds.Step.applied(Ds.edit(Ds.Step.seen(Ds.edit([Ds.Iv{1n, 1n}], [Ds.At{1n, Some{3n}}, Ds.At{2n, Some{512n}}])), [Ds.At{1n, Some{3n}}, Ds.At{2n, Some{512n}}])) == True{} : Bool}

law retry_rejected_example:
  {Ds.Step.applied(Ds.edit(Ds.Step.seen(Ds.edit([Ds.Iv{1n, 1n}], [Ds.At{2n, Some{3n}}, Ds.At{9n, None{}}])), [Ds.At{2n, Some{3n}}, Ds.At{9n, None{}}])) == False{} : Bool}

law seen_runs_example:
  {Ds.Check.unseen(Ds.check([Ds.Iv{9n, 2n}, Ds.Iv{1n, 3n}, Ds.Iv{7n, 9n}], [Ds.At{1n, None{}}, Ds.At{2n, None{}}, Ds.At{3n, None{}}, Ds.At{4n, None{}}, Ds.At{6n, None{}}, Ds.At{7n, None{}}, Ds.At{8n, None{}}, Ds.At{9n, None{}}, Ds.At{10n, None{}}])) == [4n, 6n, 10n] : List<&2, Nat>}

def seen.IvFit(iv: Ds.Iv) -> Bool:
  match iv:
    case Ds.Iv{lo, hi}:
      Bool.and(LawsBase.wire_fits(lo), LawsBase.wire_fits(hi))

def seen.IvsFit(ivs: List<&2, Ds.Iv>) -> Bool:
  match ivs:
    case Nil{}:
      True{}
    case iv <> rest:
      Bool.and(seen.IvFit(iv), seen.IvsFit(rest))

def seen.AtFit(a: Ds.At) -> Bool:
  match a:
    case Ds.At{n, w}:
      match w:
        case None{}:
          LawsBase.wire_fits(n)
        case Some{x}:
          Bool.and(LawsBase.wire_fits(n), LawsBase.wire_fits(x))

def seen.AtsFit(ats: List<&2, Ds.At>) -> Bool:
  match ats:
    case Nil{}:
      True{}
    case a <> rest:
      Bool.and(seen.AtFit(a), seen.AtsFit(rest))

def seen.WireFits(+seen: List<&2, Ds.Iv>, +ats: List<&2, Ds.At>) -> Bool:
  Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Ds.Iv, seen)), seen.IvsFit(seen)), Bool.and(LawsBase.wire_fits(List.length(&2, Ds.At, ats)), seen.AtsFit(ats)))

law seen_entry_refines:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for h: {seen.WireFits(seen, ats) == True{} : Bool}
  {Fds.ffi(Fds.put_req(seen, ats, "")) == Fds.put_check(Ds.check(seen, ats), "") : String}

law seen_entry_rejects_example:
  {Fds.ffi("1,1,") == Wr.err("doc_seen: malformed seen runs") : String} & {Fds.ffi("0,0,x") == Wr.err("doc_seen: input left over") : String}

law seen_wire_fits_example:
  {seen.WireFits([Ds.Iv{1n, 3n}], [Ds.At{2n, Some{80n}}, Ds.At{9n, None{}}]) == True{} : Bool}

def seen.spell_iv(iv: Ds.Iv, rest: String) -> String:
  match iv:
    case Ds.Iv{lo, hi}:
      Wr.put_nat(lo, Wr.put_nat(hi, rest))

def seen.spell_mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def seen.spell_at(a: Ds.At, rest: String) -> String:
  match a:
    case Ds.At{n, w}:
      Wr.put_nat(n, seen.spell_mnat(w, rest))

def seen.spell_seen(ivs: List<&2, Ds.Iv>, rest: String) -> String:
  Wr.put_list(~Ds.Iv, ~seen.spell_iv, ivs, rest)

def seen.spell_ats(ats: List<&2, Ds.At>, rest: String) -> String:
  Wr.put_list(~Ds.At, ~seen.spell_at, ats, rest)

def seen.spell_req(ivs: List<&2, Ds.Iv>, ats: List<&2, Ds.At>, rest: String) -> String:
  seen.spell_seen(ivs, seen.spell_ats(ats, rest))

def seen.spell_show(x: Ds.Show, rest: String) -> String:
  match x:
    case Ds.Show{n, c}:
      Wr.put_nat(n, seen.spell_mnat(c, rest))

def seen.spell_answer(c: Ds.Check) -> String:
  match c:
    case Ds.Check{u, s, w}:
      Wr.put_list(~Nat, ~Wr.put_nat, u, Wr.put_list(~Ds.Show, ~seen.spell_show, s, Wr.put_bool(w, "")))

def seen.SeenFits(+ivs: List<&2, Ds.Iv>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Ds.Iv, ivs)), seen.IvsFit(ivs))

def seen.AnchorsFit(+ats: List<&2, Ds.At>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Ds.At, ats)), seen.AtsFit(ats))

law seen_entry_answers_spelled:
  for +ivs: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for fits: {seen.WireFits(ivs, ats) == True{} : Bool}
  {Fds.ffi(seen.spell_req(ivs, ats, "")) == seen.spell_answer(Ds.check(ivs, ats)) : String}

law seen_entry_left_over_spelled:
  for +ivs: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  for fits: {seen.WireFits(ivs, ats) == True{} : Bool}
  for +c: Char
  for +rest: String
  {Fds.ffi(seen.spell_req(ivs, ats, SCon{c, rest})) == Wr.err("doc_seen: input left over") : String}

law seen_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(Fds.ffi(s)) == False{} : Bool}
  exs ivs: List<&2, Ds.Iv>
  exs ats: List<&2, Ds.At>
  {s == seen.spell_req(ivs, ats, "") : String} & {seen.WireFits(ivs, ats) == True{} : Bool}

law seen_entry_malformed_unless_seen:
  for +s: String
  for other: {String.eq(Fds.ffi(s), Wr.err("doc_seen: malformed seen runs")) == False{} : Bool}
  exs ivs: List<&2, Ds.Iv>
  exs t: String
  {s == seen.spell_seen(ivs, t) : String} & {seen.SeenFits(ivs) == True{} : Bool}

law seen_entry_malformed_unless_anchors:
  for +ivs: List<&2, Ds.Iv>
  for fits: {seen.SeenFits(ivs) == True{} : Bool}
  for +t: String
  for other: {String.eq(Fds.ffi(seen.spell_seen(ivs, t)), Wr.err("doc_seen: malformed anchors")) == False{} : Bool}
  exs ats: List<&2, Ds.At>
  exs rest: String
  {t == seen.spell_ats(ats, rest) : String} & {seen.AnchorsFit(ats) == True{} : Bool}

law seen_entry_tags_example:
  {[Fds.ffi("1,1,1,4,1,1,3,2,0,3,1,513,4,1,512,"), Fds.ffi("1,1,3,1,2,1,5,"), Fds.ffi("0,1,2,1,3,"), Fds.ffi("1,1,"), Fds.ffi("0,1,2,2,0,"), Fds.ffi("0,"), Fds.ffi("0,0,0,")] == ["3,2,3,4,2,3,1,512,4,0,F", "0,0,T", "1,2,1,2,0,T", Wr.err("doc_seen: malformed seen runs"), Wr.err("doc_seen: malformed anchors"), Wr.err("doc_seen: malformed anchors"), Wr.err("doc_seen: input left over")] : List<&2, String>}

def seen.HeldLive(+n: Nat, +live: Nat, log: List<&2, Ds.Rec>) -> Bool:
  match log:
    case Nil{}:
      False{}
    case r <> rest:
      match r:
        case Ds.Rec{t, s}:
          Bool.or(Bool.and(Nat.is_eq(t, live), seen.In(n, s)), seen.HeldLive(n, live, rest))

law reload_splits:
  for +live: Nat
  for +xs: List<&2, Ds.Rec>
  for +ys: List<&2, Ds.Rec>
  {Ds.reload(live, List.append(&2, Ds.Rec, xs, ys)) == List.append(&2, Ds.Rec, Ds.reload(live, xs), Ds.reload(live, ys)) : List<&2, Ds.Rec>}

law reload_keeps_live:
  for +live: Nat
  for +s: List<&2, Ds.Iv>
  {Ds.reload(live, [Ds.Rec{live, s}]) == [Ds.Rec{live, s}] : List<&2, Ds.Rec>}

law reload_drops_stale:
  for +live: Nat
  for +t: Nat
  for +s: List<&2, Ds.Iv>
  for ne: {Nat.is_eq(t, live) == False{} : Bool}
  {Ds.reload(live, [Ds.Rec{t, s}]) == [] : List<&2, Ds.Rec>}

law reload_sees_exactly_the_live_records:
  for +n: Nat
  for +live: Nat
  for +log: List<&2, Ds.Rec>
  {seen.In(n, Ds.restored(Ds.reload(live, log))) == seen.HeldLive(n, live, log) : Bool}

law reload_example:
  {Ds.restored(Ds.reload(5n, [Ds.Rec{5n, [Ds.Iv{1n, 3n}]}, Ds.Rec{7n, [Ds.Iv{4n, 4n}]}, Ds.Rec{5n, [Ds.Iv{9n, 9n}]}])) == [Ds.Iv{1n, 3n}, Ds.Iv{9n, 9n}] : List<&2, Ds.Iv>} & {Ds.reload(9n, [Ds.Rec{5n, [Ds.Iv{1n, 3n}]}, Ds.Rec{7n, [Ds.Iv{4n, 4n}]}]) == [] : List<&2, Ds.Rec>}

def seen.After.go(whole: Bool, u: List<&2, Ds.Iv>, seen: List<&2, Ds.Iv>) -> List<&2, Ds.Iv>:
  match whole:
    case True{}:
      List.append(&2, Ds.Iv, u, seen)
    case False{}:
      seen

def seen.Points(xs: List<&2, Nat>) -> List<&2, Ds.Iv>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      Ds.Iv{x, x} <> seen.Points(rest)

def seen.Whole(+us: List<&2, Ds.At>) -> Bool:
  Bool.and(Nat.is_le(List.length(&2, Ds.At, us), Ds.cap), seen.Fits(us))

def seen.After(+seen: List<&2, Ds.Iv>, +us: List<&2, Ds.At>) -> List<&2, Ds.Iv>:
  seen.After.go(seen.Whole(us), seen.Points(Ds.lines(us)), seen)

law edit_marks_whole_reveal:
  for +seen: List<&2, Ds.Iv>
  for +ats: List<&2, Ds.At>
  {Ds.Step.seen(Ds.edit(seen, ats)) == seen.After(seen, seen.Unseen(seen, ats)) : List<&2, Ds.Iv>}
