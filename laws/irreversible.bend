import Base
import ../bend/irreversible.bend as Ir
import ../bend/ffi_irreversible.bend as FIr
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ir_rwx(c: Nat) -> Bool:
  match c:
    case 0n:
      True{}
    case 1n+a:
      match a:
        case 0n:
          True{}
        case 1n+b:
          match b:
            case 0n:
              True{}
            case 1n+d:
              False{}

def ir_has(es: List<&2, Ir.Entry>, +k: Nat) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Ir.Entry{j, r}:
          Bool.or(Nat.is_eq(j, k), ir_has(rest, k))

def ir_once(es: List<&2, Ir.Entry>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> +rest:
      match e:
        case Ir.Entry{k, r}:
          Bool.and(Bool.not(ir_has(rest, k)), ir_once(rest))

def ir_answers(ops: List<&2, Ir.Entry>, +es: List<&2, Ir.Entry>) -> List<&2, Ir.Recorded>:
  match ops:
    case Nil{}:
      Nil{}
    case op <> rest:
      match op:
        case Ir.Entry{+k, +r}:
          Ir.record(es, k) <> ir_answers(rest, Ir.keep(es, k, r))

def ir_news(as: List<&2, Ir.Recorded>) -> List<&2, Nat>:
  match as:
    case Nil{}:
      Nil{}
    case a <> rest:
      match a:
        case Ir.New{n}:
          n <> ir_news(rest)
        case Ir.Known{n}:
          ir_news(rest)

def ir_upto(n: Nat) -> List<&2, Nat>:
  match n:
    case 0n:
      Nil{}
    case 1n++m:
      List.append(&2, Nat, ir_upto(m), [1n+m])

def ir_in_run(hit: Bool, n: Nat) -> List<&2, Nat>:
  match hit:
    case True{}:
      [n]
    case False{}:
      Nil{}

def ir_added(held: Bool, k: Nat, r: Nat) -> List<&2, Ir.Entry>:
  match held:
    case True{}:
      Nil{}
    case False{}:
      [Ir.Entry{k, r}]

def sp_ir_ns(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def sp_ir_ledger(es: List<&2, Ir.Entry>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Ir.Entry{k, r}:
          k <> r <> sp_ir_ledger(rest)

def sp_ir_req(q: FIr.Req, rest: String) -> String:
  match q:
    case FIr.QClasses{cs}:
      Wr.put_nat(0n, sp_ir_ns(cs, rest))
    case FIr.QRecord{es, k}:
      Wr.put_nat(1n, sp_ir_ns(sp_ir_ledger(es), Wr.put_nat(k, rest)))
    case FIr.QReport{es, r}:
      Wr.put_nat(2n, sp_ir_ns(sp_ir_ledger(es), Wr.put_nat(r, rest)))

def ir_ns_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def ir_req_fits(q: FIr.Req) -> Bool:
  match q:
    case FIr.QClasses{cs}:
      ir_ns_fit(cs)
    case FIr.QRecord{es, k}:
      Bool.and(ir_ns_fit(sp_ir_ledger(es)), LawsBase.wire_fits(k))
    case FIr.QReport{es, r}:
      Bool.and(ir_ns_fit(sp_ir_ledger(es)), LawsBase.wire_fits(r))

def sp_ir_recorded(a: Ir.Recorded) -> String:
  match a:
    case Ir.New{n}:
      Wr.put_nat(0n, Wr.put_nat(n, ""))
    case Ir.Known{n}:
      Wr.put_nat(1n, Wr.put_nat(n, ""))

def sp_ir_reply(q: FIr.Req) -> String:
  match q:
    case FIr.QClasses{cs}:
      Wr.put_bool(Ir.irreversible(cs), "")
    case FIr.QRecord{es, k}:
      sp_ir_recorded(Ir.record(es, k))
    case FIr.QReport{es, r}:
      sp_ir_ns(Ir.report(es, r), "")

law irreversible_none:
  {Ir.irreversible(Nil{}) == False{} : Bool}

law irreversible_one:
  for +c: Nat
  {Ir.irreversible([c]) == Bool.not(ir_rwx(c)) : Bool}

law irreversible_concat:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  {Ir.irreversible(List.append(&2, Nat, xs, ys)) == Bool.or(Ir.irreversible(xs), Ir.irreversible(ys)) : Bool}

law irreversible_example:
  {[Ir.irreversible([0n]), Ir.irreversible([1n]), Ir.irreversible([2n]), Ir.irreversible([0n, 1n, 2n]), Ir.irreversible([3n]), Ir.irreversible([4n]), Ir.irreversible([5n]), Ir.irreversible([6n]), Ir.irreversible([7n]), Ir.irreversible([9n]), Ir.irreversible([2n, 3n])] == [False{}, False{}, False{}, False{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

law irreversible_record_new:
  for +es: List<&2, Ir.Entry>
  for +k: Nat
  for +r: Nat
  for fresh: {ir_has(es, k) == False{} : Bool}
  {Ir.record(es, k) == Ir.New{1n+List.length(&2, Ir.Entry, es)} : Ir.Recorded} & {Ir.keep(es, k, r) == List.append(&2, Ir.Entry, es, [Ir.Entry{k, r}]) : List<&2, Ir.Entry>}

law irreversible_record_known:
  for +pre: List<&2, Ir.Entry>
  for +k: Nat
  for +q: Nat
  for +post: List<&2, Ir.Entry>
  for +r: Nat
  for first: {ir_has(pre, k) == False{} : Bool}
  {Ir.record(List.append(&2, Ir.Entry, pre, Ir.Entry{k, q} <> post), k) == Ir.Known{1n+List.length(&2, Ir.Entry, pre)} : Ir.Recorded} & {Ir.keep(List.append(&2, Ir.Entry, pre, Ir.Entry{k, q} <> post), k, r) == List.append(&2, Ir.Entry, pre, Ir.Entry{k, q} <> post) : List<&2, Ir.Entry>}

law irreversible_history_keeps:
  for ops: List<&2, Ir.Entry>
  for +es: List<&2, Ir.Entry>
  exs t: List<&2, Ir.Entry>
  {Ir.history(ops, es) == List.append(&2, Ir.Entry, es, t) : List<&2, Ir.Entry>}

law irreversible_history_holds:
  for ops: List<&2, Ir.Entry>
  for +es: List<&2, Ir.Entry>
  for +k: Nat
  {ir_has(Ir.history(ops, es), k) == Bool.or(ir_has(es, k), ir_has(ops, k)) : Bool}

law irreversible_history_once:
  for ops: List<&2, Ir.Entry>
  for +es: List<&2, Ir.Entry>
  for once: {ir_once(es) == True{} : Bool}
  {ir_once(Ir.history(ops, es)) == True{} : Bool}

law irreversible_history_ids:
  for ops: List<&2, Ir.Entry>
  for +es: List<&2, Ir.Entry>
  {List.append(&2, Nat, ir_upto(List.length(&2, Ir.Entry, es)), ir_news(ir_answers(ops, es))) == ir_upto(List.length(&2, Ir.Entry, Ir.history(ops, es))) : List<&2, Nat>}

law irreversible_history_example:
  {ir_answers([Ir.Entry{5n, 1n}, Ir.Entry{8n, 1n}, Ir.Entry{5n, 2n}, Ir.Entry{2n, 2n}], Nil{}) == [Ir.New{1n}, Ir.New{2n}, Ir.Known{1n}, Ir.New{3n}] : List<&2, Ir.Recorded>} & {Ir.history([Ir.Entry{5n, 1n}, Ir.Entry{8n, 1n}, Ir.Entry{5n, 2n}, Ir.Entry{2n, 2n}], Nil{}) == [Ir.Entry{5n, 1n}, Ir.Entry{8n, 1n}, Ir.Entry{2n, 2n}] : List<&2, Ir.Entry>}

law irreversible_history_last:
  for ops: List<&2, Ir.Entry>
  for +es: List<&2, Ir.Entry>
  for +k: Nat
  for +r: Nat
  {Ir.history(List.append(&2, Ir.Entry, ops, [Ir.Entry{k, r}]), es) == List.append(&2, Ir.Entry, Ir.history(ops, es), ir_added(ir_has(Ir.history(ops, es), k), k, r)) : List<&2, Ir.Entry>}

law irreversible_history_runs_example:
  {Ir.history([Ir.Entry{5n, 0n}, Ir.Entry{3n, 0n}, Ir.Entry{5n, 7n}, Ir.Entry{8n, 7n}], Nil{}) == [Ir.Entry{5n, 0n}, Ir.Entry{3n, 0n}, Ir.Entry{8n, 7n}] : List<&2, Ir.Entry>} & {[Ir.report(Ir.history([Ir.Entry{5n, 0n}, Ir.Entry{3n, 0n}, Ir.Entry{5n, 7n}, Ir.Entry{8n, 7n}], Nil{}), 0n), Ir.report(Ir.history([Ir.Entry{5n, 0n}, Ir.Entry{3n, 0n}, Ir.Entry{5n, 7n}, Ir.Entry{8n, 7n}], Nil{}), 7n)] == [[1n, 2n], [3n]] : List<&2, List<&2, Nat>>}

law irreversible_report_none:
  for +r: Nat
  {Ir.report(Nil{}, r) == Nil{} : List<&2, Nat>}

law irreversible_report_last:
  for +es: List<&2, Ir.Entry>
  for +k: Nat
  for +q: Nat
  for +r: Nat
  {Ir.report(List.append(&2, Ir.Entry, es, [Ir.Entry{k, q}]), r) == List.append(&2, Nat, Ir.report(es, r), ir_in_run(Nat.is_eq(q, r), 1n+List.length(&2, Ir.Entry, es))) : List<&2, Nat>}

law irreversible_report_example:
  {[Ir.report([Ir.Entry{4n, 1n}, Ir.Entry{6n, 2n}, Ir.Entry{7n, 1n}], 1n), Ir.report([Ir.Entry{4n, 1n}, Ir.Entry{6n, 2n}, Ir.Entry{7n, 1n}], 2n), Ir.report([Ir.Entry{4n, 1n}, Ir.Entry{6n, 2n}, Ir.Entry{7n, 1n}], 3n)] == [[1n, 3n], [2n], Nil{}] : List<&2, List<&2, Nat>>}

law irreversible_entry_answers:
  for +q: FIr.Req
  for fits: {ir_req_fits(q) == True{} : Bool}
  {FIr.ffi(sp_ir_req(q, "")) == sp_ir_reply(q) : String}

law irreversible_entry_reads:
  for +q: FIr.Req
  for +rest: String
  for fits: {ir_req_fits(q) == True{} : Bool}
  {FIr.get_req(sp_ir_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FIr.Req>}

law irreversible_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FIr.ffi(s)) == False{} : Bool}
  exs q: FIr.Req
  {s == sp_ir_req(q, "") : String} & {ir_req_fits(q) == True{} : Bool}

law irreversible_entry_req_exact:
  for +s: String
  for +q: FIr.Req
  for +rest: String
  for +h: {FIr.get_req(s) == Wr.Got{q, rest} : Wr.Dec<FIr.Req>}
  {s == sp_ir_req(q, rest) : String} & {ir_req_fits(q) == True{} : Bool}

law irreversible_entry_req_example:
  {[FIr.get_req("3,"), FIr.get_req("01,"), FIr.get_req("")] == [Wr.Bad{}, Wr.Bad{}, Wr.Bad{}] : List<&2, Wr.Dec<FIr.Req>>}

law irreversible_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FIr.ffi(s)) == True{} : Bool}
  {FIr.ffi(s) == Wr.err("irreversible: malformed request") : String}

law irreversible_entry_example:
  {[FIr.ffi("0,2,2,3,"), FIr.ffi("1,0,4,"), FIr.ffi("1,2,4,1,4,"), FIr.ffi("2,4,4,1,6,2,1,"), FIr.ffi("1,1,4,4,"), FIr.ffi("3,"), FIr.ffi("0,0,0,")] == ["T", "0,1,", "1,1,", "1,1,", Wr.err("irreversible: malformed request"), Wr.err("irreversible: malformed request"), Wr.err("irreversible: malformed request")] : List<&2, String>}
