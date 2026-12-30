import Base
import ../bend/doc_commit.bend as Cm
import ../bend/ffi_doc_commit.bend as FCm
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law edit_reports_what_landed:
  for +fs: List<&2, Cm.Doc>
  {Cm.reported(Cm.reply(fs)) == Cm.landed(fs) : List<&2, Nat>}

law edit_all_or_nothing_on_conflict:
  for +pre: List<&2, Cm.Doc>
  for +k: Cm.Op
  for +x: Cm.Fault
  for +post: List<&2, Cm.Doc>
  {Cm.landed(List.append(&2, Cm.Doc, pre, Cm.Doc{k, True{}, x} <> post)) == Nil{} : List<&2, Nat>}

law edit_lands_every_file:
  for +fs: List<&2, Cm.Doc>
  for same: {Cm.conflict(fs) == False{} : Bool}
  for sound: {Cm.failing(fs) == False{} : Bool}
  {Cm.landed(fs) == Cm.ids(fs, 0n) : List<&2, Nat>}

def dg(v: Nat) -> String:
  match v:
    case 0n:
      ""
    case 1n+m:
      SCon{'a', dg(m)}

def dgs(s: List<&2, Nat>) -> List<&2, String>:
  match s:
    case Nil{}:
      Nil{}
    case v <> rest:
      dg(v) <> dgs(rest)

def wrote(w: Cm.Wt) -> Bool:
  match w:
    case Cm.Wt{ok, d, s}:
      ok

def wt_disk(w: Cm.Wt) -> Maybe<&2, Nat>:
  match w:
    case Cm.Wt{ok, d, s}:
      d

def wt_seen(w: Cm.Wt) -> List<&2, Nat>:
  match w:
    case Cm.Wt{ok, d, s}:
      s

def proceeds(g: Cm.Gate) -> Bool:
  match g:
    case Cm.Proceed{}:
      True{}
    case Cm.Unseen{}:
      False{}
    case Cm.Stale{}:
      False{}

law write_refused_keeps_all:
  for +d: Maybe<&2, Nat>
  for +s: List<&2, Nat>
  for +c: Nat
  for no: {wrote(Cm.write(d, s, c)) == False{} : Bool}
  {Cm.write(d, s, c) == Cm.Wt{False{}, d, s} : Cm.Wt}

law write_accepted_records_it:
  for +d: Maybe<&2, Nat>
  for +s: List<&2, Nat>
  for +c: Nat
  for yes: {wrote(Cm.write(d, s, c)) == True{} : Bool}
  {wt_disk(Cm.write(d, s, c)) == Some{c} : Maybe<&2, Nat>} & {dgs(wt_seen(Cm.write(d, s, c))) == Cm.seen(dg(c), dgs(s)) : List<&2, String>}

law write_is_gate:
  for +v: Nat
  for +s: List<&2, Nat>
  for +c: Nat
  for e: Bool
  {wrote(Cm.write(Some{v}, s, c)) == proceeds(Cm.gate(Cm.OnSeen{dgs(s)}, Cm.Present{dg(v), e})) : Bool} & {wrote(Cm.write(None{}, s, c)) == proceeds(Cm.gate(Cm.OnSeen{dgs(s)}, Cm.Absent{})) : Bool}

type EntAt is Data:
  EntAt{pre: List<&2, Cm.Entry>, body: Nat, post: List<&2, Cm.Entry>}

def ent_at(w: EntAt, n: Nat) -> List<&2, Cm.Entry>:
  match w:
    case EntAt{pre, b, post}:
      List.append(&2, Cm.Entry, pre, Cm.Entry{n, b} <> post)

law move_has_named:
  for +pre: List<&2, Cm.Entry>
  for +n: Nat
  for +b: Nat
  for +post: List<&2, Cm.Entry>
  {Cm.has(n, List.append(&2, Cm.Entry, pre, Cm.Entry{n, b} <> post)) == True{} : Bool}

law move_has_only_named:
  for +n: Nat
  for +es: List<&2, Cm.Entry>
  for taken: {Cm.has(n, es) == True{} : Bool}
  exs w: EntAt
  {es == ent_at(w, n) : List<&2, Cm.Entry>}

