import Base
import ../bend/ffi_frames.bend as FFr
import ../bend/ffi_sandbox.bend as FSb
import ../bend/sandbox.bend as Sb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law proto_one_reply_each:
  for +fs: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  {Sb.reply.ids(Sb.Host.replies(Sb.serve(fs, max, allowed))) == Sb.frame.ids(fs) : List<&2, Nat>}

law proto_runs_only_accepted:
  for +fs: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  {Sb.all_ok(Sb.Host.ran(Sb.serve(fs, max, allowed)), max, allowed) == True{} : Bool}

law proto_runs_every_accepted:
  for +fs: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  {List.length(&2, Sb.Frame, Sb.Host.ran(Sb.serve(fs, max, allowed))) == Sb.oks(fs, max, allowed) : Nat}

law proto_rejects_oversize:
  for +i: Nat
  for +l: Nat
  for +k: Nat
  for +max: Nat
  for +allowed: List<&2, Nat>
  for over: {Nat.is_lt(max, l) == True{} : Bool}
  {Sb.serve([Sb.Frame{i, l, k}], max, allowed) == Sb.Host{[Sb.Err{i}], Nil{}} : Sb.Host}

law cow_keeps_parent:
  for +ks: List<&2, Nat>
  for +par: List<&2, Sb.Doc>
  for +base: List<&2, Sb.Doc>
  for +child: List<&2, Sb.Doc>
  for +k: Nat
  for listed: {Sb.elem(ks, k) == True{} : Bool}
  for calm: {Sb.m.eq(Sb.read(child, k), Sb.read(base, k)) == True{} : Bool}
  {Sb.read(Sb.Back.ws(Sb.back(ks, par, base, child)), k) == Sb.read(par, k) : Maybe<&2, Nat>}

law cow_takes_child:
  for +ks: List<&2, Nat>
  for +par: List<&2, Sb.Doc>
  for +base: List<&2, Sb.Doc>
  for +child: List<&2, Sb.Doc>
  for +k: Nat
  for listed: {Sb.elem(ks, k) == True{} : Bool}
  for moved: {Sb.m.eq(Sb.read(child, k), Sb.read(base, k)) == False{} : Bool}
  for still: {Sb.m.eq(Sb.read(par, k), Sb.read(base, k)) == True{} : Bool}
  {Sb.read(Sb.Back.ws(Sb.back(ks, par, base, child)), k) == Sb.read(child, k) : Maybe<&2, Nat>}

law cow_conflict_reported:
  for +ks: List<&2, Nat>
  for +par: List<&2, Sb.Doc>
  for +base: List<&2, Sb.Doc>
  for +child: List<&2, Sb.Doc>
  for +k: Nat
  for listed: {Sb.elem(ks, k) == True{} : Bool}
  for moved: {Sb.m.eq(Sb.read(child, k), Sb.read(base, k)) == False{} : Bool}
  for also: {Sb.m.eq(Sb.read(par, k), Sb.read(base, k)) == False{} : Bool}
  for apart: {Sb.m.eq(Sb.read(par, k), Sb.read(child, k)) == False{} : Bool}
  {Bool.and(Sb.m.eq(Sb.read(Sb.Back.ws(Sb.back(ks, par, base, child)), k), Sb.read(par, k)), Sb.elem(Sb.Back.clashes(Sb.back(ks, par, base, child)), k)) == True{} : Bool}

law cow_conflict_is_real:
  for +ks: List<&2, Nat>
  for +par: List<&2, Sb.Doc>
  for +base: List<&2, Sb.Doc>
  for +child: List<&2, Sb.Doc>
  for +k: Nat
  for clash: {Sb.elem(Sb.Back.clashes(Sb.back(ks, par, base, child)), k) == True{} : Bool}
  {Bool.or(Bool.or(Sb.m.eq(Sb.read(child, k), Sb.read(base, k)), Sb.m.eq(Sb.read(par, k), Sb.read(base, k))), Sb.m.eq(Sb.read(par, k), Sb.read(child, k))) == False{} : Bool}

