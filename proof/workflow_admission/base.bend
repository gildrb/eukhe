# eukhe: shared proofs for unbounded admission and its no-pool grammar.

import Base
import ../../bend/workflow.bend as W
import ../../bend/workflow_admission.bend as A
import ../../bend/ffi_workflow.bend as OldF
import ../../bend/ffi_workflow_admission.bend as F
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as B
import ../../laws/wire.bend as Wire
import ../../laws/workflow/model.bend as Old
import ../../laws/workflow_admission.bend as Laws
import ../workflow/base.bend as OW
import ../workflow/wfw_answers_spelled/spell.bend as Spell
import ../workflow/wfw_reads_only_requests.bend as Read
import ../base/logic/bool.bend as BoolProof

# This projection exists only in proofs: a fresh one-unit call of the old
# rule agrees with the unbounded adapter. No pool is retained or shipped.
def first(d: W.Admit & W.Pool) -> W.Admit:
  (a, p) = d
  a

def project.fresh(hit: Maybe<&2, Nat>) -> {first(W.admit.fresh(hit, W.Pool{0n, 1n})) == A.admit.fresh(hit) : W.Admit}:
  match hit:
    case Some{i}:
      {==}
    case None{}:
      {==}

def project(prior: Maybe<&2, W.Sts>, k: Nat, rows: List<&2, W.Row>) -> {first(W.admit(prior, k, rows, W.Pool{0n, 1n})) == A.admit(prior, k, rows) : W.Admit}:
  match prior:
    case Some{s}:
      {==}
    case None{}:
      project.fresh(W.found(rows, k, 0n))

def project.answer(+prior: Maybe<&2, W.Sts>, +k: Nat, +rows: List<&2, W.Row>, +a: W.Admit, +p: W.Pool,
  e: {W.admit(prior, k, rows, W.Pool{0n, 1n}) == (a, p) : W.Admit & W.Pool}) -> {A.admit(prior, k, rows) == a : W.Admit}:
  Equal.trans(W.Admit, A.admit(prior, k, rows), first(W.admit(prior, k, rows, W.Pool{0n, 1n})), a,
    Equal.sym(W.Admit, first(W.admit(prior, k, rows, W.Pool{0n, 1n})), A.admit(prior, k, rows), project(prior, k, rows)),
    Equal.cong(W.Admit & W.Pool, W.Admit, first, W.admit(prior, k, rows, W.Pool{0n, 1n}), (a, p), e))

def concurrency.ok(l: W.Limits, +c: Nat, +cap: Nat,
  h: {Old.wf_limits_ok(l, c, 0n, cap) == True{} : Bool}) -> {Bool.and(Nat.is_le(A.concurrency.of(l), c), Old.wf_conc_ok(A.concurrency.of(l), c, cap)) == True{} : Bool}:
  match l:
    case W.Limits{+v, m}:
      BoolProof.and_r(Nat.is_eq(m, 0n), Bool.and(Nat.is_le(v, c), Old.wf_conc_ok(v, c, cap)), h)

