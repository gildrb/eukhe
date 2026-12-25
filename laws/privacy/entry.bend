import Base
import ../../bend/privacy/ip.bend as Ip
import ../../bend/privacy/token.bend as Tk
import ../../bend/ffi_privacy.bend as FP
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def cand_strs(cs: List<&2, FP.Cand>) -> List<&2, String>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      match c:
        case FP.Cand{b, r}:
          b <> r <> cand_strs(rest)

def spell_cands(+cs: List<&2, FP.Cand>) -> String:
  LawsBase.wire_spell_strs(cand_strs(cs), "")

def cands_fit(+cs: List<&2, FP.Cand>) -> Bool:
  LawsBase.wire_strs_fit(cand_strs(cs))

def answer(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{n}:
      1n+n

def answers(cs: List<&2, FP.Cand>) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      match c:
        case FP.Cand{b, r}:
          answer(Ip.ip(b, r)) <> answers(rest)

def spell_answers(cs: List<&2, FP.Cand>) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, answers(cs), "")

def val_tags(vs: List<&2, Tk.Val>) -> List<&2, Nat>:
  match vs:
    case Nil{}:
      Nil{}
    case v <> rest:
      match v:
        case Tk.Val{c, x}:
          Tk.Class.tag(c) <> val_tags(rest)

def val_texts(vs: List<&2, Tk.Val>) -> List<&2, String>:
  match vs:
    case Nil{}:
      Nil{}
    case v <> rest:
      match v:
        case Tk.Val{c, x}:
          x <> val_texts(rest)

def spell_scrub(+vs: List<&2, Tk.Val>) -> String:
  Wr.put_nat(0n, LawsBase.wire_spell_nats(val_tags(vs), LawsBase.wire_spell_strs(val_texts(vs), "")))

def vals_fit(+vs: List<&2, Tk.Val>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Tk.Val, vs)), LawsBase.wire_strs_fit(val_texts(vs)))

def ref_tags(rs: List<&2, Tk.Ref>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Tk.Ref{c, i}:
          Tk.Class.tag(c) <> ref_tags(rest)

def ref_indexes(rs: List<&2, Tk.Ref>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Tk.Ref{c, i}:
          i <> ref_indexes(rest)

def spell_restore(+rs: List<&2, Tk.Ref>) -> String:
  Wr.put_nat(1n, LawsBase.wire_spell_nats(ref_tags(rs), LawsBase.wire_spell_nats(ref_indexes(rs), "")))

def refs_fit(+rs: List<&2, Tk.Ref>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Tk.Ref, rs)), LawsBase.wire_nats_fit(ref_indexes(rs)))

def tok_code(t: Tk.Tok) -> Nat:
  match t:
    case Tk.Mapped{i}:
      i
    case Tk.OneWay{}:
      0n

def tok_codes(ts: List<&2, Tk.Tok>) -> List<&2, Nat>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      tok_code(t) <> tok_codes(rest)

def scrub_reply(r: Tk.Toks) -> FP.St & String:
  match r:
    case Tk.Toks{b, ts}:
      (FP.Live{b}, Wr.put_list(~Nat, ~Wr.put_nat, tok_codes(ts), ""))

def found_items(fs: List<&2, Maybe<&2, String>>) -> String:
  match fs:
    case Nil{}:
      ""
    case f <> more:
      match f:
        case None{}:
          Wr.put_nat(0n, found_items(more))
        case Some{v}:
          Wr.put_nat(1n, Wr.put_str(v, found_items(more)))

def spell_found(+fs: List<&2, Maybe<&2, String>>) -> String:
  Wr.put_nat(List.length(&2, Maybe<&2, String>, fs), found_items(fs))

def class_code(c: Tk.Class) -> Nat:
  match c:
    case Tk.Person{}:
      0n
    case Tk.Email{}:
      1n
    case Tk.Phone{}:
      2n
    case Tk.Ip{}:
      3n
    case Tk.Id{}:
      4n
    case Tk.ApiKey{}:
      5n
    case Tk.Card{}:
      6n
    case Tk.Iban{}:
      7n

def read_class(n: Nat) -> Maybe<&2, Tk.Class>:
  match n:
    case 0n:
      Some{Tk.Person{}}
    case 1n:
      Some{Tk.Email{}}
    case 2n:
      Some{Tk.Phone{}}
    case 3n:
      Some{Tk.Ip{}}
    case 4n:
      Some{Tk.Id{}}
    case 5n:
      Some{Tk.ApiKey{}}
    case 6n:
      Some{Tk.Card{}}
    case 7n:
      Some{Tk.Iban{}}
    case 8n+u:
      None{}

def read_pairs.cons(c: FP.Cand, m: Maybe<&2, List<&2, FP.Cand>>) -> Maybe<&2, List<&2, FP.Cand>>:
  match m:
    case None{}:
      None{}
    case Some{cs}:
      Some{c <> cs}