law cow_same_means_equal:
  for +a: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for same: {Sb.m.eq(a, b) == True{} : Bool}
  {a == b : Maybe<&2, Nat>}

law cow_equal_is_same:
  for +a: Maybe<&2, Nat>
  {Sb.m.eq(a, a) == True{} : Bool}

law sandbox_elem_listed:
  for +pre: List<&2, Nat>
  for +x: Nat
  for +post: List<&2, Nat>
  {Sb.elem(List.append(&2, Nat, pre, x <> post), x) == True{} : Bool}

law sandbox_elem_only_listed:
  for +xs: List<&2, Nat>
  for +x: Nat
  for h: {Sb.elem(xs, x) == True{} : Bool}
  exs pre: List<&2, Nat>
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, x <> post) : List<&2, Nat>}

law sandbox_read_empty:
  for +p: Nat
  {Sb.read(Nil{}, p) == None{} : Maybe<&2, Nat>}

law sandbox_read_first:
  for +p: Nat
  for +b: Nat
  for +rest: List<&2, Sb.Doc>
  {Sb.read(Sb.Doc{p, b} <> rest, p) == Some{b} : Maybe<&2, Nat>}

law sandbox_read_skips:
  for +q: Nat
  for +b: Nat
  for +rest: List<&2, Sb.Doc>
  for +p: Nat
  for other: {Nat.is_eq(q, p) == False{} : Bool}
  {Sb.read(Sb.Doc{q, b} <> rest, p) == Sb.read(rest, p) : Maybe<&2, Nat>}

law sandbox_back_parts:
  for +w: List<&2, Sb.Doc>
  for +c: List<&2, Nat>
  {Sb.Back.ws(Sb.Back{w, c}) == w : List<&2, Sb.Doc>} & {Sb.Back.clashes(Sb.Back{w, c}) == c : List<&2, Nat>}

law proto_frame_ids:
  for +a: List<&2, Sb.Frame>
  for +b: List<&2, Sb.Frame>
  for +i: Nat
  for +l: Nat
  for +k: Nat
  {Sb.frame.ids(List.append(&2, Sb.Frame, a, b)) == List.append(&2, Nat, Sb.frame.ids(a), Sb.frame.ids(b)) : List<&2, Nat>} & {Sb.frame.ids([Sb.Frame{i, l, k}]) == [i] : List<&2, Nat>}

law proto_reply_ids:
  for +a: List<&2, Sb.Reply>
  for +b: List<&2, Sb.Reply>
  for +i: Nat
  {Sb.reply.ids(List.append(&2, Sb.Reply, a, b)) == List.append(&2, Nat, Sb.reply.ids(a), Sb.reply.ids(b)) : List<&2, Nat>} & ({Sb.reply.ids([Sb.Ok{i}]) == [i] : List<&2, Nat>} & {Sb.reply.ids([Sb.Err{i}]) == [i] : List<&2, Nat>})

law proto_all_ok_each:
  for +pre: List<&2, Sb.Frame>
  for +f: Sb.Frame
  for +post: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  for h: {Sb.all_ok(List.append(&2, Sb.Frame, pre, f <> post), max, allowed) == True{} : Bool}
  {Sb.accepts(max, allowed, f) == True{} : Bool}

law proto_all_ok_when:
  for +fs: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  for h: {Sb.all_ok(fs, max, allowed) == False{} : Bool}
  exs pre: List<&2, Sb.Frame>
  exs f: Sb.Frame
  exs post: List<&2, Sb.Frame>
  {fs == List.append(&2, Sb.Frame, pre, f <> post) : List<&2, Sb.Frame>} & {Sb.accepts(max, allowed, f) == False{} : Bool}

law proto_oks_adds:
  for +a: List<&2, Sb.Frame>
  for +b: List<&2, Sb.Frame>
  for +max: Nat
  for +allowed: List<&2, Nat>
  {Sb.oks(List.append(&2, Sb.Frame, a, b), max, allowed) == Nat.add(Sb.oks(a, max, allowed), Sb.oks(b, max, allowed)) : Nat}

