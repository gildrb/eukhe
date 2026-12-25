import Base
import ../bend/kin.bend as K
import ../bend/ffi_kin.bend as FK
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/agents/kin.bend as KinSpec

def kin_admitted(v: K.Verdict) -> Bool:
  match v:
    case K.Admit{r}:
      True{}
    case K.Refuse{f}:
      False{}

def kin_rel_holds(r: K.Relation, +s: String, +t: String, cs: List<&2, String>, ps: List<&2, String>) -> Bool:
  match r:
    case K.Parent{}:
      KinSpec.has_edge(cs, ps, s, t)
    case K.Child{}:
      KinSpec.has_edge(cs, ps, t, s)

def kin_text(f: K.Refusal) -> String:
  match f:
    case K.SelfMessage{}:
      "an agent cannot message itself"
    case K.NotKin{}:
      "agents message only their parent and their own children"

def kin_state_code(st: K.State) -> Nat:
  match st:
    case K.Busy{}:
      0n
    case K.Idle{}:
      1n
    case K.Parked{}:
      2n

def kin_rel_code(r: K.Relation) -> Nat:
  match r:
    case K.Parent{}:
      0n
    case K.Child{}:
      1n

def kin_land_code(l: K.Landing) -> Nat:
  match l:
    case K.Queue{}:
      0n
    case K.Deliver{}:
      1n
    case K.WakeThenDeliver{}:
      2n

def kin_w_req(q: FK.Req, rest: String) -> String:
  match q:
    case FK.QAdmit{s, t, cs, ps}:
      Wr.put_nat(0n, Wr.put_str(s, Wr.put_str(t, Wr.put_list(~String, ~Wr.put_str, cs, Wr.put_list(~String, ~Wr.put_str, ps, rest)))))
    case FK.QLand{st}:
      Wr.put_nat(1n, Wr.put_nat(kin_state_code(st), rest))

def kin_w_verdict(v: K.Verdict) -> String:
  match v:
    case K.Admit{r}:
      Wr.put_nat(0n, Wr.put_nat(kin_rel_code(r), ""))
    case K.Refuse{f}:
      Wr.put_nat(1n, Wr.put_str(kin_text(f), ""))

def kin_w_reply(q: FK.Req) -> String:
  match q:
    case FK.QAdmit{s, t, cs, ps}:
      kin_w_verdict(K.decide(s, t, cs, ps))
    case FK.QLand{st}:
      Wr.put_nat(kin_land_code(K.land(st)), "")