law move_refused_when_taken:
  for +s: Nat
  for +pre: List<&2, Cm.Entry>
  for +t: Nat
  for +b: Nat
  for +post: List<&2, Cm.Entry>
  {Cm.move(s, t, List.append(&2, Cm.Entry, pre, Cm.Entry{t, b} <> post)) == Cm.Mv{False{}, List.append(&2, Cm.Entry, pre, Cm.Entry{t, b} <> post)} : Cm.Mv}

law move_done_when_free:
  for +s: Nat
  for +t: Nat
  for +es: List<&2, Cm.Entry>
  for free: {Cm.has(t, es) == False{} : Bool}
  {Cm.Mv.ok(Cm.move(s, t, es)) == True{} : Bool} & {List.length(&2, Cm.Entry, Cm.Mv.es(Cm.move(s, t, es))) == List.length(&2, Cm.Entry, es) : Nat}

law move_renames_source_in_place:
  for +s: Nat
  for +t: Nat
  for +pre: List<&2, Cm.Entry>
  for +b: Nat
  for +post: List<&2, Cm.Entry>
  for free: {Cm.has(t, List.append(&2, Cm.Entry, pre, Cm.Entry{s, b} <> post)) == False{} : Bool}
  {List.get(&2, Cm.Entry, Cm.Mv.es(Cm.move(s, t, List.append(&2, Cm.Entry, pre, Cm.Entry{s, b} <> post))), List.length(&2, Cm.Entry, pre)) == Some{Cm.Entry{t, b}} : Maybe<&2, Cm.Entry>}

law move_keeps_other_files_in_place:
  for +s: Nat
  for +t: Nat
  for +pre: List<&2, Cm.Entry>
  for +m: Nat
  for +b: Nat
  for +post: List<&2, Cm.Entry>
  for free: {Cm.has(t, List.append(&2, Cm.Entry, pre, Cm.Entry{m, b} <> post)) == False{} : Bool}
  for other: {Nat.is_eq(m, s) == False{} : Bool}
  {List.get(&2, Cm.Entry, Cm.Mv.es(Cm.move(s, t, List.append(&2, Cm.Entry, pre, Cm.Entry{m, b} <> post))), List.length(&2, Cm.Entry, pre)) == Some{Cm.Entry{m, b}} : Maybe<&2, Cm.Entry>}

law move_moves:
  for +s: Nat
  for +t: Nat
  for +es: List<&2, Cm.Entry>
  for free: {Cm.has(t, es) == False{} : Bool}
  for from: {Cm.has(s, es) == True{} : Bool}
  {Cm.Mv.ok(Cm.move(s, t, es)) == True{} : Bool} & {Cm.has(s, Cm.Mv.es(Cm.move(s, t, es))) == False{} : Bool} & {Cm.get(t, Cm.Mv.es(Cm.move(s, t, es))) == Cm.get(s, es) : Maybe<&2, Nat>}

law temp_sweep_never_held:
  for +pre: List<&2, Cm.Temp>
  for +i: Nat
  for +k: Cm.Sort
  for +post: List<&2, Cm.Temp>
  {Cm.sweep(List.append(&2, Cm.Temp, pre, Cm.Temp{i, k, True{}} <> post)) == List.append(&2, Cm.Temp, Cm.sweep(pre), Cm.sweep(post)) : List<&2, Cm.Temp>}

law temp_sweep_only_own:
  for +pre: List<&2, Cm.Temp>
  for +i: Nat
  for +k: Cm.Sort
  for +h: Bool
  for +post: List<&2, Cm.Temp>
  for other: {Cm.Sort.own(k) == False{} : Bool}
  {Cm.sweep(List.append(&2, Cm.Temp, pre, Cm.Temp{i, k, h} <> post)) == List.append(&2, Cm.Temp, Cm.sweep(pre), Cm.sweep(post)) : List<&2, Cm.Temp>}