law proto_oks_one:
  for +f: Sb.Frame
  for +max: Nat
  for +allowed: List<&2, Nat>
  {Sb.oks([f], max, allowed) == Bool.pick(Nat, Sb.accepts(max, allowed, f), 1n, 0n) : Nat}

law proto_host_parts:
  for +r: List<&2, Sb.Reply>
  for +x: List<&2, Sb.Frame>
  {Sb.Host.replies(Sb.Host{r, x}) == r : List<&2, Sb.Reply>} & {Sb.Host.ran(Sb.Host{r, x}) == x : List<&2, Sb.Frame>}

def CowPlan.go(calm: Bool, still: Bool, same: Bool, c: Maybe<&2, Nat>) -> Sb.Plan:
  match calm:
    case True{}:
      Sb.Keep{False{}}
    case False{}:
      match still:
        case True{}:
          match c:
            case None{}:
              Sb.Drop{}
            case Some{x}:
              Sb.Take{}
        case False{}:
          match same:
            case True{}:
              Sb.Keep{True{}}
            case False{}:
              Sb.Clash{}

def CowPlan(+p: Maybe<&2, Nat>, +b: Maybe<&2, Nat>, +c: Maybe<&2, Nat>) -> Sb.Plan:
  CowPlan.go(Sb.m.eq(c, b), Sb.m.eq(p, b), Sb.m.eq(p, c), c)

law cow_plan:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  {Sb.plan(p, b, c) == CowPlan(p, b, c) : Sb.Plan}

law cow_plan_is_merge:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  {Sb.Plan.merge(Sb.plan(p, b, c), p, c) == Sb.merge1(p, b, c) : Sb.One}

law cow_entry:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  for hp: {LawsBase.wire_mfits(p) == True{} : Bool}
  for hb: {LawsBase.wire_mfits(b) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(c) == True{} : Bool}
  {FSb.ffi(FSb.put_req(p, b, c)) == FSb.put_plan(Sb.plan(p, b, c), "") : String}