def read_pairs(xs: List<&2, String>) -> Maybe<&2, List<&2, FP.Cand>>:
  match xs:
    case Nil{}:
      Some{Nil{}}
    case b <> more:
      match more:
        case Nil{}:
          None{}
        case r <> t:
          read_pairs.cons(FP.Cand{b, r}, read_pairs(t))

def read_cands.end(whole: Bool, xs: List<&2, String>) -> Maybe<&2, List<&2, FP.Cand>>:
  match whole:
    case True{}:
      read_pairs(xs)
    case False{}:
      None{}

def read_cands.whole(d: Wr.Dec<List<&2, String>>) -> Maybe<&2, List<&2, FP.Cand>>:
  match d:
    case Wr.Got{xs, +s}:
      read_cands.end(Wr.end(s), xs)
    case Wr.Bad{}:
      None{}

def read_cands(s: String) -> Maybe<&2, List<&2, FP.Cand>>:
  read_cands.whole(Wr.get_list(~String, ~Wr.get_str, s))

def call_reply(m: Maybe<&2, List<&2, FP.Cand>>) -> String:
  match m:
    case Some{cs}:
      spell_answers(cs)
    case None{}:
      Wr.err("privacy: malformed request")

def call_spec(s: String) -> String:
  call_reply(read_cands(s))

def open_spec(s: String) -> FP.St & String:
  match s:
    case SNil{}:
      (FP.Live{Tk.Book.empty()}, "5,0,1,2,3,4,")
    case SCon{c, t}:
      (FP.Refused{}, Wr.err("privacy: the open takes no input"))

def read_vals.cons(k: Maybe<&2, Tk.Class>, v: String, m: Maybe<&2, List<&2, Tk.Val>>) -> Maybe<&2, List<&2, Tk.Val>>:
  match k:
    case None{}:
      None{}
    case Some{c}:
      match m:
        case None{}:
          None{}
        case Some{vs}:
          Some{Tk.Val{c, v} <> vs}

def read_vals(cs: List<&2, Nat>, xs: List<&2, String>) -> Maybe<&2, List<&2, Tk.Val>>:
  match cs:
    case Nil{}:
      match xs:
        case Nil{}:
          Some{Nil{}}
        case x <> xt:
          None{}
    case c <> ct:
      match xs:
        case Nil{}:
          None{}
        case x <> xt:
          read_vals.cons(read_class(c), x, read_vals(ct, xt))

def read_refs.cons(k: Maybe<&2, Tk.Class>, i: Nat, m: Maybe<&2, List<&2, Tk.Ref>>) -> Maybe<&2, List<&2, Tk.Ref>>:
  match k:
    case None{}:
      None{}
    case Some{c}:
      match m:
        case None{}:
          None{}
        case Some{rs}:
          Some{Tk.Ref{c, i} <> rs}

def read_refs(cs: List<&2, Nat>, ns: List<&2, Nat>) -> Maybe<&2, List<&2, Tk.Ref>>:
  match cs:
    case Nil{}:
      match ns:
        case Nil{}:
          Some{Nil{}}
        case i <> it:
          None{}
    case c <> ct:
      match ns:
        case Nil{}:
          None{}
        case i <> it:
          read_refs.cons(read_class(c), i, read_refs(ct, it))

def read_ev.scrub_of(m: Maybe<&2, List<&2, Tk.Val>>) -> Maybe<&2, FP.Ev>:
  match m:
    case Some{vs}:
      Some{FP.Scrub{vs}}
    case None{}:
      None{}

def read_ev.restore_of(m: Maybe<&2, List<&2, Tk.Ref>>) -> Maybe<&2, FP.Ev>:
  match m:
    case Some{rs}:
      Some{FP.Restore{rs}}
    case None{}:
      None{}

def read_ev.end(whole: Bool, m: Maybe<&2, FP.Ev>) -> Maybe<&2, FP.Ev>:
  match whole:
    case True{}:
      m
    case False{}:
      None{}

def read_ev.texts(cs: List<&2, Nat>, d: Wr.Dec<List<&2, String>>) -> Maybe<&2, FP.Ev>:
  match d:
    case Wr.Got{xs, +s}:
      read_ev.end(Wr.end(s), read_ev.scrub_of(read_vals(cs, xs)))
    case Wr.Bad{}:
      None{}

def read_ev.indexes(cs: List<&2, Nat>, d: Wr.Dec<List<&2, Nat>>) -> Maybe<&2, FP.Ev>:
  match d:
    case Wr.Got{ns, +s}:
      read_ev.end(Wr.end(s), read_ev.restore_of(read_refs(cs, ns)))
    case Wr.Bad{}:
      None{}

def read_ev.scrub(d: Wr.Dec<List<&2, Nat>>) -> Maybe<&2, FP.Ev>:
  match d:
    case Wr.Got{cs, s}:
      read_ev.texts(cs, Wr.get_list(~String, ~Wr.get_str, s))
    case Wr.Bad{}:
      None{}

def read_ev.restore(d: Wr.Dec<List<&2, Nat>>) -> Maybe<&2, FP.Ev>:
  match d:
    case Wr.Got{cs, s}:
      read_ev.indexes(cs, Wr.get_list(~Nat, ~Wr.get_nat, s))
    case Wr.Bad{}:
      None{}