law temp_sweep_removes_free:
  for +pre: List<&2, Cm.Temp>
  for +i: Nat
  for +post: List<&2, Cm.Temp>
  {Cm.sweep(List.append(&2, Cm.Temp, pre, Cm.Temp{i, Cm.Own{}, False{}} <> post)) == List.append(&2, Cm.Temp, Cm.sweep(pre), Cm.Temp{i, Cm.Own{}, False{}} <> Cm.sweep(post)) : List<&2, Cm.Temp>}

def tmp_prefix(h: String) -> String:
  String.append(".eukhe-tmp-", String.append(h, "-"))

def sp_sort.pick(own: Bool, temp: Bool) -> Cm.Sort:
  match own:
    case True{}:
      Cm.Own{}
    case False{}:
      match temp:
        case True{}:
          Cm.Foreign{}
        case False{}:
          Cm.Plain{}

def sp_sort(+h: String, +n: String) -> Cm.Sort:
  sp_sort.pick(String.starts_with(n, tmp_prefix(h)), String.starts_with(n, ".eukhe-tmp-"))

def sp_temps(+h: String, es: List<&2, Cm.Ent>, +i: Nat) -> List<&2, Cm.Temp>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Cm.Ent{n, held}:
          Cm.Temp{i, sp_sort(h, n), held} <> sp_temps(h, rest, 1n+i)

def sp_ids(ts: List<&2, Cm.Temp>) -> List<&2, Nat>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      match t:
        case Cm.Temp{i, k, held}:
          i <> sp_ids(rest)

law temp_sweep_is_shipped:
  for +h: String
  for +es: List<&2, Cm.Ent>
  {Cm.gone(h, es) == sp_ids(Cm.sweep(sp_temps(h, es, 0n))) : List<&2, Nat>}

def sp_go(c: Cm.Check) -> Bool:
  match c:
    case Cm.Go{}:
      True{}
    case Cm.Stop{at, why}:
      False{}

def sp_mets(fs: List<&2, Cm.Doc>) -> List<&2, Cm.Met>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      match f:
        case Cm.Doc{k, c, x}:
          Cm.Met{c, False{}} <> sp_mets(rest)

def sp_pub(k: Cm.Op, x: Cm.Fault) -> Cm.Pub:
  match k:
    case Cm.Update{}:
      match x:
        case Cm.Clean{}:
          Cm.Updated{Cm.Placed{True{}}}
        case Cm.Sync{}:
          Cm.Updated{Cm.Placed{False{}}}
        case Cm.Publish{}:
          Cm.Updated{Cm.NotPlaced{}}
        case Cm.Remove{}:
          Cm.Updated{Cm.Placed{True{}}}
    case Cm.Moving{}:
      match x:
        case Cm.Clean{}:
          Cm.Moved{Cm.Placed{True{}}, True{}}
        case Cm.Sync{}:
          Cm.Moved{Cm.Placed{False{}}, True{}}
        case Cm.Publish{}:
          Cm.Moved{Cm.NotPlaced{}, True{}}
        case Cm.Remove{}:
          Cm.Moved{Cm.Placed{True{}}, False{}}

def sp_out(o: Cm.Outcome) -> Cm.Out:
  match o:
    case Cm.Lands{w}:
      match w:
        case Cm.NoWarn{}:
          Cm.Landed{False{}}
        case Cm.SyncWarn{}:
          Cm.Landed{True{}}
        case Cm.RemoveWarn{}:
          Cm.Landed{True{}}
    case Cm.Fails{}:
      Cm.Failed{}

def sp_landed(o: Cm.Outcome) -> Bool:
  match o:
    case Cm.Lands{w}:
      True{}
    case Cm.Fails{}:
      False{}

def sp_written(ns: List<&2, Cm.Note>, +n: Nat) -> List<&2, Nat>:
  match ns:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Cm.Written{}:
          n <> sp_written(rest, 1n+n)
        case Cm.Untouched{}:
          sp_written(rest, 1n+n)
        case Cm.Unwritten{}:
          sp_written(rest, 1n+n)
        case Cm.Skipped{k}:
          sp_written(rest, 1n+n)

def sp_reported(v: Cm.Verdict) -> List<&2, Nat>:
  match v:
    case Cm.Failure{}:
      Nil{}
    case Cm.Summary{ns, p}:
      sp_written(ns, 0n)