def cow_same_spec(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a b:
    case None{} None{}:
      True{}
    case None{} Some{y}:
      False{}
    case Some{x} None{}:
      False{}
    case Some{x} Some{y}:
      Nat.is_eq(x, y)

def cow_plan_spec(+p: Maybe<&2, Nat>, +b: Maybe<&2, Nat>, +c: Maybe<&2, Nat>) -> Sb.Plan:
  CowPlan.go(cow_same_spec(c, b), cow_same_spec(p, b), cow_same_spec(p, c), c)

def cow_spell_doc(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_nat(x, rest))

def cow_spell_req(p: Maybe<&2, Nat>, b: Maybe<&2, Nat>, c: Maybe<&2, Nat>, rest: String) -> String:
  cow_spell_doc(p, cow_spell_doc(b, cow_spell_doc(c, rest)))

def cow_spell_plan(x: Sb.Plan) -> String:
  match x:
    case Sb.Keep{t}:
      Wr.put_nat(0n, Wr.put_bool(t, ""))
    case Sb.Clash{}:
      Wr.put_nat(1n, "")
    case Sb.Take{}:
      Wr.put_nat(2n, "")
    case Sb.Drop{}:
      Wr.put_nat(3n, "")

def cow_req_fits(p: Maybe<&2, Nat>, b: Maybe<&2, Nat>, c: Maybe<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_mfits(p), Bool.and(LawsBase.wire_mfits(b), LawsBase.wire_mfits(c)))

def cow_err(t: String) -> String:
  SCon{'E', SCon{' ', t}}

def cow_read_doc.some(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{x, s}:
      Wr.Got{Some{x}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def cow_read_doc.tag(t: Nat, s: String) -> Wr.Dec<Maybe<&2, Nat>>:
  match t:
    case 0n:
      Wr.Got{None{}, s}
    case 1n:
      cow_read_doc.some(Wr.get_nat(s))
    case 2n+q:
      Wr.Bad{}

def cow_read_doc(r: Wr.Dec<Nat>) -> Wr.Dec<Maybe<&2, Nat>>:
  match r:
    case Wr.Got{t, s}:
      cow_read_doc.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

law cow_ffi_answers:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  for fits: {cow_req_fits(p, b, c) == True{} : Bool}
  {FSb.ffi(cow_spell_req(p, b, c, "")) == cow_spell_plan(cow_plan_spec(p, b, c)) : String}

law cow_ffi_example:
  {[FSb.ffi("1,5,1,5,1,6,"), FSb.ffi("1,5,1,5,0,"), FSb.ffi("1,6,1,4,1,6,"), FSb.ffi("1,5,1,4,1,6,"), FSb.ffi("0,0,0,")] == ["2,", "3,", "0,T", "1,", "0,F"] : List<&2, String>} &
  {[FSb.ffi(""), FSb.ffi("2,"), FSb.ffi("0,1,x"), FSb.ffi("0,0,3,"), FSb.ffi("0,0,0,x")] == [cow_err("sandbox: bad parent content"), cow_err("sandbox: bad parent content"), cow_err("sandbox: bad base content"), cow_err("sandbox: bad child content"), cow_err("sandbox: input left over")] : List<&2, String>}

law cow_req_fits_example:
  {[cow_req_fits(Some{5n}, None{}, Some{6n}), cow_req_fits(None{}, None{}, None{})] == [True{}, True{}] : List<&2, Bool>}

def cow_spell_answer(+p: Maybe<&2, Nat>, +b: Maybe<&2, Nat>, +c: Maybe<&2, Nat>) -> String:
  cow_spell_plan(Sb.plan(p, b, c))

law cow_entry_answers_spelled:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  for hp: {LawsBase.wire_mfits(p) == True{} : Bool}
  for hb: {LawsBase.wire_mfits(b) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(c) == True{} : Bool}
  {FSb.ffi(cow_spell_req(p, b, c, "")) == cow_spell_answer(p, b, c) : String}

law cow_entry_left_over:
  for +p: Maybe<&2, Nat>
  for +b: Maybe<&2, Nat>
  for +c: Maybe<&2, Nat>
  for hp: {LawsBase.wire_mfits(p) == True{} : Bool}
  for hb: {LawsBase.wire_mfits(b) == True{} : Bool}
  for hc: {LawsBase.wire_mfits(c) == True{} : Bool}
  for +more: String
  for some: {String.is_empty(more) == False{} : Bool}
  {FSb.ffi(cow_spell_req(p, b, c, more)) == Wr.err("sandbox: input left over") : String}

law cow_entry_malformed_unless_parent:
  for +s: String
  for other: {String.eq(FSb.ffi(s), Wr.err("sandbox: bad parent content")) == False{} : Bool}
  exs m: Maybe<&2, Nat>
  exs rest: String
  {s == cow_spell_doc(m, rest) : String} & {LawsBase.wire_mfits(m) == True{} : Bool}

law cow_entry_malformed_unless_base:
  for +p: Maybe<&2, Nat>
  for hp: {LawsBase.wire_mfits(p) == True{} : Bool}
  for +t: String
  for other: {String.eq(FSb.ffi(cow_spell_doc(p, t)), Wr.err("sandbox: bad base content")) == False{} : Bool}
  exs m: Maybe<&2, Nat>
  exs rest: String
  {t == cow_spell_doc(m, rest) : String} & {LawsBase.wire_mfits(m) == True{} : Bool}

law cow_entry_malformed_unless_child:
  for +p: Maybe<&2, Nat>
  for hp: {LawsBase.wire_mfits(p) == True{} : Bool}
  for +b: Maybe<&2, Nat>
  for hb: {LawsBase.wire_mfits(b) == True{} : Bool}
  for +t: String
  for other: {String.eq(FSb.ffi(cow_spell_doc(p, cow_spell_doc(b, t))), Wr.err("sandbox: bad child content")) == False{} : Bool}
  exs m: Maybe<&2, Nat>
  exs rest: String
  {t == cow_spell_doc(m, rest) : String} & {LawsBase.wire_mfits(m) == True{} : Bool}

law cow_entry_malformed_unless_request:
  for +s: String
  for np: {String.eq(FSb.ffi(s), Wr.err("sandbox: bad parent content")) == False{} : Bool}
  for nb: {String.eq(FSb.ffi(s), Wr.err("sandbox: bad base content")) == False{} : Bool}
  for nc: {String.eq(FSb.ffi(s), Wr.err("sandbox: bad child content")) == False{} : Bool}
  exs p: Maybe<&2, Nat>
  exs b: Maybe<&2, Nat>
  exs c: Maybe<&2, Nat>
  exs rest: String
  {(s, Bool.and(LawsBase.wire_mfits(p), Bool.and(LawsBase.wire_mfits(b), LawsBase.wire_mfits(c)))) == (cow_spell_req(p, b, c, rest), True{}) : String & Bool}

law cow_entry_tags_example:
  {[FSb.ffi("0,0,0,"), FSb.ffi("1,0,1,1,1,0,"), FSb.ffi("1,0,1,0,1,2,"), FSb.ffi("1,0,1,0,0,"), FSb.ffi("1,0,1,1,1,2,"), FSb.ffi(""), FSb.ffi("2,0,0,"), FSb.ffi("0,1,"), FSb.ffi("0,0,2,"), FSb.ffi("0,0,0,0,")] == ["0,F", "0,T", "2,", "3,", "1,", "E sandbox: bad parent content", "E sandbox: bad parent content", "E sandbox: bad base content", "E sandbox: bad child content", "E sandbox: input left over"] : List<&2, String>}

def kind_spec(k: Sb.Typed) -> Sb.Verdict:
  match k:
    case Sb.Unnamed{}:
      Sb.Kindless{}
    case Sb.Named{s}:
      match s:
        case True{}:
          Sb.Serve{}
        case False{}:
          Sb.NotServed{}

law frames_admit_seen:
  for +max: Nat
  for +len: Nat
  for k: Sb.Typed
  {Sb.admit(max, False{}, len, k) == Sb.Duplicate{} : Sb.Verdict}

law frames_admit_oversize:
  for +max: Nat
  for +len: Nat
  for k: Sb.Typed
  for over: {Nat.is_lt(max, len) == True{} : Bool}
  {Sb.admit(max, True{}, len, k) == Sb.Oversize{} : Sb.Verdict}

law frames_admit_within:
  for +max: Nat
  for +len: Nat
  for +k: Sb.Typed
  for fits: {Nat.is_le(len, max) == True{} : Bool}
  {Sb.admit(max, True{}, len, k) == kind_spec(k) : Sb.Verdict}

law frames_admit_serves_accepted:
  for +max: Nat
  for +allowed: List<&2, Nat>
  for +i: Nat
  for +len: Nat
  for +k: Nat
  {Sb.Verdict.serve(Sb.admit(max, True{}, len, Sb.Named{Sb.elem(allowed, k)})) == Sb.accepts(max, allowed, Sb.Frame{i, len, k}) : Bool}

def serve_spec(v: Sb.Verdict) -> Bool:
  match v:
    case Sb.Serve{}:
      True{}
    case Sb.Duplicate{}:
      False{}
    case Sb.Oversize{}:
      False{}
    case Sb.Kindless{}:
      False{}
    case Sb.NotServed{}:
      False{}

law frames_verdict_serve_exact:
  for v: Sb.Verdict
  {Sb.Verdict.serve(v) == serve_spec(v) : Bool}

def fr_spell_kind(k: Sb.Typed, rest: String) -> String:
  match k:
    case Sb.Unnamed{}:
      Wr.put_nat(0n, rest)
    case Sb.Named{s}:
      Wr.put_nat(1n, Wr.put_bool(s, rest))

def fr_spell_req(q: FFr.Req, rest: String) -> String:
  match q:
    case FFr.Req{m, f, l, k}:
      Wr.put_nat(m, Wr.put_bool(f, Wr.put_nat(l, fr_spell_kind(k, rest))))

def fr_req_fits(q: FFr.Req) -> Bool:
  match q:
    case FFr.Req{m, f, l, k}:
      Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(l))

def fr_spell_verdict(v: Sb.Verdict) -> String:
  match v:
    case Sb.Serve{}:
      Wr.put_nat(0n, "")
    case Sb.Duplicate{}:
      Wr.put_nat(1n, "")
    case Sb.Oversize{}:
      Wr.put_nat(2n, "")
    case Sb.Kindless{}:
      Wr.put_nat(3n, "")
    case Sb.NotServed{}:
      Wr.put_nat(4n, "")

def fr_spell_answer(q: FFr.Req) -> String:
  match q:
    case FFr.Req{m, f, l, k}:
      fr_spell_verdict(Sb.admit(m, f, l, k))

def fr_malformed() -> String:
  SCon{'E', SCon{' ', "frames: malformed request"}}

def fr_read_named(r: Wr.Dec<Bool>) -> Wr.Dec<Sb.Typed>:
  match r:
    case Wr.Got{b, s}:
      Wr.Got{Sb.Named{b}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_kind.tag(t: Nat, s: String) -> Wr.Dec<Sb.Typed>:
  match t:
    case 0n:
      Wr.Got{Sb.Unnamed{}, s}
    case 1n:
      fr_read_named(Wr.get_bool(s))
    case 2n+u:
      Wr.Bad{}

def fr_read_kind(r: Wr.Dec<Nat>) -> Wr.Dec<Sb.Typed>:
  match r:
    case Wr.Got{t, s}:
      fr_read_kind.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_req.kind(m: Nat, f: Bool, l: Nat, r: Wr.Dec<Sb.Typed>) -> Wr.Dec<FFr.Req>:
  match r:
    case Wr.Got{k, s}:
      Wr.Got{FFr.Req{m, f, l, k}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_req.len(m: Nat, f: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<FFr.Req>:
  match r:
    case Wr.Got{l, s}:
      fr_read_req.kind(m, f, l, fr_read_kind(Wr.get_nat(s)))
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_req.fresh(m: Nat, r: Wr.Dec<Bool>) -> Wr.Dec<FFr.Req>:
  match r:
    case Wr.Got{f, s}:
      fr_read_req.len(m, f, Wr.get_nat(s))
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_req.max(r: Wr.Dec<Nat>) -> Wr.Dec<FFr.Req>:
  match r:
    case Wr.Got{m, s}:
      fr_read_req.fresh(m, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def fr_read_req(s: String) -> Wr.Dec<FFr.Req>:
  fr_read_req.max(Wr.get_nat(s))

def fr_spec.end(whole: Bool, q: FFr.Req) -> String:
  match whole:
    case True{}:
      fr_spell_answer(q)
    case False{}:
      fr_malformed()

def fr_spec.run(r: Wr.Dec<FFr.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      fr_spec.end(Wr.end(s), q)
    case Wr.Bad{}:
      fr_malformed()

def fr_spec(s: String) -> String:
  fr_spec.run(fr_read_req(s))

law frames_ffi_exact:
  for +s: String
  {FFr.ffi(s) == fr_spec(s) : String}

law frames_ffi_answers:
  for +q: FFr.Req
  for fits: {fr_req_fits(q) == True{} : Bool}
  {FFr.ffi(fr_spell_req(q, "")) == fr_spell_answer(q) : String}

law frames_ffi_left_over:
  for +q: FFr.Req
  for +more: String
  for fits: {fr_req_fits(q) == True{} : Bool}
  for some: {String.is_empty(more) == False{} : Bool}
  {FFr.ffi(fr_spell_req(q, more)) == fr_malformed() : String}

law frames_ffi_example:
  {FFr.ffi("100,T100,1,T") == "0," : String} &
  {FFr.ffi("100,F10,1,T") == "1," : String} &
  {FFr.ffi("100,T101,0,") == "2," : String} &
  {FFr.ffi("100,T10,0,") == "3," : String} &
  {FFr.ffi("100,T10,1,F") == "4," : String} &
  {FFr.ffi("100,T10,2,") == fr_malformed() : String}