def read_ev.tag(d: Wr.Dec<Nat>) -> Maybe<&2, FP.Ev>:
  match d:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          read_ev.scrub(Wr.get_list(~Nat, ~Wr.get_nat, s))
        case 1n:
          read_ev.restore(Wr.get_list(~Nat, ~Wr.get_nat, s))
        case 2n+u:
          None{}
    case Wr.Bad{}:
      None{}

def read_ev(s: String) -> Maybe<&2, FP.Ev>:
  read_ev.tag(Wr.get_nat(s))

def ev_reply(+b: Tk.Book, m: Maybe<&2, FP.Ev>) -> FP.St & String:
  match m:
    case None{}:
      (FP.Live{b}, Wr.err("privacy: malformed event"))
    case Some{e}:
      match e:
        case FP.Scrub{vs}:
          scrub_reply(Tk.scrub_vals(vs, b))
        case FP.Restore{rs}:
          (FP.Live{b}, spell_found(Tk.restore_toks(rs, b)))

def step_spec(+b: Tk.Book, s: String) -> FP.St & String:
  ev_reply(b, read_ev(s))

law privacy_ip_entry_answers:
  for +cs: List<&2, FP.Cand>
  for +fit: {cands_fit(cs) == True{} : Bool}
  {FP.ffi(spell_cands(cs)) == spell_answers(cs) : String}

law privacy_ip_entry_odd:
  for +cs: List<&2, FP.Cand>
  for +b: String
  for +fit: {LawsBase.wire_strs_fit(List.append(&2, String, cand_strs(cs), [b])) == True{} : Bool}
  {FP.ffi(LawsBase.wire_spell_strs(List.append(&2, String, cand_strs(cs), [b]), "")) == Wr.err("privacy: malformed request") : String}

law privacy_entry_open:
  {FP.open("") == (FP.Live{Tk.Book.empty()}, "5,0,1,2,3,4,") : FP.St & String}

law privacy_entry_scrub:
  for +b: Tk.Book
  for +vs: List<&2, Tk.Val>
  for +fit: {vals_fit(vs) == True{} : Bool}
  {FP.step(FP.Live{b}, spell_scrub(vs)) == scrub_reply(Tk.scrub_vals(vs, b)) : FP.St & String}

law privacy_entry_restore:
  for +b: Tk.Book
  for +rs: List<&2, Tk.Ref>
  for +fit: {refs_fit(rs) == True{} : Bool}
  {FP.step(FP.Live{b}, spell_restore(rs)) == (FP.Live{b}, spell_found(Tk.restore_toks(rs, b))) : FP.St & String}

law privacy_ip_entry_spec:
  for +s: String
  {FP.ffi(s) == call_spec(s) : String}

law privacy_entry_open_spec:
  for +s: String
  {FP.open(s) == open_spec(s) : FP.St & String}

law privacy_entry_refused:
  for +s: String
  {FP.step(FP.Refused{}, s) == (FP.Refused{}, Wr.err("privacy: the open was refused")) : FP.St & String}

law privacy_entry_step_spec:
  for +b: Tk.Book
  for +s: String
  {FP.step(FP.Live{b}, s) == step_spec(b, s) : FP.St & String}

law privacy_class_tags:
  for +c: Tk.Class
  {Tk.Class.tag(c) == class_code(c) : Nat}

law privacy_entry_example:
  {FP.ffi("6,0,11,a::before {11,ssh deploy@11,203.0.113.73,std11,::sync::Arc") == "3,0,12,0," : String} & ({FP.ffi("1,0,") == Wr.err("privacy: malformed request") : String} & ({FP.step(FP.Live{Tk.Book.empty()}, "0,3,3,5,3,3,11,203.0.113.76,sk-abc4,IP_1") == (FP.Live{Tk.Book{[Tk.Ent{Tk.Ip{}, "IP_1"}, Tk.Ent{Tk.Ip{}, "203.0.113.7"}]}}, "3,1,0,2,") : FP.St & String} & ({FP.step(FP.Live{Tk.Book{[Tk.Ent{Tk.Ip{}, "IP_1"}, Tk.Ent{Tk.Ip{}, "203.0.113.7"}]}}, "1,3,3,3,5,3,1,2,7,") == (FP.Live{Tk.Book{[Tk.Ent{Tk.Ip{}, "IP_1"}, Tk.Ent{Tk.Ip{}, "203.0.113.7"}]}}, "3,1,11,203.0.113.71,4,IP_10,") : FP.St & String} & ({FP.step(FP.Live{Tk.Book.empty()}, "9,") == (FP.Live{Tk.Book.empty()}, Wr.err("privacy: malformed event")) : FP.St & String} & {FP.step(FP.Live{Tk.Book.empty()}, "0,1,3,0,") == (FP.Live{Tk.Book.empty()}, Wr.err("privacy: malformed event")) : FP.St & String}))))

law privacy_ip_entry_assignment_example:
  {FP.ffi("2,7,host = 11,203.0.113.9") == "1,12," : String}