def sp_untried(fs: List<&2, Cm.Doc>) -> List<&2, Cm.Fate>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      Cm.Untried{} <> sp_untried(rest)

def sp_fates.pick(+o: Cm.Outcome, go: List<&2, Cm.Fate>, stop: List<&2, Cm.Fate>) -> List<&2, Cm.Fate>:
  match o:
    case Cm.Lands{w}:
      Cm.Wrote{o} <> go
    case Cm.Fails{}:
      Cm.Wrote{o} <> stop

def sp_fates(fs: List<&2, Cm.Doc>) -> List<&2, Cm.Fate>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> +rest:
      match f:
        case Cm.Doc{k, c, x}:
          sp_fates.pick(Cm.outcome(sp_pub(k, x)), sp_fates(rest), sp_untried(rest))

def sp_w_met(m: Cm.Met, rest: String) -> String:
  match m:
    case Cm.Met{c, t}:
      Wr.put_bool(c, Wr.put_bool(t, rest))

def sp_w_placed(x: Cm.Placed, rest: String) -> String:
  match x:
    case Cm.NotPlaced{}:
      Wr.put_nat(0n, rest)
    case Cm.Placed{s}:
      Wr.put_nat(1n, Wr.put_bool(s, rest))

def sp_w_pub(p: Cm.Pub, rest: String) -> String:
  match p:
    case Cm.Updated{x}:
      Wr.put_nat(0n, sp_w_placed(x, rest))
    case Cm.Deleted{r}:
      Wr.put_nat(1n, Wr.put_bool(r, rest))
    case Cm.Moved{x, r}:
      Wr.put_nat(2n, sp_w_placed(x, Wr.put_bool(r, rest)))

def sp_w_outcome(o: Cm.Outcome, rest: String) -> String:
  match o:
    case Cm.Lands{w}:
      match w:
        case Cm.NoWarn{}:
          Wr.put_nat(0n, Wr.put_nat(0n, rest))
        case Cm.SyncWarn{}:
          Wr.put_nat(0n, Wr.put_nat(1n, rest))
        case Cm.RemoveWarn{}:
          Wr.put_nat(0n, Wr.put_nat(2n, rest))
    case Cm.Fails{}:
      Wr.put_nat(1n, rest)

def sp_w_fate(f: Cm.Fate, rest: String) -> String:
  match f:
    case Cm.Noop{}:
      Wr.put_nat(0n, rest)
    case Cm.Wrote{o}:
      Wr.put_nat(1n, sp_w_outcome(o, rest))
    case Cm.Untried{}:
      Wr.put_nat(2n, rest)

def sp_w_base(b: Cm.Base, rest: String) -> String:
  match b:
    case Cm.OnSeen{xs}:
      Wr.put_nat(0n, Wr.put_list(~String, ~Wr.put_str, xs, rest))
    case Cm.OnBytes{}:
      Wr.put_nat(1n, rest)

def sp_w_disk(d: Cm.Disk, rest: String) -> String:
  match d:
    case Cm.Absent{}:
      Wr.put_nat(0n, rest)
    case Cm.Present{g, e}:
      Wr.put_nat(1n, Wr.put_str(g, Wr.put_bool(e, rest)))

def sp_w_ent(e: Cm.Ent, rest: String) -> String:
  match e:
    case Cm.Ent{n, h}:
      Wr.put_str(n, Wr.put_bool(h, rest))

def sp_w_req(q: FCm.Req, rest: String) -> String:
  match q:
    case FCm.QCheck{ms}:
      Wr.put_nat(0n, Wr.put_list(~Cm.Met, ~sp_w_met, ms, rest))
    case FCm.QPublish{p}:
      Wr.put_nat(1n, sp_w_pub(p, rest))
    case FCm.QAnswer{fs}:
      Wr.put_nat(2n, Wr.put_list(~Cm.Fate, ~sp_w_fate, fs, rest))
    case FCm.QGate{b, d}:
      Wr.put_nat(3n, sp_w_base(b, sp_w_disk(d, rest)))
    case FCm.QSeen{d, xs}:
      Wr.put_nat(4n, Wr.put_str(d, Wr.put_list(~String, ~Wr.put_str, xs, rest)))
    case FCm.QPrefix{h}:
      Wr.put_nat(5n, Wr.put_str(h, rest))
    case FCm.QSweep{h, es}:
      Wr.put_nat(6n, Wr.put_str(h, Wr.put_list(~Cm.Ent, ~sp_w_ent, es, rest)))