def kin_fit_strs(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(LawsBase.wire_fits(String.length(x)), kin_fit_strs(t))

def kin_fit_req(q: FK.Req) -> Bool:
  match q:
    case FK.QAdmit{s, t, +cs, +ps}:
      Bool.and(LawsBase.wire_fits(String.length(s)), Bool.and(LawsBase.wire_fits(String.length(t)), Bool.and(LawsBase.wire_fits(List.length(&2, String, cs)), Bool.and(kin_fit_strs(cs), Bool.and(LawsBase.wire_fits(List.length(&2, String, ps)), kin_fit_strs(ps))))))
    case FK.QLand{st}:
      True{}

law kin_parent_first:
  for +s: String
  for +t: String
  for +cs: List<&2, String>
  for +ps: List<&2, String>
  for other: {String.eq(s, t) == False{} : Bool}
  for up: {KinSpec.has_edge(cs, ps, s, t) == True{} : Bool}
  {K.decide(s, t, cs, ps) == K.Admit{K.Parent{}} : K.Verdict}

law kin_not_kin_refused:
  for +s: String
  for +t: String
  for +cs: List<&2, String>
  for +ps: List<&2, String>
  for other: {String.eq(s, t) == False{} : Bool}
  for no: {KinSpec.admits(s, t, cs, ps) == False{} : Bool}
  {K.decide(s, t, cs, ps) == K.Refuse{K.NotKin{}} : K.Verdict}

law kin_admit_iff:
  for +s: String
  for +t: String
  for +cs: List<&2, String>
  for +ps: List<&2, String>
  {kin_admitted(K.decide(s, t, cs, ps)) == KinSpec.admits(s, t, cs, ps) : Bool}

law kin_no_cross_tree:
  for +s: String
  for +t: String
  for +ca: List<&2, String>
  for +pa: List<&2, String>
  for +cb: List<&2, String>
  for +pb: List<&2, String>
  for hl: {List.length(&2, String, ca) == List.length(&2, String, pa) : Nat}
  for h1: {KinSpec.mentions(cb, s) == False{} : Bool}
  for h2: {KinSpec.mentions(pb, s) == False{} : Bool}
  for h3: {KinSpec.mentions(ca, t) == False{} : Bool}
  for h4: {KinSpec.mentions(pa, t) == False{} : Bool}
  {kin_admitted(K.decide(s, t, List.append(&2, String, ca, cb), List.append(&2, String, pa, pb))) == False{} : Bool}

law kin_no_self:
  for +s: String
  for +cs: List<&2, String>
  for +ps: List<&2, String>
  {K.decide(s, s, cs, ps) == K.Refuse{K.SelfMessage{}} : K.Verdict}

law kin_relation_exact:
  for +s: String
  for +t: String
  for +cs: List<&2, String>
  for +ps: List<&2, String>
  for +r: K.Relation
  for e: {K.decide(s, t, cs, ps) == K.Admit{r} : K.Verdict}
  {kin_rel_holds(r, s, t, cs, ps) == True{} : Bool}

law kin_text_spec:
  for +f: K.Refusal
  {K.text(f) == kin_text(f) : String}

law kin_example:
  {[K.decide("a", "r", ["a", "b", "c"], ["r", "r", "a"]), K.decide("r", "a", ["a", "b", "c"], ["r", "r", "a"]), K.decide("a", "b", ["a", "b", "c"], ["r", "r", "a"]), K.decide("c", "r", ["a", "b", "c"], ["r", "r", "a"]), K.decide("a", "a", ["a", "b", "c"], ["r", "r", "a"]), K.decide("x", "a", ["a", "b", "c", "x"], ["r", "r", "a", "y"]), K.decide("c", "a", ["a", "b", "c"], ["r", "r"])] == [K.Admit{K.Parent{}}, K.Admit{K.Child{}}, K.Refuse{K.NotKin{}}, K.Refuse{K.NotKin{}}, K.Refuse{K.SelfMessage{}}, K.Refuse{K.NotKin{}}, K.Refuse{K.NotKin{}}] : List<&2, K.Verdict>}

law kin_land_table_example:
  {[K.land(K.Busy{}), K.land(K.Idle{}), K.land(K.Parked{})] == [K.Queue{}, K.Deliver{}, K.WakeThenDeliver{}] : List<&2, K.Landing>}

law kin_entry_answers:
  for +q: FK.Req
  for fit: {kin_fit_req(q) == True{} : Bool}
  {FK.ffi(kin_w_req(q, "")) == kin_w_reply(q) : String}

law kin_entry_left_over:
  for +q: FK.Req
  for +ch: Char
  for +t: String
  for fit: {kin_fit_req(q) == True{} : Bool}
  {FK.ffi(kin_w_req(q, SCon{ch, t})) == Wr.err("kin: malformed request") : String}

law kin_entry_reads:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FK.ffi(s)) == False{} : Bool}
  exs q: FK.Req
  {s == kin_w_req(q, "") : String} & {kin_fit_req(q) == True{} : Bool}

law kin_entry_malformed_exact:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FK.ffi(s)) == True{} : Bool}
  {FK.ffi(s) == Wr.err("kin: malformed request") : String}

law kin_entry_example:
  {[FK.ffi("0,1,a1,r2,1,a1,b2,1,r1,r"), FK.ffi("0,1,r1,a2,1,a1,b2,1,r1,r"), FK.ffi("0,1,a1,b2,1,a1,b2,1,r1,r"), FK.ffi("0,1,a1,a0,0,"), FK.ffi("1,0,"), FK.ffi("1,1,"), FK.ffi("1,2,"), FK.ffi("1,3,"), FK.ffi("2,"), FK.ffi("1,0,x")] == ["0,0,", "0,1,", "1,55,agents message only their parent and their own children", "1,30,an agent cannot message itself", "0,", "1,", "2,", Wr.err("kin: malformed request"), Wr.err("kin: malformed request"), Wr.err("kin: malformed request")] : List<&2, String>}
