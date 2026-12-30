import Base
import ../bend/infer.bend as If
import ../bend/ffi_quirks.bend as FQ
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def qs_lay(l: If.Lay) -> Nat:
  match l:
    case If.Fam{}:
      0n
    case If.Mod{}:
      1n
    case If.Host{}:
      2n

def qs_flat(rs: List<&2, If.Rule>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case If.Rule{l, t, d, v}:
          qs_lay(l) <> t <> d <> v <> qs_flat(rest)

def spell_open(known: List<&2, Nat>, rs: List<&2, If.Rule>) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, known, Wr.put_list(~Nat, ~Wr.put_nat, qs_flat(rs), ""))

def open_fits(+known: List<&2, Nat>, +rs: List<&2, If.Rule>) -> Bool:
  +xs = qs_flat(rs)
  Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, known)), LawsBase.wire_nats_fit(known)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs)))

def spell_lookup(q: If.Query, d: Nat) -> String:
  match q:
    case If.Query{f, m, h}:
      Wr.put_list(~Nat, ~Wr.put_nat, [f, m, h, d], "")

def lookup_fits(q: If.Query, +d: Nat) -> Bool:
  match q:
    case If.Query{f, m, h}:
      LawsBase.wire_nats_fit([f, m, h, d])

def qs_lay_same(a: If.Lay, b: If.Lay) -> Bool:
  match a b:
    case If.Fam{} If.Fam{}:
      True{}
    case If.Fam{} If.Mod{}:
      False{}
    case If.Fam{} If.Host{}:
      False{}
    case If.Mod{} If.Fam{}:
      False{}
    case If.Mod{} If.Mod{}:
      True{}
    case If.Mod{} If.Host{}:
      False{}
    case If.Host{} If.Fam{}:
      False{}
    case If.Host{} If.Mod{}:
      False{}
    case If.Host{} If.Host{}:
      True{}

def qs_clash(a: If.Rule, b: If.Rule) -> Bool:
  match a b:
    case If.Rule{la, ta, da, va} If.Rule{lb, tb, db, vb}:
      Bool.and(qs_lay_same(la, lb), Bool.and(Nat.is_eq(ta, tb), Bool.and(Nat.is_eq(da, db), Bool.not(Nat.is_eq(va, vb)))))

