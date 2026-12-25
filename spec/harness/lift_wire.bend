import Base
import ../../bend/call_lift.bend as Cl
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase

def w_call(c: Cl.Call, rest: String) -> String:
  match c:
    case Cl.Call{f, r, ks}:
      Wr.put_str(f, Wr.put_str(r, Wr.put_list(~String, ~Wr.put_str, ks, rest)))

def w_calls(cs: List<&2, Cl.Call>, rest: String) -> String:
  match cs:
    case Nil{}:
      rest
    case Con{c, more}:
      w_call(c, w_calls(more, rest))

def w_req(+cs: List<&2, Cl.Call>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cl.Call, cs), w_calls(cs, rest))

def fit_call(c: Cl.Call) -> Bool:
  match c:
    case Cl.Call{+f, +r, +ks}:
      Bool.and(LawsBase.wire_fits(String.length(f)), Bool.and(LawsBase.wire_fits(String.length(r)), LawsBase.wire_strs_fit(ks)))

def fit_calls(cs: List<&2, Cl.Call>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case Con{+c, more}:
      Bool.and(fit_call(c), fit_calls(more))

def fit_req(+cs: List<&2, Cl.Call>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cl.Call, cs)), fit_calls(cs))

def w_arg(a: Cl.Arg, rest: String) -> String:
  match a:
    case Cl.Kept{i, k}:
      Wr.put_nat(0n, Wr.put_nat(i, Wr.put_str(k, rest)))
    case Cl.Added{k, j}:
      Wr.put_nat(1n, Wr.put_str(k, Wr.put_str(j, rest)))

def w_args.items(a: List<&2, Cl.Arg>, rest: String) -> String:
  match a:
    case Nil{}:
      rest
    case Con{x, more}:
      w_arg(x, w_args.items(more, rest))

def w_args(+a: List<&2, Cl.Arg>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cl.Arg, a), w_args.items(a, rest))

def w_receipt(x: Cl.Receipt, rest: String) -> String:
  match x:
    case Cl.Renamed{a, b}:
      Wr.put_nat(0n, Wr.put_str(a, Wr.put_str(b, rest)))
    case Cl.Clashed{a, b}:
      Wr.put_nat(1n, Wr.put_str(a, Wr.put_str(b, rest)))
    case Cl.Filled{k}:
      Wr.put_nat(2n, Wr.put_str(k, rest))

def w_receipts.items(rs: List<&2, Cl.Receipt>, rest: String) -> String:
  match rs:
    case Nil{}:
      rest
    case Con{x, more}:
      w_receipt(x, w_receipts.items(more, rest))

def w_receipts(+rs: List<&2, Cl.Receipt>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cl.Receipt, rs), w_receipts.items(rs, rest))

def w_lift(l: Cl.Lift, rest: String) -> String:
  match l:
    case Cl.Unknown{}:
      Wr.put_nat(0n, rest)
    case Cl.Current{}:
      Wr.put_nat(1n, rest)
    case Cl.Stranded{}:
      Wr.put_nat(2n, rest)
    case Cl.Lifted{r, a, rs}:
      Wr.put_nat(3n, Wr.put_str(r, w_args(a, w_receipts(rs, rest))))

def w_lifts(cs: List<&2, Cl.Call>, rest: String) -> String:
  match cs:
    case Nil{}:
      rest
    case Con{c, more}:
      w_lift(Cl.lift(Cl.table(), c), w_lifts(more, rest))

def w_reply(+cs: List<&2, Cl.Call>) -> String:
  Wr.put_nat(List.length(&2, Cl.Call, cs), w_lifts(cs, ""))
