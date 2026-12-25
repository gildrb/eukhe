import Base
import ./wire.bend as W
import ./call_lift.bend as Cl

def get_call.keys(f: String, r: String, d: W.Dec<List<&2, String>>) -> W.Dec<Cl.Call>:
  match d:
    case W.Got{ks, s}:
      W.Got{Cl.Call{f, r, ks}, s}
    case W.Bad{}:
      W.Bad{}

def get_call.rev(f: String, d: W.Dec<String>) -> W.Dec<Cl.Call>:
  match d:
    case W.Got{r, s}:
      get_call.keys(f, r, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_call.fam(d: W.Dec<String>) -> W.Dec<Cl.Call>:
  match d:
    case W.Got{f, s}:
      get_call.rev(f, W.get_str(s))
    case W.Bad{}:
      W.Bad{}

def get_call(s: String) -> W.Dec<Cl.Call>:
  get_call.fam(W.get_str(s))

def get_req(s: String) -> W.Dec<List<&2, Cl.Call>>:
  W.get_list(~Cl.Call, ~get_call, s)

def put_arg(a: Cl.Arg, rest: String) -> String:
  match a:
    case Cl.Kept{i, k}:
      W.put_nat(0n, W.put_nat(i, W.put_str(k, rest)))
    case Cl.Added{k, j}:
      W.put_nat(1n, W.put_str(k, W.put_str(j, rest)))

def put_receipt(x: Cl.Receipt, rest: String) -> String:
  match x:
    case Cl.Renamed{a, b}:
      W.put_nat(0n, W.put_str(a, W.put_str(b, rest)))
    case Cl.Clashed{a, b}:
      W.put_nat(1n, W.put_str(a, W.put_str(b, rest)))
    case Cl.Filled{k}:
      W.put_nat(2n, W.put_str(k, rest))

def put_lift(l: Cl.Lift, rest: String) -> String:
  match l:
    case Cl.Unknown{}:
      W.put_nat(0n, rest)
    case Cl.Current{}:
      W.put_nat(1n, rest)
    case Cl.Stranded{}:
      W.put_nat(2n, rest)
    case Cl.Lifted{r, args, rs}:
      W.put_nat(3n, W.put_str(r, W.put_list(~Cl.Arg, ~put_arg, args, W.put_list(~Cl.Receipt, ~put_receipt, rs, rest))))

def put_lifts(+t: List<&2, Cl.Fam>, cs: List<&2, Cl.Call>, rest: String) -> String:
  match cs:
    case Nil{}:
      rest
    case Con{c, more}:
      put_lift(Cl.lift(t, c), put_lifts(t, more, rest))

def answer(+cs: List<&2, Cl.Call>) -> String:
  W.put_nat(List.length(&2, Cl.Call, cs), put_lifts(Cl.table(), cs, ""))

def ffi.done(cs: List<&2, Cl.Call>, end: Bool) -> String:
  match end:
    case True{}:
      answer(cs)
    case False{}:
      W.err("call_lift: malformed request")

def ffi.got(r: W.Dec<List<&2, Cl.Call>>) -> String:
  match r:
    case W.Got{cs, +s}:
      ffi.done(cs, W.end(s))
    case W.Bad{}:
      W.err("call_lift: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
