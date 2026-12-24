import Base
import ../bend/notice.bend as No
import ../bend/ffi_notice.bend as FNo
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def nt_eq(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{d, u}:
      False{}
    case SCon{c, t} SNil{}:
      False{}
    case SCon{c, t} SCon{d, u}:
      Bool.and(Char.is_eq(c, d), nt_eq(t, u))

def nt_kind() -> String:
  "ipython_state_restored"

def nt_is(m: No.Msg, +s: String) -> Bool:
  match m:
    case No.Other{}:
      False{}
    case No.Custom{k, t}:
      Bool.and(nt_eq(k, nt_kind()), nt_eq(t, s))

def nt_has(ms: List<&2, No.Msg>, +s: String) -> Bool:
  match ms:
    case Nil{}:
      False{}
    case m <> t:
      Bool.or(nt_is(m, s), nt_has(t, s))

def nt_noted(qs: List<&2, No.Ask>, +sid: String, +s: String) -> Bool:
  match qs:
    case Nil{}:
      False{}
    case q <> t:
      match q:
        case No.Shows{a, m}:
          nt_noted(t, sid, s)
        case No.Notes{a, ms}:
          Bool.or(Bool.and(nt_eq(a, sid), nt_has(ms, s)), nt_noted(t, sid, s))

def nt_hides(+q: String, +sid: String, m: No.Msg, ms: List<&2, No.Msg>) -> Bool:
  match m:
    case No.Other{}:
      False{}
    case No.Custom{k, s}:
      Bool.and(nt_eq(k, nt_kind()), Bool.and(nt_eq(sid, q), nt_has(ms, s)))

def nt_shows(qs: List<&2, No.Ask>, +sid: String, m: No.Msg) -> Bool:
  match m:
    case No.Other{}:
      True{}
    case No.Custom{k, s}:
      Bool.not(Bool.and(nt_eq(k, nt_kind()), nt_noted(qs, sid, s)))

def nt_book.after(r: List<&2, No.Seen> & No.Ans) -> List<&2, No.Seen>:
  (rs, a) = r
  rs

def nt_book(qs: List<&2, No.Ask>) -> List<&2, No.Seen>:
  match qs:
    case Nil{}:
      Nil{}
    case q <> t:
      nt_book.after(No.answer(nt_book(t), q))

def nt_spell_msg(m: No.Msg, rest: String) -> String:
  match m:
    case No.Other{}:
      Wr.put_nat(0n, rest)
    case No.Custom{k, s}:
      Wr.put_nat(1n, Wr.put_str(k, Wr.put_str(s, rest)))

def nt_spell_ask(q: No.Ask, rest: String) -> String:
  match q:
    case No.Shows{sid, m}:
      Wr.put_nat(0n, Wr.put_str(sid, nt_spell_msg(m, rest)))
    case No.Notes{sid, ms}:
      Wr.put_nat(1n, Wr.put_str(sid, Wr.put_list(~No.Msg, ~nt_spell_msg, ms, rest)))

def nt_spell_ans(a: No.Ans) -> String:
  match a:
    case No.Shown{b}:
      Wr.put_bool(b, "")
    case No.Noted{}:
      ""

def nt_spell_step(r: List<&2, No.Seen> & No.Ans) -> FNo.St & String:
  (rs, a) = r
  (FNo.Live{rs}, nt_spell_ans(a))

def nt_out(r: FNo.St & String) -> String:
  (st, out) = r
  out

def nt_str_fits(s: String) -> Bool:
  LawsBase.wire_fits(String.length(s))

def nt_msg_fits(m: No.Msg) -> Bool:
  match m:
    case No.Other{}:
      True{}
    case No.Custom{k, s}:
      Bool.and(nt_str_fits(k), nt_str_fits(s))

def nt_msgs_fit(ms: List<&2, No.Msg>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      Bool.and(nt_msg_fits(m), nt_msgs_fit(t))

def nt_ask_fits(q: No.Ask) -> Bool:
  match q:
    case No.Shows{sid, m}:
      Bool.and(nt_str_fits(sid), nt_msg_fits(m))
    case No.Notes{sid, +ms}:
      Bool.and(nt_str_fits(sid), Bool.and(LawsBase.wire_fits(List.length(&2, No.Msg, ms)), nt_msgs_fit(ms)))

def nt_asks_fit(qs: List<&2, No.Ask>) -> Bool:
  match qs:
    case Nil{}:
      True{}
    case q <> t:
      Bool.and(nt_ask_fits(q), nt_asks_fit(t))

def nt_reply(past: List<&2, No.Ask>, q: No.Ask) -> String:
  match q:
    case No.Shows{sid, m}:
      Wr.put_bool(nt_shows(past, sid, m), "")
    case No.Notes{sid, ms}:
      ""

def nt_replies(qs: List<&2, No.Ask>, +past: List<&2, No.Ask>) -> List<&2, String>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> t:
      nt_reply(past, q) <> nt_replies(t, q <> past)

def nt_run(qs: List<&2, No.Ask>, r: FNo.St & String) -> List<&2, String>:
  match qs:
    case Nil{}:
      (st, out) = r
      [out]
    case q <> t:
      (st, out) = r
      out <> nt_run(t, FNo.step(st, nt_spell_ask(q, "")))

def nt_feed(ins: List<&2, String>, r: FNo.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> nt_feed(t, FNo.step(st, i))

def nt_refused(ins: List<&2, String>) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case i <> t:
      Wr.err("notice: the open was refused") <> nt_refused(t)

def nt_sid() -> String:
  "s"

def nt_stamp(i: Nat) -> String:
  match i:
    case 0n:
      SNil{}
    case 1n+p:
      SCon{'1', nt_stamp(p)}

def nt_note(i: Nat) -> No.Msg:
  No.Custom{nt_kind(), nt_stamp(i)}

def nt_bump(b: Bool, c: Nat) -> Nat:
  match b:
    case True{}:
      1n+c
    case False{}:
      c

def nt_live.last(b: Bool, rs: List<&2, No.Seen>, c: Nat, +i: Nat) -> List<&2, No.Seen> & List<&2, Nat>:
  match b:
    case True{}:
      (No.record(rs, nt_sid(), [nt_note(i)]), [1n+c])
    case False{}:
      (rs, [c])

def nt_live.cons(c: Nat, r: List<&2, No.Seen> & List<&2, Nat>) -> List<&2, No.Seen> & List<&2, Nat>:
  (rs, cs) = r
  (rs, c <> cs)

def nt_live.at(t: List<&2, Nat>, c: Nat, +i: Nat, +rs: List<&2, No.Seen>) -> List<&2, No.Seen> & List<&2, Nat>:
  match t:
    case Nil{}:
      nt_live.last(No.visible(rs, nt_sid(), nt_note(i)), rs, c, i)
    case d <> u:
      nt_live.cons(c, nt_live.at(u, d, 1n+i, rs))

def nt_live(cs: List<&2, Nat>, rs: List<&2, No.Seen>) -> List<&2, No.Seen> & List<&2, Nat>:
  match cs:
    case Nil{}:
      (rs, Nil{})
    case c <> t:
      nt_live.at(t, c, 0n, rs)

def nt_keep.if(b: Bool, x: No.Msg, xs: List<&2, No.Msg>) -> List<&2, No.Msg>:
  match b:
    case True{}:
      x <> xs
    case False{}:
      xs

def nt_scan.cons(vo: Bool, +vn: Bool, +i: Nat, c: Nat, r: List<&2, No.Msg> & List<&2, Nat>) -> List<&2, No.Msg> & List<&2, Nat>:
  (ks, cs) = r
  (nt_keep.if(vo, No.Other{}, nt_keep.if(vn, nt_note(i), ks)), nt_bump(vn, c) <> cs)

def nt_scan(cs: List<&2, Nat>, +i: Nat, +rs: List<&2, No.Seen>) -> List<&2, No.Msg> & List<&2, Nat>:
  match cs:
    case Nil{}:
      (Nil{}, Nil{})
    case c <> t:
      nt_scan.cons(No.visible(rs, nt_sid(), No.Other{}), No.visible(rs, nt_sid(), nt_note(i)), i, c, nt_scan(t, 1n+i, rs))

def nt_attach(+rs: List<&2, No.Seen>, r: List<&2, No.Msg> & List<&2, Nat>) -> List<&2, No.Seen> & List<&2, Nat>:
  (ks, cs) = r
  (No.record(rs, nt_sid(), ks), cs)

def nt_reattach(+rs: List<&2, No.Seen>, cs: List<&2, Nat>) -> List<&2, No.Seen> & List<&2, Nat>:
  nt_attach(rs, nt_scan(cs, 0n, rs))

def nt_step(e: No.Ev, r: List<&2, No.Seen> & List<&2, Nat>) -> List<&2, No.Seen> & List<&2, Nat>:
  match e:
    case No.Restore{}:
      (rs, cs) = r
      (rs, List.append(&2, Nat, cs, [0n]))
    case No.Live{}:
      (rs, cs) = r
      nt_live(cs, rs)
    case No.Reconnect{}:
      (rs, cs) = r
      nt_reattach(rs, cs)

def nt_go(evs: List<&2, No.Ev>, r: List<&2, No.Seen> & List<&2, Nat>) -> List<&2, No.Seen> & List<&2, Nat>:
  match evs:
    case Nil{}:
      r
    case e <> rest:
      nt_go(rest, nt_step(e, r))

def nt_scene(evs: List<&2, No.Ev>) -> List<&2, No.Seen> & List<&2, Nat>:
  nt_go(evs, (Nil{}, Nil{}))

def nt_counts(r: List<&2, No.Seen> & List<&2, Nat>) -> List<&2, Nat>:
  (rs, cs) = r
  cs

def nt_shown(ns: List<&2, No.N>) -> List<&2, Nat>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> t:
      match n:
        case No.N{s, c}:
          c <> nt_shown(t)

def nt_once(cs: List<&2, Nat>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> t:
      Bool.and(Nat.is_le(c, 1n), nt_once(t))

def nt_sum(cs: List<&2, Nat>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case c <> t:
      Nat.add(c, nt_sum(t))

def nt_restores(evs: List<&2, No.Ev>) -> Nat:
  match evs:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case No.Restore{}:
          1n+nt_restores(rest)
        case No.Live{}:
          nt_restores(rest)
        case No.Reconnect{}:
          nt_restores(rest)

law notice_shown_once:
  for +evs: List<&2, No.Ev>
  {nt_once(nt_shown(No.run(evs))) == True{} : Bool}

law notice_per_restore:
  for +evs: List<&2, No.Ev>
  {nt_sum(nt_shown(No.run(List.append(&2, No.Ev, evs, [No.Reconnect{}])))) == nt_restores(evs) : Nat}

law notice_rule_history:
  for +qs: List<&2, No.Ask>
  for +sid: String
  for +m: No.Msg
  {No.visible(nt_book(qs), sid, m) == nt_shows(qs, sid, m) : Bool}

law notice_real_shown_once:
  for +rs: List<&2, No.Seen>
  for +sid: String
  for +s: String
  for +ms: List<&2, No.Msg>
  for h: {nt_has(ms, s) == True{} : Bool}
  {No.visible(No.record(rs, sid, ms), sid, No.Custom{"ipython_state_restored", s}) == False{} : Bool}

law notice_real_record_keeps:
  for +rs: List<&2, No.Seen>
  for +sid: String
  for +q: String
  for +ms: List<&2, No.Msg>
  for +m: No.Msg
  for h: {No.visible(rs, q, m) == False{} : Bool}
  {No.visible(No.record(rs, sid, ms), q, m) == False{} : Bool}

law notice_real_apart:
  for +rs: List<&2, No.Seen>
  for +sid: String
  for +q: String
  for +ms: List<&2, No.Msg>
  for +m: No.Msg
  for h: {nt_eq(sid, q) == False{} : Bool}
  {No.visible(No.record(rs, sid, ms), q, m) == No.visible(rs, q, m) : Bool}

law notice_real_record:
  for +rs: List<&2, No.Seen>
  for +sid: String
  for +q: String
  for +ms: List<&2, No.Msg>
  for +m: No.Msg
  {No.visible(No.record(rs, sid, ms), q, m) == Bool.and(No.visible(rs, q, m), Bool.not(nt_hides(q, sid, m, ms))) : Bool}

law notice_real_refines:
  for +evs: List<&2, No.Ev>
  {nt_counts(nt_scene(evs)) == nt_shown(No.run(evs)) : List<&2, Nat>}

law notice_real_once:
  for +evs: List<&2, No.Ev>
  {nt_once(nt_counts(nt_scene(evs))) == True{} : Bool}

law notice_real_per_restore:
  for +evs: List<&2, No.Ev>
  {nt_sum(nt_counts(nt_scene(List.append(&2, No.Ev, evs, [No.Reconnect{}])))) == nt_restores(evs) : Nat}

law notice_ffi_open:
  {FNo.open("") == (FNo.Live{Nil{}}, "") : FNo.St & String}

law notice_ffi_open_refused:
  for +s: String
  for h: {String.is_empty(s) == False{} : Bool}
  {FNo.open(s) == (FNo.Shut{}, Wr.err("notice: the open takes no input")) : FNo.St & String}

law notice_ffi_refused:
  for +s: String
  for h: {String.is_empty(s) == False{} : Bool}
  for +ins: List<&2, String>
  {nt_feed(ins, FNo.open(s)) == Wr.err("notice: the open takes no input") <> nt_refused(ins) : List<&2, String>}

law notice_ffi_step:
  for +rs: List<&2, No.Seen>
  for +q: No.Ask
  for h: {nt_ask_fits(q) == True{} : Bool}
  {FNo.step(FNo.Live{rs}, nt_spell_ask(q, "")) == nt_spell_step(No.answer(rs, q)) : FNo.St & String}

law notice_ffi_history:
  for +qs: List<&2, No.Ask>
  for h: {nt_asks_fit(qs) == True{} : Bool}
  {nt_run(qs, FNo.open("")) == "" <> nt_replies(qs, Nil{}) : List<&2, String>}

law notice_ffi_exact:
  for +rs: List<&2, No.Seen>
  for +s: String
  for h: {LawsBase.wire_opens_err(nt_out(FNo.step(FNo.Live{rs}, s))) == False{} : Bool}
  exs q: No.Ask
  {nt_ask_fits(q) == True{} : Bool} & {s == nt_spell_ask(q, "") : String}

law notice_ffi_malformed:
  for +rs: List<&2, No.Seen>
  for +s: String
  for h: {LawsBase.wire_opens_err(nt_out(FNo.step(FNo.Live{rs}, s))) == True{} : Bool}
  {FNo.step(FNo.Live{rs}, s) == (FNo.Live{rs}, Wr.err("notice: malformed ask")) : FNo.St & String}

law notice_ffi_fits_witness:
  exs q: No.Ask
  {nt_ask_fits(q) == True{} : Bool}

law notice_ffi_spell_example:
  {[nt_spell_ask(No.Shows{"session-1", No.Custom{"ipython_state_restored", "1700000000001"}}, ""), nt_spell_ask(No.Shows{"session-1", No.Other{}}, ""), nt_spell_ask(No.Notes{"session-1", [No.Other{}, No.Custom{"ipython_state_restored", "1700000000001"}]}, "")] == ["0,9,session-11,22,ipython_state_restored13,1700000000001", "0,9,session-10,", "1,9,session-12,0,1,22,ipython_state_restored13,1700000000001"] : List<&2, String>}

law notice_ffi_wire_example:
  {nt_feed(["0,9,session-11,22,ipython_state_restored13,1700000000001", "0,9,session-10,", "1,9,session-12,0,1,22,ipython_state_restored13,1700000000001", "0,9,session-11,22,ipython_state_restored13,1700000000001", "0,9,session-21,22,ipython_state_restored13,1700000000001", "0,9,session-11,22,ipython_state_restored13,1700000000002", "0,9,session-11,5,other13,1700000000001", "2,", "0,9,session-10,x", "1,9,session-10,"], FNo.open("")) == ["", "T", "T", "", "F", "T", "T", "T", Wr.err("notice: malformed ask"), Wr.err("notice: malformed ask"), ""] : List<&2, String>}

law notice_ffi_malformed_witness:
  exs s: String
  {LawsBase.wire_opens_err(nt_out(FNo.step(FNo.Live{Nil{}}, s))) == True{} : Bool}
