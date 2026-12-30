import Base
import ../bend/call_lift.bend as Cl
import ../bend/ffi_call_lift.bend as FCl
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/harness/lift_wire.bend as SpW
import ../spec/harness/lift.bend as Sp

def names_lack(t: List<&2, Cl.Fam>, +f: String) -> Bool:
  match t:
    case Nil{}:
      True{}
    case Con{x, rest}:
      match x:
        case Cl.Fam{+n, c, s}:
          Bool.and(Bool.not(String.eq(n, f)), names_lack(rest, f))

def names_distinct(t: List<&2, Cl.Fam>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case Con{x, +rest}:
      match x:
        case Cl.Fam{+n, c, s}:
          Bool.and(names_lack(rest, n), names_distinct(rest))

def leaves_none(ss: List<&2, Cl.Step>, +x: String) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case Con{s, rest}:
      match s:
        case Cl.Step{+a, b, o}:
          Bool.and(Bool.not(String.eq(a, x)), leaves_none(rest, x))

def goes_to(m: Maybe<&2, Cl.Step>, +y: String) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      match s:
        case Cl.Step{a, +b, o}:
          String.eq(b, y)

def chain_ok.after(at: Bool, more: List<&2, String>, ih: Bool) -> Bool:
  match at:
    case True{}:
      match more:
        case Nil{}:
          True{}
        case Con{z, rest}:
          False{}
    case False{}:
      ih

def chain_ok(ys: List<&2, String>, +ss: List<&2, Cl.Step>, +x: String, +cur: String) -> Bool:
  match ys:
    case Nil{}:
      False{}
    case Con{+y, +more}:
      Bool.and(goes_to(Cl.step_of(ss, x), y), chain_ok.after(String.eq(y, cur), more, chain_ok(more, ss, y, cur)))

def at_most(ys: List<&2, String>, n: Nat) -> Bool:
  match ys:
    case Nil{}:
      True{}
    case Con{y, more}:
      match n:
        case 0n:
          False{}
        case 1n+m:
          at_most(more, m)

def ops_at(m: Maybe<&2, Cl.Step>) -> List<&2, Cl.Op>:
  match m:
    case None{}:
      Nil{}
    case Some{s}:
      match s:
        case Cl.Step{a, b, o}:
          o

def chain_ops(ys: List<&2, String>, +ss: List<&2, Cl.Step>, +x: String) -> List<&2, Cl.Op>:
  match ys:
    case Nil{}:
      Nil{}
    case Con{+y, more}:
      List.append(&2, Cl.Op, ops_at(Cl.step_of(ss, x)), chain_ops(more, ss, y))

def stored(ks: List<&2, String>, +i: Nat) -> List<&2, Cl.Arg>:
  match ks:
    case Nil{}:
      Nil{}
    case Con{k, rest}:
      Cl.Kept{i, k} <> stored(rest, 1n+i)

def lifted_as(cur: String, st: Cl.St) -> Cl.Lift:
  match st:
    case Cl.St{a, rs}:
      Cl.Lifted{cur, a, rs}

def key_of(a: Cl.Arg) -> String:
  match a:
    case Cl.Kept{i, k}:
      k
    case Cl.Added{k, j}:
      k

def keys_of(a: List<&2, Cl.Arg>) -> List<&2, String>:
  match a:
    case Nil{}:
      Nil{}
    case Con{x, rest}:
      key_of(x) <> keys_of(rest)

def lacks(ks: List<&2, String>, +k: String) -> Bool:
  match ks:
    case Nil{}:
      True{}
    case Con{+x, rest}:
      Bool.and(Bool.not(String.eq(x, k)), lacks(rest, k))

def renamed(a: Cl.Arg, k: String) -> Cl.Arg:
  match a:
    case Cl.Kept{i, o}:
      Cl.Kept{i, k}
    case Cl.Added{o, j}:
      Cl.Added{k, j}

def applied.l(f: String, r: String, ks: List<&2, String>, l: Cl.Lift) -> Cl.Call:
  match l:
    case Cl.Unknown{}:
      Cl.Call{f, r, ks}
    case Cl.Current{}:
      Cl.Call{f, r, ks}
    case Cl.Stranded{}:
      Cl.Call{f, r, ks}
    case Cl.Lifted{rev, a, rs}:
      Cl.Call{f, rev, keys_of(a)}

def applied(c: Cl.Call, l: Cl.Lift) -> Cl.Call:
  match c:
    case Cl.Call{f, r, ks}:
      applied.l(f, r, ks, l)

def settled(l: Cl.Lift) -> Cl.Lift:
  match l:
    case Cl.Unknown{}:
      Cl.Unknown{}
    case Cl.Current{}:
      Cl.Current{}
    case Cl.Stranded{}:
      Cl.Stranded{}
    case Cl.Lifted{rev, a, rs}:
      Cl.Current{}

def kept_indices(a: List<&2, Cl.Arg>) -> List<&2, Nat>:
  match a:
    case Nil{}:
      Nil{}
    case Con{x, rest}:
      match x:
        case Cl.Kept{i, k}:
          i <> kept_indices(rest)
        case Cl.Added{k, j}:
          kept_indices(rest)

def upto(ks: List<&2, String>, +i: Nat) -> List<&2, Nat>:
  match ks:
    case Nil{}:
      Nil{}
    case Con{k, rest}:
      i <> upto(rest, 1n+i)

def kept_of(ks: List<&2, String>, l: Cl.Lift) -> List<&2, Nat>:
  match l:
    case Cl.Unknown{}:
      upto(ks, 0n)
    case Cl.Current{}:
      upto(ks, 0n)
    case Cl.Stranded{}:
      upto(ks, 0n)
    case Cl.Lifted{rev, a, rs}:
      kept_indices(a)

def added_count(a: List<&2, Cl.Arg>) -> Nat:
  match a:
    case Nil{}:
      0n
    case Con{x, rest}:
      match x:
        case Cl.Kept{i, k}:
          added_count(rest)
        case Cl.Added{k, j}:
          1n+added_count(rest)

def filled_count(rs: List<&2, Cl.Receipt>) -> Nat:
  match rs:
    case Nil{}:
      0n
    case Con{x, rest}:
      match x:
        case Cl.Renamed{a, b}:
          filled_count(rest)
        case Cl.Clashed{a, b}:
          filled_count(rest)
        case Cl.Filled{k}:
          1n+filled_count(rest)

def added_of(l: Cl.Lift) -> Nat:
  match l:
    case Cl.Unknown{}:
      0n
    case Cl.Current{}:
      0n
    case Cl.Stranded{}:
      0n
    case Cl.Lifted{rev, a, rs}:
      added_count(a)

def filled_of(l: Cl.Lift) -> Nat:
  match l:
    case Cl.Unknown{}:
      0n
    case Cl.Current{}:
      0n
    case Cl.Stranded{}:
      0n
    case Cl.Lifted{rev, a, rs}:
      filled_count(rs)

law call_lift_first_step:
  for +pre: List<&2, Cl.Step>
  for post: List<&2, Cl.Step>
  for +x: String
  for +b: String
  for +o: List<&2, Cl.Op>
  for before: {leaves_none(pre, x) == True{} : Bool}
  {Cl.step_of(List.append(&2, Cl.Step, pre, Cl.Step{x, b, o} <> post), x) == Some{Cl.Step{x, b, o}} : Maybe<&2, Cl.Step>}

law call_lift_reaches_current:
  for +pre: List<&2, Cl.Fam>
  for post: List<&2, Cl.Fam>
  for +f: String
  for +cur: String
  for +ss: List<&2, Cl.Step>
  for +r: String
  for +ks: List<&2, String>
  for +ys: List<&2, String>
  for first: {names_lack(pre, f) == True{} : Bool}
  for old: {String.eq(r, cur) == False{} : Bool}
  for chain: {chain_ok(ys, ss, r, cur) == True{} : Bool}
  for short: {at_most(ys, List.length(&2, Cl.Step, ss)) == True{} : Bool}
  {Cl.lift(List.append(&2, Cl.Fam, pre, Cl.Fam{f, cur, ss} <> post), Cl.Call{f, r, ks}) == lifted_as(cur, Cl.apply_ops(chain_ops(ys, ss, r), Cl.St{stored(ks, 0n), []})) : Cl.Lift}

law call_lift_stranded:
  for +pre: List<&2, Cl.Fam>
  for post: List<&2, Cl.Fam>
  for +f: String
  for +cur: String
  for +ss: List<&2, Cl.Step>
  for +r: String
  for ks: List<&2, String>
  for first: {names_lack(pre, f) == True{} : Bool}
  for old: {String.eq(r, cur) == False{} : Bool}
  for none: {leaves_none(ss, r) == True{} : Bool}
  {Cl.lift(List.append(&2, Cl.Fam, pre, Cl.Fam{f, cur, ss} <> post), Cl.Call{f, r, ks}) == Cl.Stranded{} : Cl.Lift}

law call_lift_current_is_identity:
  for +pre: List<&2, Cl.Fam>
  for post: List<&2, Cl.Fam>
  for +f: String
  for +r: String
  for ss: List<&2, Cl.Step>
  for ks: List<&2, String>
  for first: {names_lack(pre, f) == True{} : Bool}
  {Cl.lift(List.append(&2, Cl.Fam, pre, Cl.Fam{f, r, ss} <> post), Cl.Call{f, r, ks}) == Cl.Current{} : Cl.Lift}

law call_lift_unknown_family_untouched:
  for +t: List<&2, Cl.Fam>
  for +f: String
  for r: String
  for ks: List<&2, String>
  for no: {names_lack(t, f) == True{} : Bool}
  {Cl.lift(t, Cl.Call{f, r, ks}) == Cl.Unknown{} : Cl.Lift}

law call_lift_rename_moves:
  for +pre: List<&2, Cl.Arg>
  for +x: Cl.Arg
  for +post: List<&2, Cl.Arg>
  for +from: String
  for +to: String
  for +rs: List<&2, Cl.Receipt>
  for named: {key_of(x) == from : String}
  for before: {lacks(keys_of(pre), from) == True{} : Bool}
  for free: {lacks(keys_of(List.append(&2, Cl.Arg, pre, x <> post)), to) == True{} : Bool}
  {Cl.apply_op(Cl.Rename{from, to}, Cl.St{List.append(&2, Cl.Arg, pre, x <> post), rs}) == Cl.St{List.append(&2, Cl.Arg, pre, renamed(x, to) <> post), List.append(&2, Cl.Receipt, rs, [Cl.Renamed{from, to}])} : Cl.St}

law call_lift_rename_clashes:
  for +args: List<&2, Cl.Arg>
  for +from: String
  for +to: String
  for +rs: List<&2, Cl.Receipt>
  for present: {lacks(keys_of(args), from) == False{} : Bool}
  for taken: {lacks(keys_of(args), to) == False{} : Bool}
  {Cl.apply_op(Cl.Rename{from, to}, Cl.St{args, rs}) == Cl.St{args, List.append(&2, Cl.Receipt, rs, [Cl.Clashed{from, to}])} : Cl.St}

law call_lift_rename_absent:
  for +args: List<&2, Cl.Arg>
  for +from: String
  for +to: String
  for +rs: List<&2, Cl.Receipt>
  for absent: {lacks(keys_of(args), from) == True{} : Bool}
  {Cl.apply_op(Cl.Rename{from, to}, Cl.St{args, rs}) == Cl.St{args, rs} : Cl.St}

law call_lift_fill_adds:
  for +args: List<&2, Cl.Arg>
  for +key: String
  for +json: String
  for +rs: List<&2, Cl.Receipt>
  for absent: {lacks(keys_of(args), key) == True{} : Bool}
  {Cl.apply_op(Cl.Fill{key, json}, Cl.St{args, rs}) == Cl.St{List.append(&2, Cl.Arg, args, [Cl.Added{key, json}]), List.append(&2, Cl.Receipt, rs, [Cl.Filled{key}])} : Cl.St}

law call_lift_fill_present:
  for +args: List<&2, Cl.Arg>
  for +key: String
  for json: String
  for +rs: List<&2, Cl.Receipt>
  for present: {lacks(keys_of(args), key) == False{} : Bool}
  {Cl.apply_op(Cl.Fill{key, json}, Cl.St{args, rs}) == Cl.St{args, rs} : Cl.St}

law call_lift_ops_in_order:
  for +os1: List<&2, Cl.Op>
  for +os2: List<&2, Cl.Op>
  for +o: Cl.Op
  for +st: Cl.St
  {Cl.apply_ops([], st) == st : Cl.St} & {Cl.apply_ops([o], st) == Cl.apply_op(o, st) : Cl.St} & {Cl.apply_ops(List.append(&2, Cl.Op, os1, os2), st) == Cl.apply_ops(os2, Cl.apply_ops(os1, st)) : Cl.St}

law call_lift_idempotent:
  for +t: List<&2, Cl.Fam>
  for +c: Cl.Call
  {Cl.lift(t, applied(c, Cl.lift(t, c))) == settled(Cl.lift(t, c)) : Cl.Lift}

law call_lift_preserves_unmapped:
  for +t: List<&2, Cl.Fam>
  for +f: String
  for +r: String
  for +ks: List<&2, String>
  {kept_of(ks, Cl.lift(t, Cl.Call{f, r, ks})) == upto(ks, 0n) : List<&2, Nat>} & {added_of(Cl.lift(t, Cl.Call{f, r, ks})) == filled_of(Cl.lift(t, Cl.Call{f, r, ks})) : Nat}

def rust_stamps() -> List<&2, Cl.Call>:
  [Cl.Call{"bash", "1", []}, Cl.Call{"read", "1", []}, Cl.Call{"write", "1", []}, Cl.Call{"edit", "hl.1", []}, Cl.Call{"grep", "1", []}, Cl.Call{"glob", "1", []}, Cl.Call{"python", "1", []}, Cl.Call{"dyn", "1", []}, Cl.Call{"zoom", "2", []}, Cl.Call{"date", "1", []}, Cl.Call{"remote", "1", []}]

def is_current(l: Cl.Lift) -> Bool:
  match l:
    case Cl.Unknown{}:
      False{}
    case Cl.Current{}:
      True{}
    case Cl.Stranded{}:
      False{}
    case Cl.Lifted{rev, a, rs}:
      False{}

def all_current(+t: List<&2, Cl.Fam>, cs: List<&2, Cl.Call>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case Con{c, rest}:
      Bool.and(is_current(Cl.lift(t, c)), all_current(t, rest))

def lifted_at(l: Cl.Lift, +c: String) -> Bool:
  match l:
    case Cl.Unknown{}:
      False{}
    case Cl.Current{}:
      False{}
    case Cl.Stranded{}:
      False{}
    case Cl.Lifted{rev, a, rs}:
      String.eq(rev, c)

def steps_arrive.fam(+t: List<&2, Cl.Fam>, +n: String, +c: String, ss: List<&2, Cl.Step>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case Con{s, rest}:
      match s:
        case Cl.Step{+a, b, o}:
          Bool.and(Bool.and(Bool.not(String.eq(a, c)), lifted_at(Cl.lift(t, Cl.Call{n, a, []}), c)), steps_arrive.fam(t, n, c, rest))

def steps_arrive(+t: List<&2, Cl.Fam>, fs: List<&2, Cl.Fam>) -> Bool:
  match fs:
    case Nil{}:
      True{}
    case Con{x, rest}:
      match x:
        case Cl.Fam{+n, +c, ss}:
          Bool.and(steps_arrive.fam(t, n, c, ss), steps_arrive(t, rest))

law call_lift_table_families:
  {all_current(Cl.table(), rust_stamps()) == True{} : Bool} & {names_distinct(Cl.table()) == True{} : Bool} & {List.length(&2, Cl.Fam, Cl.table()) == List.length(&2, Cl.Call, rust_stamps()) : Nat}

law call_lift_table_steps_arrive:
  {steps_arrive(Cl.table(), Cl.table()) == True{} : Bool}

law call_lift_table_example:
  {[Cl.lift(Cl.table(), Cl.Call{"zoom", "1", ["i", "id", "n"]}), Cl.lift(Cl.table(), Cl.Call{"zoom", "2", ["i", "id"]}), Cl.lift(Cl.table(), Cl.Call{"edit", "hl.1", ["i", "input"]}), Cl.lift(Cl.table(), Cl.Call{"mcp", "1", ["q"]}), Cl.lift(Cl.table(), Cl.Call{"zoom", "0", []})] == [Cl.Lifted{"2", [Cl.Kept{0n, "i"}, Cl.Kept{1n, "id"}, Cl.Kept{2n, "n"}], []}, Cl.Current{}, Cl.Current{}, Cl.Unknown{}, Cl.Stranded{}] : List<&2, Cl.Lift>}

law call_lift_ops_example:
  {[Cl.lift([Cl.Fam{"t", "3", [Cl.Step{"1", "2", [Cl.Rename{"file", "path"}, Cl.Fill{"limit", "10"}]}, Cl.Step{"2", "3", [Cl.Rename{"a", "path"}]}]}], Cl.Call{"t", "1", ["a", "file", "x"]}), Cl.lift([Cl.Fam{"t", "3", [Cl.Step{"1", "2", [Cl.Rename{"file", "path"}, Cl.Fill{"limit", "10"}]}, Cl.Step{"2", "3", [Cl.Rename{"a", "path"}]}]}], Cl.Call{"t", "2", ["path", "limit"]}), Cl.lift([Cl.Fam{"c", "3", [Cl.Step{"1", "2", []}, Cl.Step{"2", "1", []}]}], Cl.Call{"c", "1", []})] == [Cl.Lifted{"3", [Cl.Kept{0n, "a"}, Cl.Kept{1n, "path"}, Cl.Kept{2n, "x"}, Cl.Added{"limit", "10"}], [Cl.Renamed{"file", "path"}, Cl.Filled{"limit"}, Cl.Clashed{"a", "path"}]}, Cl.Lifted{"3", [Cl.Kept{0n, "path"}, Cl.Kept{1n, "limit"}], []}, Cl.Stranded{}] : List<&2, Cl.Lift>}

law call_lift_entry_answers:
  for +cs: List<&2, Cl.Call>
  for fit: {SpW.fit_req(cs) == True{} : Bool}
  {FCl.ffi(SpW.w_req(cs, "")) == SpW.w_reply(cs) : String}

law call_lift_entry_reads:
  for +cs: List<&2, Cl.Call>
  for +rest: String
  for fit: {SpW.fit_req(cs) == True{} : Bool}
  {FCl.get_req(SpW.w_req(cs, rest)) == Wr.Got{cs, rest} : Wr.Dec<List<&2, Cl.Call>>}

law call_lift_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCl.ffi(s)) == False{} : Bool}
  exs cs: List<&2, Cl.Call>
  {s == SpW.w_req(cs, "") : String} & {SpW.fit_req(cs) == True{} : Bool}

law call_lift_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FCl.ffi(s)) == True{} : Bool}
  {FCl.ffi(s) == Wr.err("call_lift: malformed request") : String}

