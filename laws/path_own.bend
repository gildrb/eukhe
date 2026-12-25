import Base
import ../bend/path_policy.bend as Pp
import ../bend/path_own.bend as Po
import ../bend/ffi_path_own.bend as FPo
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def po_then(a: Po.Wc, n: Nat, b: Po.Wc) -> Po.Wc:
  match a:
    case Po.Own{i}:
      Po.Own{i}
    case Po.Judged{c}:
      match b:
        case Po.Own{j}:
          Po.Own{Nat.add(n, j)}
        case Po.Judged{d}:
          Po.Judged{d}

def sp_po_code(c: Pp.Cls) -> Nat:
  match c:
    case Pp.Inside{}:
      0n
    case Pp.Outside{}:
      1n
    case Pp.Protected{}:
      2n
    case Pp.Secret{}:
      3n

def po_one(x: Po.Wc, +c: Pp.Cls) -> Bool:
  match x:
    case Po.Own{i}:
      Nat.is_eq(i, 0n)
    case Po.Judged{d}:
      Nat.is_eq(sp_po_code(d), sp_po_code(c))

def po_succ(xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      (1n+x) <> po_succ(rest)

def po_flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> rest:
      List.append(&2, Nat, po_succ(xs), 0n <> po_flat(rest))

def sp_po_rule(r: Po.Rule) -> List<&2, Nat>:
  match r:
    case Po.Tree{p}:
      0n <> p
    case Po.Dir{p}:
      1n <> p

def sp_po_rules(rs: List<&2, Po.Rule>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      sp_po_rule(r) <> sp_po_rules(rest)

def sp_po_ns(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def sp_po_req(q: FPo.Req, rest: String) -> String:
  match q:
    case FPo.Req{rs, at, c, w}:
      sp_po_ns(po_flat(sp_po_rules(rs)), sp_po_ns(at, Wr.put_nat(sp_po_code(c), Wr.put_bool(w, rest))))

def po_ns_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def po_req_fits(q: FPo.Req) -> Bool:
  match q:
    case FPo.Req{rs, at, c, w}:
      Bool.and(po_ns_fit(po_flat(sp_po_rules(rs))), po_ns_fit(at))

def sp_po_wc(x: Po.Wc) -> String:
  match x:
    case Po.Judged{c}:
      Wr.put_nat(0n, Wr.put_nat(sp_po_code(c), ""))
    case Po.Own{i}:
      Wr.put_nat(1n, Wr.put_nat(i, ""))

def sp_po_reply(q: FPo.Req) -> String:
  match q:
    case FPo.Req{rs, at, c, w}:
      sp_po_wc(Po.class(rs, at, c, w))

law path_own_read:
  for rs: List<&2, Po.Rule>
  for +at: List<&2, Nat>
  for c: Pp.Cls
  {Po.class(rs, at, c, False{}) == Po.Judged{c} : Po.Wc}

law path_own_none:
  for +at: List<&2, Nat>
  for c: Pp.Cls
  {Po.class(Nil{}, at, c, True{}) == Po.Judged{c} : Po.Wc}

law path_own_one:
  for r: Po.Rule
  for +at: List<&2, Nat>
  for +c: Pp.Cls
  {po_one(Po.class([r], at, c, True{}), c) == True{} : Bool}

law path_own_concat:
  for +xs: List<&2, Po.Rule>
  for +ys: List<&2, Po.Rule>
  for +at: List<&2, Nat>
  for +c: Pp.Cls
  {Po.class(List.append(&2, Po.Rule, xs, ys), at, c, True{}) == po_then(Po.class(xs, at, c, True{}), List.length(&2, Po.Rule, xs), Po.class(ys, at, c, True{})) : Po.Wc}

law path_own_tree:
  for +k: List<&2, Nat>
  for +p: List<&2, Nat>
  for c: Pp.Cls
  {Po.class([Po.Tree{p}], List.append(&2, Nat, k, p), c, True{}) == Po.Own{0n} : Po.Wc}

law path_own_tree_only:
  for +p: List<&2, Nat>
  for +at: List<&2, Nat>
  for c: Pp.Cls
  for own: {Po.class([Po.Tree{p}], at, c, True{}) == Po.Own{0n} : Po.Wc}
  exs k: List<&2, Nat>
  {at == List.append(&2, Nat, k, p) : List<&2, Nat>}

law path_own_dir:
  for +n: Nat
  for +p: List<&2, Nat>
  for +c: Pp.Cls
  {Po.class([Po.Dir{p}], p, c, True{}) == Po.Own{0n} : Po.Wc} & {Po.class([Po.Dir{p}], n <> p, c, True{}) == Po.Own{0n} : Po.Wc}

law path_own_dir_only:
  for +p: List<&2, Nat>
  for +at: List<&2, Nat>
  for c: Pp.Cls
  for own: {Po.class([Po.Dir{p}], at, c, True{}) == Po.Own{0n} : Po.Wc}
  exs k: List<&2, Nat>
  {at == List.append(&2, Nat, k, p) : List<&2, Nat>} & {Nat.is_lt(List.length(&2, Nat, k), 2n) == True{} : Bool}

law path_own_example:
  {[Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [8n, 2n, 1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [9n, 10n, 3n, 2n, 1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [11n, 5n, 2n, 1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [3n, 2n, 1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [9n, 12n, 2n, 1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [1n], Pp.Protected{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [14n, 7n, 1n], Pp.Inside{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [6n, 7n, 1n], Pp.Inside{}, True{}), Po.class([Po.Tree{[3n, 2n, 1n]}, Po.Tree{[4n, 2n, 1n]}, Po.Tree{[5n, 2n, 1n]}, Po.Tree{[6n, 7n, 1n]}, Po.Dir{[2n, 1n]}], [13n, 2n, 1n], Pp.Secret{}, False{})] == [Po.Own{4n}, Po.Own{0n}, Po.Own{2n}, Po.Own{0n}, Po.Judged{Pp.Protected{}}, Po.Judged{Pp.Protected{}}, Po.Judged{Pp.Inside{}}, Po.Own{3n}, Po.Judged{Pp.Secret{}}] : List<&2, Po.Wc>}

law path_own_entry_answers:
  for +q: FPo.Req
  for fits: {po_req_fits(q) == True{} : Bool}
  {FPo.ffi(sp_po_req(q, "")) == sp_po_reply(q) : String}

law path_own_entry_reads:
  for +q: FPo.Req
  for +rest: String
  for fits: {po_req_fits(q) == True{} : Bool}
  {FPo.get_req(sp_po_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FPo.Req>}

law path_own_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FPo.ffi(s)) == False{} : Bool}
  exs q: FPo.Req
  {s == sp_po_req(q, "") : String} & {po_req_fits(q) == True{} : Bool}

law path_own_entry_req_exact:
  for +s: String
  for +q: FPo.Req
  for +rest: String
  for +h: {FPo.get_req(s) == Wr.Got{q, rest} : Wr.Dec<FPo.Req>}
  {s == sp_po_req(q, rest) : String} & {po_req_fits(q) == True{} : Bool}

law path_own_entry_req_example:
  {[FPo.get_req(""), FPo.get_req("01,"), FPo.get_req("1,")] == [Wr.Bad{}, Wr.Bad{}, Wr.Bad{}] : List<&2, Wr.Dec<FPo.Req>>}

law path_own_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FPo.ffi(s)) == True{} : Bool}
  {FPo.ffi(s) == Wr.err("path_own: malformed request") : String}

law path_own_entry_example:
  {[FPo.ffi("4,1,3,2,0,3,5,2,1,2,T"), FPo.ffi("4,1,3,2,0,3,5,2,1,2,F"), FPo.ffi("4,2,3,2,0,4,9,5,2,1,2,T"), FPo.ffi("4,3,3,2,0,3,5,2,1,2,T"), FPo.ffi("4,1,3,2,0,3,5,2,1,4,T"), FPo.ffi("4,1,3,2,0,3,5,2,1,2,TT"), FPo.ffi("2,1,3,0,0,T")] == ["1,0,", "0,2,", "0,2,", Wr.err("path_own: malformed request"), Wr.err("path_own: malformed request"), Wr.err("path_own: malformed request"), Wr.err("path_own: malformed request")] : List<&2, String>}