def sp_w_check(c: Cm.Check) -> String:
  match c:
    case Cm.Go{}:
      Wr.put_nat(0n, "")
    case Cm.Stop{at, why}:
      match why:
        case Cm.Changed{}:
          Wr.put_nat(1n, Wr.put_nat(at, Wr.put_nat(0n, "")))
        case Cm.Taken{}:
          Wr.put_nat(1n, Wr.put_nat(at, Wr.put_nat(1n, "")))

def sp_w_note(x: Cm.Note, rest: String) -> String:
  match x:
    case Cm.Untouched{}:
      Wr.put_nat(0n, rest)
    case Cm.Written{}:
      Wr.put_nat(1n, rest)
    case Cm.Unwritten{}:
      Wr.put_nat(2n, rest)
    case Cm.Skipped{k}:
      Wr.put_nat(3n, Wr.put_nat(k, rest))

def sp_w_verdict(v: Cm.Verdict) -> String:
  match v:
    case Cm.Failure{}:
      Wr.put_nat(0n, "")
    case Cm.Summary{ns, p}:
      Wr.put_nat(1n, Wr.put_list(~Cm.Note, ~sp_w_note, ns, Wr.put_bool(p, "")))

def sp_w_gate(g: Cm.Gate) -> String:
  match g:
    case Cm.Proceed{}:
      Wr.put_nat(0n, "")
    case Cm.Unseen{}:
      Wr.put_nat(1n, "")
    case Cm.Stale{}:
      Wr.put_nat(2n, "")

def sp_w_reply(q: FCm.Req) -> String:
  match q:
    case FCm.QCheck{ms}:
      sp_w_check(Cm.check(ms))
    case FCm.QPublish{p}:
      sp_w_outcome(Cm.outcome(p), "")
    case FCm.QAnswer{fs}:
      sp_w_verdict(Cm.answer(fs))
    case FCm.QGate{b, d}:
      sp_w_gate(Cm.gate(b, d))
    case FCm.QSeen{d, xs}:
      Wr.put_list(~String, ~Wr.put_str, Cm.seen(d, xs), "")
    case FCm.QPrefix{h}:
      Wr.put_str(tmp_prefix(h), "")
    case FCm.QSweep{h, es}:
      Wr.put_list(~Nat, ~Wr.put_nat, Cm.gone(h, es), "")