def qs_pick(b: Bool, i: Nat, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{i}
    case False{}:
      m

def qs_partner(rs: List<&2, If.Rule>, +r: If.Rule, +i: Nat) -> Maybe<&2, Nat>:
  match rs:
    case Nil{}:
      None{}
    case s <> rest:
      qs_pick(qs_clash(r, s), i, qs_partner(rest, r, 1n+i))

def qs_mem(ds: List<&2, Nat>, +d: Nat) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case e <> rest:
      Bool.or(Nat.is_eq(e, d), qs_mem(rest, d))

def qs_dir(r: If.Rule) -> Nat:
  match r:
    case If.Rule{l, t, d, v}:
      d

def spell_verdict(known: Bool, p: Maybe<&2, Nat>, rest: String) -> String:
  match known:
    case False{}:
      Wr.put_nat(1n, rest)
    case True{}:
      match p:
        case None{}:
          Wr.put_nat(0n, rest)
        case Some{j}:
          Wr.put_nat(2n, Wr.put_nat(j, rest))

def spell_verdicts.items(rs: List<&2, If.Rule>, +known: List<&2, Nat>, +i: Nat) -> String:
  match rs:
    case Nil{}:
      ""
    case +r <> +rest:
      spell_verdict(qs_mem(known, qs_dir(r)), qs_partner(rest, r, 1n+i), spell_verdicts.items(rest, known, 1n+i))

def spell_verdicts(+known: List<&2, Nat>, +rs: List<&2, If.Rule>) -> String:
  Wr.put_nat(List.length(&2, If.Rule, rs), spell_verdicts.items(rs, known, 0n))

def qs_kept(ok: Bool, rs: List<&2, If.Rule>) -> FQ.St:
  match ok:
    case True{}:
      FQ.Book{rs}
    case False{}:
      FQ.Shut{}

def spell_ans(a: If.Ans) -> String:
  match a:
    case If.Unknown{}:
      Wr.put_nat(0n, "")
    case If.Known{v}:
      Wr.put_nat(1n, Wr.put_nat(v, ""))

def qs_rank(l: If.Lay) -> Nat:
  match l:
    case If.Fam{}:
      0n
    case If.Mod{}:
      1n
    case If.Host{}:
      2n

def qs_rule_rank(r: If.Rule) -> Nat:
  match r:
    case If.Rule{l, t, d, v}:
      qs_rank(l)

def qs_val(r: If.Rule) -> Nat:
  match r:
    case If.Rule{l, t, d, v}:
      v

def qs_target(q: If.Query, l: If.Lay) -> Nat:
  match q:
    case If.Query{f, m, h}:
      match l:
        case If.Fam{}:
          f
        case If.Mod{}:
          m
        case If.Host{}:
          h

def qs_applies(q: If.Query, r: If.Rule) -> Bool:
  match r:
    case If.Rule{l, t, d, v}:
      Nat.is_eq(t, qs_target(q, l))

def qs_first.is(same: Bool, v: Nat, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match same:
    case True{}:
      Some{v}
    case False{}:
      later

def qs_first.at(hit: Bool, +r: If.Rule, later: Maybe<&2, Nat>, +k: Nat) -> Maybe<&2, Nat>:
  match hit:
    case True{}:
      qs_first.is(Nat.is_eq(qs_rule_rank(r), k), qs_val(r), later)
    case False{}:
      later

def qs_first(rs: List<&2, If.Rule>, +q: If.Query, +d: Nat, +k: Nat) -> Maybe<&2, Nat>:
  match rs:
    case Nil{}:
      None{}
    case +r <> rest:
      qs_first.at(Bool.and(qs_applies(q, r), Nat.is_eq(qs_dir(r), d)), r, qs_first(rest, q, d, k), k)

def qs_or(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match a:
    case None{}:
      b
    case Some{v}:
      Some{v}

def qs_answer(m: Maybe<&2, Nat>) -> If.Ans:
  match m:
    case None{}:
      If.Unknown{}
    case Some{v}:
      If.Known{v}

def qs_lookup(+rs: List<&2, If.Rule>, +q: If.Query, +d: Nat) -> If.Ans:
  qs_answer(qs_or(qs_first(rs, q, d, 2n), qs_or(qs_first(rs, q, d, 1n), qs_first(rs, q, d, 0n))))

def qs_heard(m: Maybe<&2, If.Verdict>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{v}:
      match v:
        case If.Fine{}:
          True{}
        case If.Unheard{}:
          False{}
        case If.ClashAt{j}:
          True{}

def qs_clash_at(r: If.Rule, m: Maybe<&2, If.Rule>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      qs_clash(r, s)

def qs_faults(vs: List<&2, If.Verdict>) -> Nat:
  match vs:
    case Nil{}:
      0n
    case v <> rest:
      match v:
        case If.Fine{}:
          qs_faults(rest)
        case If.Unheard{}:
          1n+qs_faults(rest)
        case If.ClashAt{j}:
          1n+qs_faults(rest)

def qs_says_compiles(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Char.is_eq(c, 'T')

def qs_feed(ins: List<&2, String>, r: FQ.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> qs_feed(t, FQ.step(st, i))

law quirks_open_answers:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for fits: {open_fits(known, rs) == True{} : Bool}
  {FQ.open(spell_open(known, rs)) == (qs_kept(If.compiles(known, rs), rs), Wr.put_bool(If.compiles(known, rs), spell_verdicts(known, rs))) : FQ.St & String}

law quirks_faults_iff_rejected:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  {Nat.is_eq(qs_faults(If.verdicts(known, rs)), 0n) == If.compiles(known, rs) : Bool}

law quirks_verdicts_count:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  {List.length(&2, If.Verdict, If.verdicts(known, rs)) == List.length(&2, If.Rule, rs) : Nat}

law quirks_verdict_heard:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for +i: Nat
  for +r: If.Rule
  for at: {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>}
  {qs_heard(List.get(&2, If.Verdict, If.verdicts(known, rs), i)) == qs_mem(known, qs_dir(r)) : Bool}

law quirks_verdict_fine:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for +i: Nat
  for +j: Nat
  for +r: If.Rule
  for +s: If.Rule
  for at: {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>}
  for fine: {List.get(&2, If.Verdict, If.verdicts(known, rs), i) == Some{If.Fine{}} : Maybe<&2, If.Verdict>}
  for later: {List.get(&2, If.Rule, rs, j) == Some{s} : Maybe<&2, If.Rule>}
  for after: {Nat.is_lt(i, j) == True{} : Bool}
  {qs_clash(r, s) == False{} : Bool}

law quirks_verdict_clash:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for +i: Nat
  for +j: Nat
  for +r: If.Rule
  for at: {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>}
  for clash: {List.get(&2, If.Verdict, If.verdicts(known, rs), i) == Some{If.ClashAt{j}} : Maybe<&2, If.Verdict>}
  {Nat.is_lt(i, j) == True{} : Bool} & {qs_clash_at(r, List.get(&2, If.Rule, rs, j)) == True{} : Bool}

law quirks_verdict_first:
  for +known: List<&2, Nat>
  for +rs: List<&2, If.Rule>
  for +i: Nat
  for +j: Nat
  for +k: Nat
  for +r: If.Rule
  for +s: If.Rule
  for at: {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>}
  for clash: {List.get(&2, If.Verdict, If.verdicts(known, rs), i) == Some{If.ClashAt{j}} : Maybe<&2, If.Verdict>}
  for mid: {List.get(&2, If.Rule, rs, k) == Some{s} : Maybe<&2, If.Rule>}
  for after: {Nat.is_lt(i, k) == True{} : Bool}
  for before: {Nat.is_lt(k, j) == True{} : Bool}
  {qs_clash(r, s) == False{} : Bool}

law quirks_open_reads:
  for +s: String
  for ok: {LawsBase.wire_opens_err(Pair.snd(FQ.St, String, FQ.open(s))) == False{} : Bool}
  exs known: List<&2, Nat>
  exs rs: List<&2, If.Rule>
  {s == spell_open(known, rs) : String} & {open_fits(known, rs) == True{} : Bool}

law quirks_open_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(Pair.snd(FQ.St, String, FQ.open(s))) == True{} : Bool}
  {FQ.open(s) == (FQ.Shut{}, SCon{'E', SCon{' ', "quirks: malformed rulebook"}}) : FQ.St & String}

law quirks_lookup_reads:
  for +rs: List<&2, If.Rule>
  for +s: String
  for ok: {LawsBase.wire_opens_err(Pair.snd(FQ.St, String, FQ.step(FQ.Book{rs}, s))) == False{} : Bool}
  exs q: If.Query
  exs d: Nat
  {s == spell_lookup(q, d) : String} & {lookup_fits(q, d) == True{} : Bool}

law quirks_lookup_refuses:
  for +rs: List<&2, If.Rule>
  for +s: String
  for bad: {LawsBase.wire_opens_err(Pair.snd(FQ.St, String, FQ.step(FQ.Book{rs}, s))) == True{} : Bool}
  {FQ.step(FQ.Book{rs}, s) == (FQ.Book{rs}, SCon{'E', SCon{' ', "quirks: malformed lookup"}}) : FQ.St & String}

law quirks_rejected_run:
  for +s: String
  for +ins: List<&2, String>
  for no: {qs_says_compiles(Pair.snd(FQ.St, String, FQ.open(s))) == False{} : Bool}
  {qs_feed(ins, FQ.open(s)) == Pair.snd(FQ.St, String, FQ.open(s)) <> List.replicate(String, List.length(&2, String, ins), SCon{'E', SCon{' ', "quirks: no rulebook"}}) : List<&2, String>}

law quirks_lookup_answers:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for fits: {lookup_fits(q, d) == True{} : Bool}
  {FQ.step(FQ.Book{rs}, spell_lookup(q, d)) == (FQ.Book{rs}, spell_ans(If.lookup(rs, q, d))) : FQ.St & String}

law quirks_lookup_exact:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  {If.lookup(rs, q, d) == qs_lookup(rs, q, d) : If.Ans}

law quirks_any_at_found:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for +k: Nat
  for +i: Nat
  for +r: If.Rule
  for at: {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>}
  for hit: {qs_applies(q, r) == True{} : Bool}
  for dir: {Nat.is_eq(qs_dir(r), d) == True{} : Bool}
  for high: {Nat.is_le(k, qs_rule_rank(r)) == True{} : Bool}
  {If.any_at(rs, q, d, k) == True{} : Bool}

law quirks_any_at_witness:
  for +rs: List<&2, If.Rule>
  for +q: If.Query
  for +d: Nat
  for +k: Nat
  for yes: {If.any_at(rs, q, d, k) == True{} : Bool}
  exs i: Nat
  exs r: If.Rule
  {List.get(&2, If.Rule, rs, i) == Some{r} : Maybe<&2, If.Rule>} & ({qs_applies(q, r) == True{} : Bool} & ({Nat.is_eq(qs_dir(r), d) == True{} : Bool} & {Nat.is_le(k, qs_rule_rank(r)) == True{} : Bool}))

law quirks_open_example:
  {FQ.open("2,0,1,8,0,1,0,5,1,2,0,7,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}]}, "T2,0,0,") : FQ.St & String} & {FQ.open("1,0,12,1,2,0,7,1,2,0,8,2,3,4,1,") == (FQ.Shut{}, "F3,2,1,0,1,") : FQ.St & String}

law quirks_lookup_example:
  {FQ.step(FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}]}, "4,1,2,0,0,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}]}, "1,7,") : FQ.St & String} & {FQ.step(FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}]}, "4,1,9,0,0,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}]}, "1,5,") : FQ.St & String} & {FQ.step(FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}]}, "4,1,9,0,1,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}]}, "0,") : FQ.St & String}

law quirks_malformed_example:
  {FQ.open("1,0,4,3,1,0,5,") == (FQ.Shut{}, SCon{'E', SCon{' ', "quirks: malformed rulebook"}}) : FQ.St & String} & ({FQ.open("1,0,3,0,1,0,") == (FQ.Shut{}, SCon{'E', SCon{' ', "quirks: malformed rulebook"}}) : FQ.St & String} & ({FQ.open("1,0,0,x") == (FQ.Shut{}, SCon{'E', SCon{' ', "quirks: malformed rulebook"}}) : FQ.St & String} & {FQ.step(FQ.Book{[]}, "3,1,2,0,") == (FQ.Book{[]}, SCon{'E', SCon{' ', "quirks: malformed lookup"}}) : FQ.St & String}))

law quirks_premises_example:
  {open_fits([0n], [If.Rule{If.Host{}, 1n, 0n, 5n}]) == True{} : Bool} & {lookup_fits(If.Query{1n, 2n, 3n}, 0n) == True{} : Bool} & {If.verdicts([0n], [If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}, If.Rule{If.Mod{}, 2n, 0n, 8n}]) == [If.Fine{}, If.ClashAt{2n}, If.Fine{}] : List<&2, If.Verdict>} & {qs_says_compiles(Pair.snd(FQ.St, String, FQ.open("1,0,4,3,1,0,5,"))) == False{} : Bool} & {If.any_at([If.Rule{If.Fam{}, 1n, 0n, 5n}], If.Query{1n, 2n, 3n}, 0n, 0n) == True{} : Bool}

law quirks_host_wins_example:
  {FQ.step(FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}, If.Rule{If.Host{}, 3n, 0n, 9n}]}, "4,1,2,3,0,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}, If.Rule{If.Host{}, 3n, 0n, 9n}]}, "1,9,") : FQ.St & String} & {FQ.open("1,0,12,0,1,0,5,1,2,0,7,2,3,0,9,") == (FQ.Book{[If.Rule{If.Fam{}, 1n, 0n, 5n}, If.Rule{If.Mod{}, 2n, 0n, 7n}, If.Rule{If.Host{}, 3n, 0n, 9n}]}, "T3,0,0,0,") : FQ.St & String}

def qs_known(a: If.Ans) -> Bool:
  match a:
    case If.Known{v}:
      True{}
    case If.Unknown{}:
      False{}

law quirks_known_exact:
  for a: If.Ans
  {If.is_known(a) == qs_known(a) : Bool}