law call_lift_entry_example:
  {[FCl.ffi("2,4,zoom1,13,1,i2,id1,n4,bash1,11,1,i"), FCl.ffi("0,"), FCl.ffi("1,4,zoom1,00,"), FCl.ffi("1,3,mcp1,10,"), FCl.ffi("1,4,zoom1,20,x"), FCl.ffi("9")] == ["2,3,1,23,0,0,1,i0,1,2,id0,2,1,n0,1,", "0,", "1,2,", "1,0,", Wr.err("call_lift: malformed request"), Wr.err("call_lift: malformed request")] : List<&2, String>}

law call_lift_entry_short_example:
  {[FCl.ffi("2,4,zoom1,10,"), FCl.ffi("3,4,zoom1,13,1,i2,id1,n4,bash1,11,1,i")] == [Wr.err("call_lift: malformed request"), Wr.err("call_lift: malformed request")] : List<&2, String>}

law call_lift_refines_spec:
  for +t: List<&2, Cl.Fam>
  for +c: Cl.Call
  {Cl.lift(t, c) == Sp.lift_spec(t, c) : Cl.Lift}

def cl_shipped_table() -> List<&2, Cl.Fam>:
  [Cl.Fam{"bash", "1", []}, Cl.Fam{"read", "1", []}, Cl.Fam{"write", "1", []}, Cl.Fam{"edit", "hl.1", []}, Cl.Fam{"grep", "1", []}, Cl.Fam{"glob", "1", []}, Cl.Fam{"python", "1", []}, Cl.Fam{"dyn", "1", []}, Cl.Fam{"zoom", "2", [Cl.Step{"1", "2", []}]}, Cl.Fam{"date", "1", []}, Cl.Fam{"remote", "1", []}]

law call_lift_table_exact:
  {Cl.table() == cl_shipped_table() : List<&2, Cl.Fam>}