def sp_fit_strs(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(LawsBase.wire_fits(String.length(x)), sp_fit_strs(rest))

def sp_fit_ents(es: List<&2, Cm.Ent>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> rest:
      match e:
        case Cm.Ent{n, h}:
          Bool.and(LawsBase.wire_fits(String.length(n)), sp_fit_ents(rest))

def sp_fit_base(b: Cm.Base) -> Bool:
  match b:
    case Cm.OnSeen{+xs}:
      Bool.and(LawsBase.wire_fits(List.length(&2, String, xs)), sp_fit_strs(xs))
    case Cm.OnBytes{}:
      True{}

def sp_fit_disk(d: Cm.Disk) -> Bool:
  match d:
    case Cm.Absent{}:
      True{}
    case Cm.Present{g, e}:
      LawsBase.wire_fits(String.length(g))

def sp_fit_req(q: FCm.Req) -> Bool:
  match q:
    case FCm.QCheck{ms}:
      LawsBase.wire_fits(List.length(&2, Cm.Met, ms))
    case FCm.QPublish{p}:
      True{}
    case FCm.QAnswer{fs}:
      LawsBase.wire_fits(List.length(&2, Cm.Fate, fs))
    case FCm.QGate{b, d}:
      Bool.and(sp_fit_base(b), sp_fit_disk(d))
    case FCm.QSeen{d, +xs}:
      Bool.and(LawsBase.wire_fits(String.length(d)), Bool.and(LawsBase.wire_fits(List.length(&2, String, xs)), sp_fit_strs(xs)))
    case FCm.QPrefix{h}:
      LawsBase.wire_fits(String.length(h))
    case FCm.QSweep{h, +es}:
      Bool.and(LawsBase.wire_fits(String.length(h)), Bool.and(LawsBase.wire_fits(List.length(&2, Cm.Ent, es)), sp_fit_ents(es)))

law commit_check_is_conflict:
  for +fs: List<&2, Cm.Doc>
  {sp_go(Cm.check(sp_mets(fs))) == Bool.not(Cm.conflict(fs)) : Bool}

law commit_outcome_is_publish:
  for +k: Cm.Op
  for +c: Bool
  for +x: Cm.Fault
  {sp_out(Cm.outcome(sp_pub(k, x))) == Cm.publish(Cm.Doc{k, c, x}) : Cm.Out}

law commit_answer_is_reply:
  for +fs: List<&2, Cm.Doc>
  for clean: {Cm.conflict(fs) == False{} : Bool}
  {sp_reported(Cm.answer(sp_fates(fs))) == Cm.reported(Cm.reply(fs)) : List<&2, Nat>}

law commit_choices_example:
  {Cm.check([Cm.Met{False{}, False{}}, Cm.Met{False{}, True{}}, Cm.Met{True{}, False{}}]) == Cm.Stop{1n, Cm.Taken{}} : Cm.Check} & {Cm.outcome(Cm.Moved{Cm.Placed{False{}}, False{}}) == Cm.Lands{Cm.RemoveWarn{}} : Cm.Outcome} & {[Cm.answer([Cm.Wrote{Cm.Fails{}}, Cm.Untried{}]), Cm.answer([Cm.Noop{}, Cm.Wrote{Cm.Lands{Cm.NoWarn{}}}, Cm.Wrote{Cm.Fails{}}, Cm.Untried{}])] == [Cm.Failure{}, Cm.Summary{[Cm.Untouched{}, Cm.Written{}, Cm.Unwritten{}, Cm.Skipped{2n}], True{}}] : List<&2, Cm.Verdict>} & {[Cm.gate(Cm.OnSeen{["ab", "cd"]}, Cm.Present{"cd", False{}}), Cm.gate(Cm.OnSeen{["ab"]}, Cm.Present{"a", False{}})] == [Cm.Proceed{}, Cm.Unseen{}] : List<&2, Cm.Gate>} & {Cm.gone("beef", [Cm.Ent{".eukhe-tmp-beef-12-0", False{}}, Cm.Ent{".eukhe-tmp-beef-13-0", True{}}, Cm.Ent{"o", False{}}, Cm.Ent{".eukhe-tmp-dead-1-0", False{}}]) == [0n] : List<&2, Nat>}

law commit_entry_answers:
  for +q: FCm.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FCm.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law commit_entry_reads:
  for +q: FCm.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FCm.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FCm.Req>}

law commit_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCm.ffi(s)) == False{} : Bool}
  exs r: FCm.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law commit_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FCm.ffi(s)) == True{} : Bool}
  {FCm.ffi(s) == Wr.err("doc_commit: malformed request") : String}

law commit_entry_example:
  {[FCm.ffi("0,3,FFFTTF"), FCm.ffi("1,2,1,TF"), FCm.ffi("2,4,0,1,0,0,1,1,2,"), FCm.ffi("3,0,2,2,ab2,cd1,2,cdF"), FCm.ffi("3,1,0,"), FCm.ffi("4,1,b3,1,a1,b1,c"), FCm.ffi("5,4,beef"), FCm.ffi("6,4,beef4,20,.eukhe-tmp-beef-12-0F20,.eukhe-tmp-beef-13-0T1,oF19,.eukhe-tmp-dead-1-0F"), FCm.ffi("7,"), FCm.ffi("5,1,ax")] == ["1,1,1,", "0,2,", "1,4,0,1,2,3,2,T", "0,", "2,", "3,1,b1,a1,c", "16,.eukhe-tmp-beef-", "1,0,", Wr.err("doc_commit: malformed request"), Wr.err("doc_commit: malformed request")] : List<&2, String>}

