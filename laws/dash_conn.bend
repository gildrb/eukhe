import Base
import ../bend/dash.bend as Da
import ../bend/ffi_dash.bend as FDa
import ../bend/wire.bend as Wr
import ./dash.bend as Dash
import ./base.bend as LawsBase

def cv_conn(r: Da.Conn & Da.Verdict) -> Da.Conn:
  (c, v) = r
  c

def cv_verdict(r: Da.Conn & Da.Verdict) -> Da.Verdict:
  (c, v) = r
  v

def cv_is_run(v: Da.Verdict) -> Bool:
  match v:
    case Da.VPaired{}:
      False{}
    case Da.VRun{}:
      True{}
    case Da.VRefuse{t}:
      False{}
    case Da.VClosed{}:
      False{}

def cv_is_paired(v: Da.Verdict) -> Bool:
  match v:
    case Da.VPaired{}:
      True{}
    case Da.VRun{}:
      False{}
    case Da.VRefuse{t}:
      False{}
    case Da.VClosed{}:
      False{}

def cv_is_refuse(v: Da.Verdict) -> Bool:
  match v:
    case Da.VPaired{}:
      False{}
    case Da.VRun{}:
      False{}
    case Da.VRefuse{t}:
      True{}
    case Da.VClosed{}:
      False{}

def cv_is_closed(c: Da.Conn) -> Bool:
  match c:
    case Da.Waiting{}:
      False{}
    case Da.Paired{}:
      False{}
    case Da.Closed{}:
      True{}

def cv_matches(e: Da.CEv) -> Bool:
  match e:
    case Da.CFirst{x, f, m}:
      m
    case Da.CFrame{f, m}:
      m

def cv_holds(f: Da.Disk) -> Bool:
  Maybe.is_some(&2, List<&2, Nat>, Dash.sp_stored(f))

def cv_frame_ok(c: Da.Conn, e: Da.CEv) -> Bool:
  match c:
    case Da.Waiting{}:
      False{}
    case Da.Paired{}:
      match e:
        case Da.CFirst{x, f, m}:
          False{}
        case Da.CFrame{f, m}:
          Bool.and(m, cv_holds(f))
    case Da.Closed{}:
      False{}

def cv_presents.shown(s: Da.Shown) -> Bool:
  match s:
    case Da.Hex{bs}:
      True{}
    case Da.Blank{}:
      False{}
    case Da.Junk{}:
      False{}

def cv_presents(x: Da.First) -> Bool:
  match x:
    case Da.NoText{}:
      False{}
    case Da.NotPairing{}:
      False{}
    case Da.Pair{t}:
      cv_presents.shown(Dash.sp_shown(t))

def cv_pair_ok(c: Da.Conn, e: Da.CEv) -> Bool:
  match c:
    case Da.Waiting{}:
      match e:
        case Da.CFirst{x, f, m}:
          Bool.and(m, Bool.and(cv_presents(x), cv_holds(f)))
        case Da.CFrame{f, m}:
          False{}
    case Da.Paired{}:
      False{}
    case Da.Closed{}:
      False{}

def cv_run(es: List<&2, Da.CEv>, +c: Da.Conn) -> List<&2, Da.Verdict>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> t:
      cv_verdict(Da.cstep(c, e)) <> cv_run(t, cv_conn(Da.cstep(c, e)))

type Ph is Data:
  PhWait{}
  PhPaired{}
  PhClosed{}

def cv_good(ph: Ph, +v: Da.Verdict) -> Bool:
  match ph:
    case PhWait{}:
      Bool.or(cv_is_paired(v), cv_is_refuse(v))
    case PhPaired{}:
      Bool.or(cv_is_run(v), cv_is_refuse(v))
    case PhClosed{}:
      match v:
        case Da.VPaired{}:
          False{}
        case Da.VRun{}:
          False{}
        case Da.VRefuse{x}:
          False{}
        case Da.VClosed{}:
          True{}