# Read the independently spelled fields using the old field codecs.
def read.spelled(+q: F.Req, +rest: String, +fits: {Laws.wa_req_fits(q) == True{} : Bool}) -> {F.get_req(Laws.wa_spell_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<F.Req>}:
  match q:
    case F.AdmitReq{+prior, +k, +rows}:
      +tail = Old.wfw_spell_rows(rows, rest)
      %Equal.sym(String, Old.wfw_spell_prior(prior, Wr.put_nat(k, tail)), OldF.put_prior(prior, Wr.put_nat(k, tail)), Spell.sp.prior(prior, Wr.put_nat(k, tail))) : {F.get_req.admit(OldF.get_prior(_)) == Wr.Got{F.AdmitReq{prior, k, rows}, rest} : Wr.Dec<F.Req>}
      %OW.pww.prior(prior, Wr.put_nat(k, tail)) : {F.get_req.admit(_) == Wr.Got{F.AdmitReq{prior, k, rows}, rest} : Wr.Dec<F.Req>}
      %OW.pww.nat(k, tail, BoolProof.and_l(B.wire_fits(k), Bool.and(B.wire_fits(List.length(&2, W.Row, rows)), Old.wfw_rows_fit(rows)), fits)) : {F.get_req.key(prior, _) == Wr.Got{F.AdmitReq{prior, k, rows}, rest} : Wr.Dec<F.Req>}
      %Equal.sym(String, Old.wfw_spell_rows(rows, rest), Wr.put_list(~W.Row, ~OldF.put_row, rows, rest), Spell.sp.rows(rows, rest)) : {F.get_req.rows(prior, k, Wr.get_list(~W.Row, ~OldF.get_row, _)) == Wr.Got{F.AdmitReq{prior, k, rows}, rest} : Wr.Dec<F.Req>}
      %OW.pww.rows(rows, rest, BoolProof.and_r(B.wire_fits(k), Bool.and(B.wire_fits(List.length(&2, W.Row, rows)), Old.wfw_rows_fit(rows)), fits)) : {F.get_req.rows(prior, k, _) == Wr.Got{F.AdmitReq{prior, k, rows}, rest} : Wr.Dec<F.Req>}
      {==}
    case F.ConcurrencyReq{+c, +cap}:
      %OW.pww.nat(c, Wr.put_nat(cap, rest), BoolProof.and_l(B.wire_fits(c), B.wire_fits(cap), fits)) : {F.get_req.concurrency(_) == Wr.Got{F.ConcurrencyReq{c, cap}, rest} : Wr.Dec<F.Req>}
      %OW.pww.nat(cap, rest, BoolProof.and_r(B.wire_fits(c), B.wire_fits(cap), fits)) : {F.get_req.cap(c, _) == Wr.Got{F.ConcurrencyReq{c, cap}, rest} : Wr.Dec<F.Req>}
      {==}

def answer.spelled(q: F.Req) -> {F.answer(q) == Laws.wa_spell_answer(q) : String}:
  match q:
    case F.AdmitReq{+prior, +k, +rows}:
      Equal.sym(String, Old.wfw_spell_admit(A.admit(prior, k, rows), ""), OldF.put_admit(A.admit(prior, k, rows), ""), Spell.sp.admit(A.admit(prior, k, rows), ""))
    case F.ConcurrencyReq{c, cap}:
      {==}

def entry.spelled(+q: F.Req, +rest: String, fits: {Laws.wa_req_fits(q) == True{} : Bool}) -> {F.ffi(Laws.wa_spell_req(q, rest)) == F.ffi.end(Wr.end(rest), q) : String}:
  %Equal.sym(Wr.Dec<F.Req>, F.get_req(Laws.wa_spell_req(q, rest)), Wr.Got{q, rest}, read.spelled(q, rest, fits)) : {F.ffi.go(_) == F.ffi.end(Wr.end(rest), q) : String}
  {==}

# Parser inversion reuses the already-proven status/prior/row grammar.
# Only this new request's two field sequences need their own proof.
def exact.pack(-s: String, -q: F.Req, -rest: String,
  e: {s == Laws.wa_spell_req(q, rest) : String}, f: {Laws.wa_req_fits(q) == True{} : Bool}) -> Laws.wa_decoded(s, Wr.Got{q, rest}):
  %Equal.sym(String, s, Laws.wa_spell_req(q, rest), e) : {(_, Laws.wa_req_fits(q)) == (Laws.wa_spell_req(q, rest), True{}) : String & Bool}
  %Equal.sym(Bool, Laws.wa_req_fits(q), True{}, f) : {(Laws.wa_spell_req(q, rest), _) == (Laws.wa_spell_req(q, rest), True{}) : String & Bool}
  {==}

def exact.rows(-s: String, +prior: Maybe<&2, W.Sts>, +k: Nat, -s2: String,
  pre: {s == Wr.put_nat(0n, Old.wfw_spell_prior(prior, Wr.put_nat(k, s2))) : String}, fk: {B.wire_fits(k) == True{} : Bool},
  d: Wr.Dec<List<&2, W.Row>>, inv: Read.wc.LS(s2, d)) -> Laws.wa_decoded(s, F.get_req.rows(prior, k, d)):
  match d:
    case Wr.Got{+rows, +rest}:
      (e, f) = inv
      (fl, fr) = f
      exact.pack(s, F.AdmitReq{prior, k, rows}, rest,
        Read.wc.step(z => Wr.put_nat(0n, Old.wfw_spell_prior(prior, Wr.put_nat(k, z))), s, s2, Old.wfw_spell_rows(rows, rest), pre, e),
        OW.pw.and_t(B.wire_fits(k), Bool.and(B.wire_fits(List.length(&2, W.Row, rows)), Old.wfw_rows_fit(rows)), fk,
          OW.pw.and_t(B.wire_fits(List.length(&2, W.Row, rows)), Old.wfw_rows_fit(rows), fl, fr)))
    case Wr.Bad{}:
      Unit{}

def exact.key(-s: String, +prior: Maybe<&2, W.Sts>, +s1: String,
  pre: {s == Wr.put_nat(0n, Old.wfw_spell_prior(prior, s1)) : String},
  d: Wr.Dec<Nat>, ed: {Wr.get_nat(s1) == d : Wr.Dec<Nat>}) -> Laws.wa_decoded(s, F.get_req.key(prior, d)):
  match d:
    case Wr.Got{+k, +s2}:
      +e = ed
      exact.rows(s, prior, k, s2,
        Read.wc.step(z => Wr.put_nat(0n, Old.wfw_spell_prior(prior, z)), s, s1, Wr.put_nat(k, s2), pre, Wire.wire_nat_exact(s1, k, s2, e)),
        Wire.wire_nat_decoded_fits(s1, k, s2, e), Wr.get_list(~W.Row, ~OldF.get_row, s2), Read.wc.rows(s2))
    case Wr.Bad{}:
      Unit{}

def exact.admit(-s: String, -s0: String, pre: {s == Wr.put_nat(0n, s0) : String},
  d: Wr.Dec<Maybe<&2, W.Sts>>, inv: Read.wc.Prior(s0, d)) -> Laws.wa_decoded(s, F.get_req.admit(d)):
  match d:
    case Wr.Got{+prior, +s1}:
      exact.key(s, prior, s1,
        Read.wc.step(z => Wr.put_nat(0n, z), s, s0, Old.wfw_spell_prior(prior, s1), pre, inv), Wr.get_nat(s1), {==})
    case Wr.Bad{}:
      Unit{}

def exact.cap(-s: String, +c: Nat, +s1: String,
  pre: {s == Wr.put_nat(1n, Wr.put_nat(c, s1)) : String}, fc: {B.wire_fits(c) == True{} : Bool},
  d: Wr.Dec<Nat>, ed: {Wr.get_nat(s1) == d : Wr.Dec<Nat>}) -> Laws.wa_decoded(s, F.get_req.cap(c, d)):
  match d:
    case Wr.Got{+cap, +rest}:
      +e = ed
      exact.pack(s, F.ConcurrencyReq{c, cap}, rest,
        Read.wc.step(z => Wr.put_nat(1n, Wr.put_nat(c, z)), s, s1, Wr.put_nat(cap, rest), pre, Wire.wire_nat_exact(s1, cap, rest, e)),
        OW.pw.and_t(B.wire_fits(c), B.wire_fits(cap), fc, Wire.wire_nat_decoded_fits(s1, cap, rest, e)))
    case Wr.Bad{}:
      Unit{}

def exact.concurrency(-s: String, +s0: String, pre: {s == Wr.put_nat(1n, s0) : String},
  d: Wr.Dec<Nat>, ed: {Wr.get_nat(s0) == d : Wr.Dec<Nat>}) -> Laws.wa_decoded(s, F.get_req.concurrency(d)):
  match d:
    case Wr.Got{+c, +s1}:
      +e = ed
      exact.cap(s, c, s1,
        Read.wc.step(z => Wr.put_nat(1n, z), s, s0, Wr.put_nat(c, s1), pre, Wire.wire_nat_exact(s0, c, s1, e)),
        Wire.wire_nat_decoded_fits(s0, c, s1, e), Wr.get_nat(s1), {==})
    case Wr.Bad{}:
      Unit{}

def exact.go(+s: String, d: Wr.Dec<Nat>, ed: {Wr.get_nat(s) == d : Wr.Dec<Nat>}) -> Laws.wa_decoded(s, F.get_req.go(d)):
  match d:
    case Wr.Got{+tag, +rest}:
      match tag:
        case 0n:
          exact.admit(s, rest, Wire.wire_nat_exact(s, 0n, rest, ed), OldF.get_prior(rest), Read.wc.prior(rest))
        case 1n:
          exact.concurrency(s, rest, Wire.wire_nat_exact(s, 1n, rest, ed), Wr.get_nat(rest), {==})
        case 2n+n:
          Unit{}
    case Wr.Bad{}:
      Unit{}