def cv_next(ph: Ph, v: Da.Verdict) -> Ph:
  match v:
    case Da.VPaired{}:
      PhPaired{}
    case Da.VRun{}:
      ph
    case Da.VRefuse{x}:
      PhClosed{}
    case Da.VClosed{}:
      PhClosed{}

def cv_ok(vs: List<&2, Da.Verdict>, +ph: Ph) -> Bool:
  match vs:
    case Nil{}:
      True{}
    case +v <> t:
      Bool.and(cv_good(ph, v), cv_ok(t, cv_next(ph, v)))

def cv_any_live(vs: List<&2, Da.Verdict>) -> Bool:
  match vs:
    case Nil{}:
      False{}
    case +v <> t:
      Bool.or(Bool.or(cv_is_run(v), cv_is_paired(v)), cv_any_live(t))

def cv_bytes_same(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a:
    case Nil{}:
      match b:
        case Nil{}:
          True{}
        case y <> ys:
          False{}
    case x <> xs:
      match b:
        case Nil{}:
          False{}
        case y <> ys:
          Bool.and(Nat.is_eq(x, y), cv_bytes_same(xs, ys))

def cv_rust_match.held(a: List<&2, Nat>, m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{b}:
      cv_bytes_same(a, b)

def cv_rust_match(p: Maybe<&2, List<&2, Nat>>, f: Da.Disk) -> Bool:
  match p:
    case None{}:
      False{}
    case Some{a}:
      cv_rust_match.held(a, Dash.sp_stored(f))

def cv_frames(+p: Maybe<&2, List<&2, Nat>>, fs: List<&2, Da.Disk>) -> List<&2, Da.CEv>:
  match fs:
    case Nil{}:
      Nil{}
    case +f <> t:
      Da.CFrame{f, cv_rust_match(p, f)} <> cv_frames(p, t)

def cv_life(+t: String, +g: Da.Disk, fs: List<&2, Da.Disk>) -> List<&2, Da.CEv>:
  Da.CFirst{Da.Pair{Da.Spoken{t}}, g, cv_rust_match(Dash.sp_token(t), g)} <> cv_frames(Dash.sp_token(t), fs)

def cv_fit_disks(fs: List<&2, Da.Disk>) -> Bool:
  match fs:
    case Nil{}:
      True{}
    case f <> t:
      Bool.and(Dash.sp_fit_disk(f), cv_fit_disks(t))

def sp_malformed() -> String:
  SCon{'E', SCon{' ', "dash: malformed event"}}

def sp_w_ev(e: Da.CEv, rest: String) -> String:
  match e:
    case Da.CFirst{x, f, m}:
      Wr.put_nat(0n, Dash.sp_w_first(x, Dash.sp_w_disk(f, Wr.put_bool(m, rest))))
    case Da.CFrame{f, m}:
      Wr.put_nat(1n, Dash.sp_w_disk(f, Wr.put_bool(m, rest)))

def sp_fit_ev(e: Da.CEv) -> Bool:
  match e:
    case Da.CFirst{x, f, m}:
      Bool.and(Dash.sp_fit_first(x), Dash.sp_fit_disk(f))
    case Da.CFrame{f, m}:
      Dash.sp_fit_disk(f)

def sp_fit_evs(es: List<&2, Da.CEv>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(sp_fit_ev(e), sp_fit_evs(t))

def sp_w_verdict(v: Da.Verdict) -> String:
  match v:
    case Da.VPaired{}:
      Wr.put_nat(0n, "")
    case Da.VRun{}:
      Wr.put_nat(1n, "")
    case Da.VRefuse{t}:
      Wr.put_nat(2n, Wr.put_str(t, ""))
    case Da.VClosed{}:
      Wr.put_nat(3n, "")

def cs_reply(r: Da.Conn & Da.Verdict) -> FDa.St & String:
  (c, v) = r
  (FDa.Live{c}, sp_w_verdict(v))

def cs_out(r: FDa.St & String) -> String:
  (st, out) = r
  out

def sp_open_refused() -> String:
  SCon{'E', SCon{' ', "dash: the open takes no input"}}

def sp_shut(ins: List<&2, String>) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case i <> t:
      SCon{'E', SCon{' ', "dash: the open was refused"}} <> sp_shut(t)

def cs_feed(es: List<&2, Da.CEv>, r: FDa.St & String) -> List<&2, String>:
  match es:
    case Nil{}:
      (st, out) = r
      [out]
    case e <> t:
      (st, out) = r
      out <> cs_feed(t, FDa.step(st, sp_w_ev(e, "")))

def cs_raw(ins: List<&2, String>, r: FDa.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> cs_raw(t, FDa.step(st, i))

def cs_replies(es: List<&2, Da.CEv>, +c: Da.Conn) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> t:
      sp_w_verdict(cv_verdict(Da.cstep(c, e))) <> cs_replies(t, cv_conn(Da.cstep(c, e)))

def cs_st(r: FDa.St & String) -> FDa.St:
  (st, out) = r
  st

def cs_outs(ins: List<&2, String>, +st: FDa.St) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case +i <> t:
      cs_out(FDa.step(st, i)) <> cs_outs(t, cs_st(FDa.step(st, i)))

def cw_quiet1(+o: String) -> Bool:
  Bool.or(LawsBase.text_same(o, sp_w_verdict(Da.VClosed{})), LawsBase.text_same(o, sp_malformed()))

def cw_quiet(os: List<&2, String>) -> Bool:
  match os:
    case Nil{}:
      True{}
    case o <> t:
      Bool.and(cw_quiet1(o), cw_quiet(t))

def cw_closed(fs: List<&2, Da.Disk>) -> List<&2, String>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> t:
      sp_w_verdict(Da.VClosed{}) <> cw_closed(t)

law dash_conn_first_refused:
  for +x: Da.First
  for +f: Da.Disk
  for +m: Bool
  for +t: String
  for refused: {Da.gate(x, f, m) == Da.Refuse{t} : Da.Pass}
  {Da.cstep(Da.Waiting{}, Da.CFirst{x, f, m}) == (Da.Closed{}, Da.VRefuse{t}) : Da.Conn & Da.Verdict}

law dash_conn_later_refused:
  for +f: Da.Disk
  for +m: Bool
  for +t: String
  for refused: {Da.frame(f, m) == Da.Refuse{t} : Da.Pass}
  {Da.cstep(Da.Paired{}, Da.CFrame{f, m}) == (Da.Closed{}, Da.VRefuse{t}) : Da.Conn & Da.Verdict}

law dash_conn_out_of_order:
  for +x: Da.First
  for +f: Da.Disk
  for +m: Bool
  {Da.cstep(Da.Waiting{}, Da.CFrame{f, m}) == (Da.Closed{}, Da.VRefuse{Dash.sp_missing()}) : Da.Conn & Da.Verdict} & {Da.cstep(Da.Paired{}, Da.CFirst{x, f, m}) == (Da.Closed{}, Da.VRefuse{Dash.sp_missing()}) : Da.Conn & Da.Verdict}

law dash_conn_runs_only_matched:
  for +c: Da.Conn
  for +e: Da.CEv
  for ran: {cv_is_run(cv_verdict(Da.cstep(c, e))) == True{} : Bool}
  {cv_frame_ok(c, e) == True{} : Bool}

law dash_conn_matched_frame_runs:
  for +f: Da.Disk
  for holds: {cv_holds(f) == True{} : Bool}
  {Da.cstep(Da.Paired{}, Da.CFrame{f, True{}}) == (Da.Paired{}, Da.VRun{}) : Da.Conn & Da.Verdict}

law dash_conn_pairs_only_matched:
  for +c: Da.Conn
  for +e: Da.CEv
  for paired: {cv_is_paired(cv_verdict(Da.cstep(c, e))) == True{} : Bool}
  {cv_pair_ok(c, e) == True{} : Bool}

law dash_conn_matched_first_pairs:
  for +x: Da.First
  for +f: Da.Disk
  for shown: {cv_presents(x) == True{} : Bool}
  for holds: {cv_holds(f) == True{} : Bool}
  {Da.cstep(Da.Waiting{}, Da.CFirst{x, f, True{}}) == (Da.Paired{}, Da.VPaired{}) : Da.Conn & Da.Verdict}

law dash_conn_nothing_before_pairing:
  for +e: Da.CEv
  {cv_is_run(cv_verdict(Da.cstep(Da.Waiting{}, e))) == False{} : Bool}

law dash_conn_refusal_closes:
  for +c: Da.Conn
  for +e: Da.CEv
  for refused: {cv_is_refuse(cv_verdict(Da.cstep(c, e))) == True{} : Bool}
  {cv_is_closed(cv_conn(Da.cstep(c, e))) == True{} : Bool}

law dash_conn_refused_runs_nothing:
  for +c: Da.Conn
  for +e: Da.CEv
  for +es: List<&2, Da.CEv>
  for refused: {cv_is_refuse(cv_verdict(Da.cstep(c, e))) == True{} : Bool}
  {cv_any_live(cv_run(es, cv_conn(Da.cstep(c, e)))) == False{} : Bool}

law dash_conn_history:
  for +es: List<&2, Da.CEv>
  {cv_ok(cv_run(es, Da.Waiting{}), PhWait{}) == True{} : Bool}

law dash_conn_unmatched_ends:
  for +c: Da.Conn
  for +e: Da.CEv
  for +es: List<&2, Da.CEv>
  for unmatched: {cv_matches(e) == False{} : Bool}
  {cv_any_live(cv_run(e <> es, c)) == False{} : Bool}

law dash_conn_example:
  {cv_run([Da.CFirst{Da.Pair{Da.Spoken{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}, Da.Holds{"00112233445566778899AABBCCDDEEFF00112233445566778899aabbccddeeff\n"}, True{}}, Da.CFrame{Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, True{}}, Da.CFrame{Da.Holds{"ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, False{}}, Da.CFrame{Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, True{}}], Da.Waiting{}) == [Da.VPaired{}, Da.VRun{}, Da.VRefuse{Dash.sp_wrong()}, Da.VClosed{}] : List<&2, Da.Verdict>} & {[cv_verdict(Da.cstep(Da.Waiting{}, Da.CFirst{Da.Pair{Da.Spoken{""}}, Da.NoFile{}, False{}})), cv_verdict(Da.cstep(Da.Waiting{}, Da.CFirst{Da.Pair{Da.Spoken{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeefe"}}, Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, False{}})), cv_verdict(Da.cstep(Da.Waiting{}, Da.CFirst{Da.Pair{Da.Spoken{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}, Da.Unread{}, False{}})), cv_verdict(Da.cstep(Da.Waiting{}, Da.CFrame{Da.NoFile{}, True{}})), cv_verdict(Da.cstep(Da.Paired{}, Da.CFrame{Da.NoFile{}, True{}}))] == [Da.VRefuse{Dash.sp_missing()}, Da.VRefuse{Dash.sp_wrong()}, Da.VRefuse{Dash.sp_unset()}, Da.VRefuse{Dash.sp_missing()}, Da.VRefuse{Dash.sp_unset()}] : List<&2, Da.Verdict>}

law dash_conn_terms_witness:
  {[cv_is_run(Da.VRun{}), cv_is_run(Da.VPaired{}), cv_is_paired(Da.VPaired{}), cv_is_paired(Da.VClosed{}), cv_is_refuse(Da.VRefuse{"x"}), cv_is_refuse(Da.VRun{}), cv_is_closed(Da.Closed{}), cv_is_closed(Da.Waiting{}), cv_any_live([Da.VClosed{}, Da.VRun{}]), cv_any_live([Da.VRefuse{"x"}, Da.VClosed{}]), cv_ok([Da.VRun{}], PhWait{}), cv_ok([Da.VRefuse{"x"}, Da.VRun{}], PhWait{}), cv_ok([Da.VPaired{}, Da.VRun{}, Da.VRefuse{"x"}, Da.VClosed{}], PhWait{}), cv_matches(Da.CFrame{Da.NoFile{}, True{}}), cv_matches(Da.CFirst{Da.NoText{}, Da.NoFile{}, False{}}), cv_frame_ok(Da.Paired{}, Da.CFrame{Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, True{}}), cv_frame_ok(Da.Paired{}, Da.CFrame{Da.Unread{}, True{}}), cv_pair_ok(Da.Waiting{}, Da.CFirst{Da.Pair{Da.Spoken{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}, Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, True{}}), cv_pair_ok(Da.Waiting{}, Da.CFirst{Da.Pair{Da.Spoken{"0g112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}}, Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, True{}})] == [True{}, False{}, True{}, False{}, True{}, False{}, True{}, False{}, True{}, False{}, False{}, False{}, True{}, True{}, False{}, True{}, False{}, True{}, False{}] : List<&2, Bool>}

law dash_conn_entry_open:
  {FDa.open("") == (FDa.Live{Da.Waiting{}}, "") : FDa.St & String}

law dash_conn_entry_open_refused:
  for +s: String
  for h: {String.is_empty(s) == False{} : Bool}
  {FDa.open(s) == (FDa.Refused{}, SCon{'E', SCon{' ', "dash: the open takes no input"}}) : FDa.St & String}

law dash_conn_entry_refused_stays:
  for +s: String
  for +ins: List<&2, String>
  for h: {String.is_empty(s) == False{} : Bool}
  {cs_raw(ins, FDa.open(s)) == sp_open_refused() <> sp_shut(ins) : List<&2, String>}

law dash_conn_entry_reads:
  for +e: Da.CEv
  for +rest: String
  for h: {sp_fit_ev(e) == True{} : Bool}
  {FDa.get_ev(sp_w_ev(e, rest)) == Wr.Got{e, rest} : Wr.Dec<Da.CEv>}

law dash_conn_entry_exact:
  for +c: Da.Conn
  for +s: String
  for ok: {LawsBase.wire_opens_err(cs_out(FDa.step(FDa.Live{c}, s))) == False{} : Bool}
  exs e: Da.CEv
  {s == sp_w_ev(e, "") : String} & {sp_fit_ev(e) == True{} : Bool}

law dash_conn_entry_refuses:
  for +c: Da.Conn
  for +s: String
  for bad: {LawsBase.wire_opens_err(cs_out(FDa.step(FDa.Live{c}, s))) == True{} : Bool}
  {FDa.step(FDa.Live{c}, s) == (FDa.Live{c}, sp_malformed()) : FDa.St & String}

law dash_conn_entry_answers:
  for +c: Da.Conn
  for +e: Da.CEv
  for h: {sp_fit_ev(e) == True{} : Bool}
  {FDa.step(FDa.Live{c}, sp_w_ev(e, "")) == cs_reply(Da.cstep(c, e)) : FDa.St & String}

law dash_conn_entry_history:
  for +es: List<&2, Da.CEv>
  for fits: {sp_fit_evs(es) == True{} : Bool}
  {cs_feed(es, FDa.open("")) == "" <> cs_replies(es, Da.Waiting{}) : List<&2, String>}

law dash_closed_runs_nothing:
  for +ins: List<&2, String>
  {cw_quiet(cs_outs(ins, FDa.Live{Da.Closed{}})) == True{} : Bool}

law dash_rejected_runs_nothing:
  for +c: Da.Conn
  for +s: String
  for +t: String
  for +ins: List<&2, String>
  for refused: {cs_out(FDa.step(FDa.Live{c}, s)) == Wr.put_nat(2n, Wr.put_str(t, "")) : String}
  {cw_quiet(cs_outs(ins, cs_st(FDa.step(FDa.Live{c}, s)))) == True{} : Bool}

law dash_rotation_ends_connections:
  for +a: List<&2, Nat>
  for +g: Da.Disk
  for +b: List<&2, Nat>
  for +fs: List<&2, Da.Disk>
  for rotated: {Dash.sp_stored(g) == Some{b} : Maybe<&2, List<&2, Nat>>}
  for other: {cv_bytes_same(a, b) == False{} : Bool}
  for fits: {cv_fit_disks(g <> fs) == True{} : Bool}
  {cs_feed(cv_frames(Some{a}, g <> fs), (FDa.Live{Da.Paired{}}, "")) == "" <> sp_w_verdict(Da.VRefuse{Dash.sp_wrong()}) <> cw_closed(fs) : List<&2, String>}

law dash_rotation_rejects_old_tokens:
  for +t: String
  for +a: List<&2, Nat>
  for +g: Da.Disk
  for +b: List<&2, Nat>
  for +fs: List<&2, Da.Disk>
  for old: {Dash.sp_token(t) == Some{a} : Maybe<&2, List<&2, Nat>>}
  for rotated: {Dash.sp_stored(g) == Some{b} : Maybe<&2, List<&2, Nat>>}
  for other: {cv_bytes_same(a, b) == False{} : Bool}
  for fit: {LawsBase.wire_fits(String.length(t)) == True{} : Bool}
  for fits: {cv_fit_disks(g <> fs) == True{} : Bool}
  {cs_feed(cv_life(t, g, fs), FDa.open("")) == "" <> sp_w_verdict(Da.VRefuse{Dash.sp_wrong()}) <> cw_closed(fs) : List<&2, String>}

law dash_rotation_example:
  {[cs_feed(cv_life("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\n"}, [Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}]), FDa.open("")), cs_feed(cv_life("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff", Da.Holds{"ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\n"}, [Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}]), FDa.open("")), cs_feed(cv_frames(Dash.sp_token("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"), [Da.Holds{"ff112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}, Da.Holds{"00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff"}]), (FDa.Live{Da.Paired{}}, ""))] == [["", "0,", "1,"], ["", Wr.put_nat(2n, Wr.put_str(Dash.sp_wrong(), "")), "3,"], ["", Wr.put_nat(2n, Wr.put_str(Dash.sp_wrong(), "")), "3,"]] : List<&2, List<&2, String>>} & {[cw_quiet1("3,"), cw_quiet1("1,"), cw_quiet1(sp_malformed()), cv_bytes_same([1n, 2n], [1n, 2n]), cv_bytes_same([1n, 2n], [1n, 3n]), cv_bytes_same([1n], [1n, 2n])] == [True{}, False{}, True{}, True{}, False{}, False{}] : List<&2, Bool>}

law dash_conn_entry_example:
  {cs_raw(["0,2,0,64,00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff2,65,00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff\nT", "1,2,64,00112233445566778899aabbccddeeff00112233445566778899aabbccddeeffT", "1,0,F", "1,0,T", "2,", "1,0,Tx"], FDa.open("")) == ["", "0,", "1,", Wr.put_nat(2n, Wr.put_str(Dash.sp_unset(), "")), "3,", sp_malformed(), sp_malformed()] : List<&2, String>}

law dash_conn_fits_example:
  {sp_fit_evs([Da.CFirst{Da.Pair{Da.Spoken{"ab"}}, Da.Holds{"cd"}, True{}}, Da.CFirst{Da.NoText{}, Da.NoFile{}, False{}}, Da.CFrame{Da.Unread{}, True{}}, Da.CFrame{Da.Huge{}, False{}}]) == True{} : Bool}
