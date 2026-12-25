import Base
import ../bend/ffi_replace.bend as FRp
import ../bend/replace.bend as Rp
import ../bend/semver.bend as Sv
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law replacement_terminates:
  for +bs: List<&2, Rp.Build>
  for +ss: List<&2, Rp.Start>
  for cover: {Rp.covers(bs, ss) == True{} : Bool}
  {Nat.is_le(Rp.replaced(ss), Nat.sub(List.length(&2, Rp.Build, bs), 1n)) == True{} : Bool}

def rp_nats_same(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs ys:
    case Nil{} Nil{}:
      True{}
    case Nil{} y <> yr:
      False{}
    case x <> xr Nil{}:
      False{}
    case +x <> xr +y <> yr:
      Bool.and(Nat.is_eq(x, y), rp_nats_same(xr, yr))

def rp_build_same(a: Rp.Build, b: Rp.Build) -> Bool:
  match a b:
    case Rp.Build{ra, ia} Rp.Build{rb, ib}:
      Bool.and(String.eq(ia, ib), rp_nats_same(ra, rb))

def rp_built(bs: List<&2, Rp.Build>, +b: Rp.Build) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case e <> t:
      Bool.or(rp_build_same(e, b), rp_built(t, b))

def rp_all_built(+bs: List<&2, Rp.Build>, ss: List<&2, Rp.Start>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case s <> rest:
      match s:
        case Rp.Start{c, k}:
          Bool.and(rp_built(bs, c), rp_all_built(bs, rest))

law replacement_terminates_any:
  for +bs: List<&2, Rp.Build>
  for +ss: List<&2, Rp.Start>
  for cover: {rp_all_built(bs, ss) == True{} : Bool}
  {Nat.is_le(Rp.replaced(ss), Nat.sub(List.length(&2, Rp.Build, bs), 1n)) == True{} : Bool}

law replacement_terminates_example:
  {rp_all_built([Rp.Build{[1n, 0n, 1n, 0n], "o"}, Rp.Build{[1n, 0n, 1n, 1n], "n"}], [Rp.Start{Rp.Build{[1n, 0n, 1n, 0n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[1n, 0n, 1n, 1n], "n"}, Rp.Interactive{}}]) == True{} : Bool} & {Rp.replaced([Rp.Start{Rp.Build{[1n, 0n, 1n, 0n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[1n, 0n, 1n, 1n], "n"}, Rp.Interactive{}}]) == 1n : Nat} & {Nat.sub(List.length(&2, Rp.Build, [Rp.Build{[1n, 0n, 1n, 0n], "o"}, Rp.Build{[1n, 0n, 1n, 1n], "n"}]), 1n) == 1n : Nat}

law background_never_replaces:
  for +c: Rp.Build
  for +d: Rp.Build
  {Rp.after(Rp.Start{c, Rp.Background{}}, Some{d}) == d : Rp.Build}

def rank_spec.core.at(dash: Bool, c: Char, rest: String) -> String:
  match dash:
    case True{}:
      SNil{}
    case False{}:
      SCon{c, rest}

def rank_spec.core(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, r}:
      rank_spec.core.at(Char.is_eq(c, '-'), c, rank_spec.core(r))

def rank_spec.tier.at(dash: Bool, rest: Nat) -> Nat:
  match dash:
    case True{}:
      0n
    case False{}:
      rest

def rank_spec.tier(s: String) -> Nat:
  match s:
    case SNil{}:
      1n
    case SCon{c, r}:
      rank_spec.tier.at(Char.is_eq(c, '-'), rank_spec.tier(r))

def rank_spec.keep(ok: Bool, a: Nat, b: Nat, t: Nat, c: Nat) -> List<&2, Nat>:
  match ok:
    case True{}:
      [a, b, t, c]
    case False{}:
      Nil{}

def rank_spec.of(m: Maybe<&2, Sv.Ver>, t: Nat) -> List<&2, Nat>:
  match m:
    case None{}:
      Nil{}
    case Some{v}:
      match v:
        case Sv.Ver{+a, +b, +c}:
          rank_spec.keep(Bool.and(LawsBase.rank_spec.short(a), Bool.and(LawsBase.rank_spec.short(b), LawsBase.rank_spec.short(c))), a, b, t, c)

def rank_spec.cap(short: Bool, +s: String) -> List<&2, Nat>:
  match short:
    case True{}:
      rank_spec.of(Sv.Ver.parse(rank_spec.core(s)), rank_spec.tier(s))
    case False{}:
      Nil{}

def rank_spec(+s: String) -> List<&2, Nat>:
  rank_spec.cap(Nat.is_le(String.length(s), 64n), s)

def rank_below(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs ys:
    case Nil{} Nil{}:
      False{}
    case Nil{} y <> yr:
      True{}
    case x <> xr Nil{}:
      False{}
    case +x <> xr +y <> yr:
      Bool.or(Nat.is_lt(x, y), Bool.and(Nat.is_eq(x, y), rank_below(xr, yr)))

def rel_spec.pick(same: Bool, older: Bool, newer: Bool) -> Rp.Rel:
  match same older newer:
    case True{} _ _:
      Rp.Same{}
    case False{} True{} _:
      Rp.Older{}
    case False{} False{} True{}:
      Rp.Newer{}
    case False{} False{} False{}:
      Rp.Other{}

def rel_spec(c: Rp.Build, d: Rp.Build) -> Rp.Rel:
  match c d:
    case Rp.Build{+rc, ic} Rp.Build{+rd, id}:
      rel_spec.pick(String.eq(ic, id), rank_below(rd, rc), rank_below(rc, rd))

def verdict_spec(r: Rp.Rel, k: Rp.Caller) -> Rp.Verdict:
  match r k:
    case Rp.Older{} Rp.Interactive{}:
      Rp.Replace{}
    case Rp.Older{} Rp.Background{}:
      Rp.Keep{Rp.Older{}}
    case Rp.Same{} _:
      Rp.Keep{Rp.Same{}}
    case Rp.Newer{} _:
      Rp.Keep{Rp.Newer{}}
    case Rp.Other{} _:
      Rp.Keep{Rp.Other{}}

law replace_rank_reads_semver:
  for +s: String
  {Rp.rank(s) == rank_spec(s) : List<&2, Nat>}

law replace_rank_example:
  {[Rp.rank("garbage"), Rp.rank("0.9.0-dev"), Rp.rank("0.9.9-main.46"), Rp.rank("0.10.40"), Rp.rank("1.2.3-"), Rp.rank("01.2.3"), Rp.rank("1.2"), Rp.rank("1.2.3.4"), Rp.rank(""), Rp.rank("1..3"), Rp.rank("+1.2.3")] == [[], [0n, 9n, 0n, 0n], [0n, 9n, 0n, 9n], [0n, 10n, 1n, 40n], [1n, 2n, 0n, 3n], [], [], [], [], [], []] : List<&2, List<&2, Nat>>}

law replace_rank_past_range_example:
  {[Rp.rank("100000000000000.0.0"), Rp.rank("0.100000000000000.0"), Rp.rank("0.0.100000000000000-dev")] == [[], [], []] : List<&2, List<&2, Nat>>}

law replace_build_of_rank:
  for +v: String
  for i: String
  {Rp.Build.of(v, i) == Rp.Build{rank_spec(v), i} : Rp.Build}

def rp_extends(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Type:
  &y: Nat -> &yr: List<&2, Nat> -> {ys == List.append(&2, Nat, xs, y <> yr) : List<&2, Nat>}

def rp_first_smaller(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Type:
  &p: List<&2, Nat> -> &x: Nat -> &xr: List<&2, Nat> -> &y: Nat -> &yr: List<&2, Nat> -> {xs == List.append(&2, Nat, p, x <> xr) : List<&2, Nat>} & {ys == List.append(&2, Nat, p, y <> yr) : List<&2, Nat>} & {Nat.is_lt(x, y) == True{} : Bool}

law replace_lt_irreflexive:
  for +xs: List<&2, Nat>
  {Rp.lt(xs, xs) == False{} : Bool}

law replace_lt_asymmetric:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for below: {Rp.lt(xs, ys) == True{} : Bool}
  {Rp.lt(ys, xs) == False{} : Bool}

law replace_lt_transitive:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for +zs: List<&2, Nat>
  for below: {Rp.lt(xs, ys) == True{} : Bool}
  for then: {Rp.lt(ys, zs) == True{} : Bool}
  {Rp.lt(xs, zs) == True{} : Bool}

law replace_lt_total:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for no: {Rp.lt(xs, ys) == False{} : Bool}
  for nor: {Rp.lt(ys, xs) == False{} : Bool}
  {xs == ys : List<&2, Nat>}

law replace_lt_first_difference:
  for +p: List<&2, Nat>
  for +x: Nat
  for +y: Nat
  for +xr: List<&2, Nat>
  for +yr: List<&2, Nat>
  for less: {Nat.is_lt(x, y) == True{} : Bool}
  {Rp.lt(List.append(&2, Nat, p, x <> xr), List.append(&2, Nat, p, y <> yr)) == True{} : Bool}

law replace_lt_prefix:
  for +xs: List<&2, Nat>
  for +y: Nat
  for +ys: List<&2, Nat>
  {Rp.lt(xs, List.append(&2, Nat, xs, y <> ys)) == True{} : Bool}

law replace_lt_only_when:
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for below: {Rp.lt(xs, ys) == True{} : Bool}
  rp_extends(xs, ys) | rp_first_smaller(xs, ys)

law replace_relation_exact:
  for +c: Rp.Build
  for +d: Rp.Build
  {Rp.relation(c, d) == rel_spec(c, d) : Rp.Rel}

law replace_verdict_exact:
  for +c: Rp.Build
  for +d: Rp.Build
  for +k: Rp.Caller
  {Rp.verdict(c, d, k) == verdict_spec(rel_spec(c, d), k) : Rp.Verdict}

law replace_ping_pong_example:
  {[Rp.verdict(Rp.Build.of("0.9.9-main.46", "o"), Rp.Build.of("0.10.40", "n"), Rp.Background{}), Rp.verdict(Rp.Build.of("0.9.9-main.46", "o"), Rp.Build.of("0.10.40", "n"), Rp.Interactive{}), Rp.verdict(Rp.Build.of("0.10.40", "n"), Rp.Build.of("0.9.9-main.46", "o"), Rp.Background{}), Rp.verdict(Rp.Build.of("0.10.40", "n"), Rp.Build.of("0.9.9-main.46", "o"), Rp.Interactive{}), Rp.verdict(Rp.Build.of("0.10.40", "n"), Rp.Build.of("0.10.40", "n"), Rp.Interactive{}), Rp.verdict(Rp.Build.of("0.10.0-dev", "a"), Rp.Build.of("0.10.0-dev", "b"), Rp.Interactive{})] == [Rp.Keep{Rp.Newer{}}, Rp.Keep{Rp.Newer{}}, Rp.Keep{Rp.Older{}}, Rp.Replace{}, Rp.Keep{Rp.Same{}}, Rp.Keep{Rp.Other{}}] : List<&2, Rp.Verdict>}

def rp_last.go(xs: List<&2, Rp.Build>, d: Maybe<&2, Rp.Build>) -> Maybe<&2, Rp.Build>:
  match xs:
    case Nil{}:
      d
    case x <> rest:
      rp_last.go(rest, Some{x})

def rp_after_pick(v: Rp.Verdict, c: Rp.Build, b: Rp.Build) -> Rp.Build:
  match v:
    case Rp.Replace{}:
      c
    case Rp.Keep{r}:
      b

def rp_after_spec(s: Rp.Start, d: Maybe<&2, Rp.Build>) -> Rp.Build:
  match s:
    case Rp.Start{+c, k}:
      match d:
        case None{}:
          c
        case Some{+b}:
          rp_after_pick(verdict_spec(rel_spec(c, b), k), c, b)

def rp_daemons_spec.go(ss: List<&2, Rp.Start>, d: Maybe<&2, Rp.Build>) -> List<&2, Rp.Build>:
  match ss:
    case Nil{}:
      Nil{}
    case +s <> rest:
      +n = rp_after_spec(s, d)
      n <> rp_daemons_spec.go(rest, Some{n})

def rp_daemons_spec(ss: List<&2, Rp.Start>) -> List<&2, Rp.Build>:
  rp_daemons_spec.go(ss, None{})

def rp_verdict_count(v: Rp.Verdict) -> Nat:
  match v:
    case Rp.Replace{}:
      1n
    case Rp.Keep{r}:
      0n

def rp_replaces_spec(s: Rp.Start, d: Maybe<&2, Rp.Build>) -> Nat:
  match s:
    case Rp.Start{+c, k}:
      match d:
        case None{}:
          0n
        case Some{+b}:
          rp_verdict_count(verdict_spec(rel_spec(c, b), k))

def rp_replaced_spec.go(ss: List<&2, Rp.Start>, +d: Maybe<&2, Rp.Build>) -> Nat:
  match ss:
    case Nil{}:
      0n
    case +s <> rest:
      Nat.add(rp_replaces_spec(s, d), rp_replaced_spec.go(rest, Some{rp_after_spec(s, d)}))

def rp_replaced_spec(ss: List<&2, Rp.Start>) -> Nat:
  rp_replaced_spec.go(ss, None{})

def rp_last(xs: List<&2, Rp.Build>) -> Maybe<&2, Rp.Build>:
  rp_last.go(xs, None{})

def rp_rank_of(b: Rp.Build) -> List<&2, Nat>:
  match b:
    case Rp.Build{r, i}:
      r

def rp_id_of(b: Rp.Build) -> String:
  match b:
    case Rp.Build{r, i}:
      i

def rp_one_if(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def rp_other_than(d: Maybe<&2, Rp.Build>, +n: Rp.Build) -> Bool:
  match d:
    case None{}:
      False{}
    case Some{b}:
      Bool.not(String.eq(rp_id_of(n), rp_id_of(b)))

def rp_rank_not_below(seen: List<&2, List<&2, Nat>>, +r: List<&2, Nat>) -> Bool:
  match seen:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(Bool.not(rank_below(r, e)), rp_rank_not_below(t, r))

def rp_never_back_spec.go(xs: List<&2, Rp.Build>, +seen: List<&2, List<&2, Nat>>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      +r = rp_rank_of(x)
      Bool.and(rp_rank_not_below(seen, r), rp_never_back_spec.go(t, r <> seen))

def rp_never_back_spec(xs: List<&2, Rp.Build>) -> Bool:
  rp_never_back_spec.go(xs, Nil{})

law replace_after_exact_spec:
  for +s: Rp.Start
  for +d: Maybe<&2, Rp.Build>
  {Rp.after(s, d) == rp_after_spec(s, d) : Rp.Build}

law replace_daemons_exact_spec:
  for +ss: List<&2, Rp.Start>
  {Rp.daemons(ss) == rp_daemons_spec(ss) : List<&2, Rp.Build>}

law replace_after_client_or_running:
  for +c: Rp.Build
  for +k: Rp.Caller
  for +d: Maybe<&2, Rp.Build>
  {Rp.after(Rp.Start{c, k}, d) == c : Rp.Build} | {Some{Rp.after(Rp.Start{c, k}, d)} == d : Maybe<&2, Rp.Build>}

law replace_after_same_build:
  for +rc: List<&2, Nat>
  for +ic: String
  for +rb: List<&2, Nat>
  for +ib: String
  for +k: Rp.Caller
  for same: {String.eq(ic, ib) == True{} : Bool}
  {Rp.after(Rp.Start{Rp.Build{rc, ic}, k}, Some{Rp.Build{rb, ib}}) == Rp.Build{rb, ib} : Rp.Build}

law replace_after_not_lower:
  for +rc: List<&2, Nat>
  for +ic: String
  for +rb: List<&2, Nat>
  for +ib: String
  for +k: Rp.Caller
  for keep: {Rp.lt(rb, rc) == False{} : Bool}
  {Rp.after(Rp.Start{Rp.Build{rc, ic}, k}, Some{Rp.Build{rb, ib}}) == Rp.Build{rb, ib} : Rp.Build}

law replace_after_lower:
  for +rc: List<&2, Nat>
  for +ic: String
  for +rb: List<&2, Nat>
  for +ib: String
  for other: {String.eq(ic, ib) == False{} : Bool}
  for lower: {Rp.lt(rb, rc) == True{} : Bool}
  {Rp.after(Rp.Start{Rp.Build{rc, ic}, Rp.Interactive{}}, Some{Rp.Build{rb, ib}}) == Rp.Build{rc, ic} : Rp.Build}

law replace_daemons_snoc:
  for +ss: List<&2, Rp.Start>
  for +s: Rp.Start
  {Rp.daemons(List.append(&2, Rp.Start, ss, [s])) == List.append(&2, Rp.Build, Rp.daemons(ss), [Rp.after(s, rp_last(Rp.daemons(ss)))]) : List<&2, Rp.Build>}

law replace_daemons_length:
  for +ss: List<&2, Rp.Start>
  {List.length(&2, Rp.Build, Rp.daemons(ss)) == List.length(&2, Rp.Start, ss) : Nat}

law replace_replaces_new_daemon:
  for +s: Rp.Start
  for +d: Maybe<&2, Rp.Build>
  {Rp.replaces(s, d) == rp_one_if(rp_other_than(d, Rp.after(s, d))) : Nat}

law replace_replaces_background:
  for +c: Rp.Build
  for +d: Maybe<&2, Rp.Build>
  {Rp.replaces(Rp.Start{c, Rp.Background{}}, d) == 0n : Nat}

law replace_replaces_example:
  {[Rp.replaces(Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Background{}}, Some{Rp.Build{[0n, 9n, 0n, 9n], "o"}}), Rp.replaces(Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}, Some{Rp.Build{[0n, 9n, 0n, 9n], "o"}}), Rp.replaces(Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}, None{})] == [0n, 1n, 0n] : List<&2, Nat>}

law replace_replaced_exact_spec:
  for +ss: List<&2, Rp.Start>
  {Rp.replaced(ss) == rp_replaced_spec(ss) : Nat}

law replace_never_back_exact_spec:
  for +xs: List<&2, Rp.Build>
  {Rp.never_back(xs) == rp_never_back_spec(xs) : Bool}

def rp_id_changes.from(xs: List<&2, Rp.Build>, +x: Rp.Build) -> Nat:
  match xs:
    case Nil{}:
      0n
    case +y <> rest:
      Nat.add(rp_one_if(rp_other_than(Some{x}, y)), rp_id_changes.from(rest, y))

def rp_id_changes(xs: List<&2, Rp.Build>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      rp_id_changes.from(rest, x)

law replace_replaced_counts_changes:
  for +ss: List<&2, Rp.Start>
  {Rp.replaced(ss) == rp_id_changes(Rp.daemons(ss)) : Nat}

law replace_never_downgrades_spec:
  for +ss: List<&2, Rp.Start>
  {rp_never_back_spec(Rp.daemons(ss)) == True{} : Bool}

law replace_history_example:
  {[Rp.daemons([Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}]), Rp.daemons([Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}]), Rp.daemons([Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Background{}}])] == [[Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Build{[0n, 10n, 1n, 40n], "n"}], [Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Build{[0n, 10n, 1n, 40n], "n"}], [Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Build{[0n, 9n, 0n, 9n], "o"}]] : List<&2, List<&2, Rp.Build>>} & {[Rp.replaced([Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}]), Rp.replaced([Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Interactive{}}]), Rp.replaced([Rp.Start{Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Interactive{}}, Rp.Start{Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Background{}}])] == [0n, 1n, 0n] : List<&2, Nat>} & {[rp_never_back_spec([Rp.Build{[0n, 10n, 1n, 40n], "n"}, Rp.Build{[0n, 9n, 0n, 9n], "o"}]), rp_never_back_spec([Rp.Build{[0n, 9n, 0n, 9n], "o"}, Rp.Build{[0n, 10n, 1n, 40n], "n"}])] == [False{}, True{}] : List<&2, Bool>}

def rp_rank(b: Rp.Build) -> List<&2, Nat>:
  match b:
    case Rp.Build{r, i}:
      r

def rp_after.pick(v: Rp.Verdict, c: Rp.Build, b: Rp.Build) -> Rp.Build:
  match v:
    case Rp.Replace{}:
      c
    case Rp.Keep{r}:
      b

def rp_after(s: Rp.Start, d: Maybe<&2, Rp.Build>) -> Rp.Build:
  match s:
    case Rp.Start{+c, k}:
      match d:
        case None{}:
          c
        case Some{+b}:
          rp_after.pick(verdict_spec(rel_spec(c, b), k), c, b)

def rp_bump(v: Rp.Verdict) -> Nat:
  match v:
    case Rp.Replace{}:
      1n
    case Rp.Keep{r}:
      0n

def rp_replaces(s: Rp.Start, d: Maybe<&2, Rp.Build>) -> Nat:
  match s:
    case Rp.Start{+c, k}:
      match d:
        case None{}:
          0n
        case Some{+b}:
          rp_bump(verdict_spec(rel_spec(c, b), k))

def rp_trace.go(ss: List<&2, Rp.Start>, d: Maybe<&2, Rp.Build>) -> List<&2, Rp.Build>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      +n = rp_after(s, d)
      n <> rp_trace.go(rest, Some{n})

def rp_trace(ss: List<&2, Rp.Start>) -> List<&2, Rp.Build>:
  rp_trace.go(ss, None{})

def rp_count.go(ss: List<&2, Rp.Start>, +d: Maybe<&2, Rp.Build>) -> Nat:
  match ss:
    case Nil{}:
      0n
    case +s <> rest:
      Nat.add(rp_replaces(s, d), rp_count.go(rest, Some{rp_after(s, d)}))

def rp_count(ss: List<&2, Rp.Start>) -> Nat:
  rp_count.go(ss, None{})

def rp_not_below(seen: List<&2, Rp.Build>, +b: Rp.Build) -> Bool:
  match seen:
    case Nil{}:
      True{}
    case e <> t:
      Bool.and(Bool.not(rank_below(rp_rank(b), rp_rank(e))), rp_not_below(t, b))

def rp_never_back.go(xs: List<&2, Rp.Build>, +seen: List<&2, Rp.Build>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> t:
      Bool.and(rp_not_below(seen, x), rp_never_back.go(t, x <> seen))

def rp_never_back(xs: List<&2, Rp.Build>) -> Bool:
  rp_never_back.go(xs, Nil{})

def rp_ranks_eq(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs ys:
    case Nil{} Nil{}:
      True{}
    case Nil{} y <> yr:
      False{}
    case x <> xr Nil{}:
      False{}
    case x <> xr y <> yr:
      Bool.and(Nat.is_eq(x, y), rp_ranks_eq(xr, yr))

def rp_same_build(a: Rp.Build, b: Rp.Build) -> Bool:
  match a b:
    case Rp.Build{ra, ia} Rp.Build{rb, ib}:
      Bool.and(String.eq(ia, ib), rp_ranks_eq(ra, rb))

def rp_has(bs: List<&2, Rp.Build>, +b: Rp.Build) -> Bool:
  match bs:
    case Nil{}:
      False{}
    case e <> t:
      Bool.or(rp_same_build(e, b), rp_has(t, b))

def rp_covers(+bs: List<&2, Rp.Build>, ss: List<&2, Rp.Start>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case s <> rest:
      match s:
        case Rp.Start{c, k}:
          Bool.and(rp_has(bs, c), rp_covers(bs, rest))

law replace_after_exact:
  for +s: Rp.Start
  for +d: Maybe<&2, Rp.Build>
  {Rp.after(s, d) == rp_after(s, d) : Rp.Build}

law replace_daemons_exact:
  for +ss: List<&2, Rp.Start>
  {Rp.daemons(ss) == rp_trace(ss) : List<&2, Rp.Build>}

law replace_replaced_exact:
  for +ss: List<&2, Rp.Start>
  {Rp.replaced(ss) == rp_count(ss) : Nat}

law replace_not_below_exact:
  for +seen: List<&2, Rp.Build>
  for +b: Rp.Build
  {Rp.not_below(seen, b) == rp_not_below(seen, b) : Bool}

law replace_never_back_exact:
  for +xs: List<&2, Rp.Build>
  {Rp.never_back(xs) == rp_never_back(xs) : Bool}

law replace_covers_exact:
  for +bs: List<&2, Rp.Build>
  for +ss: List<&2, Rp.Start>
  {Rp.covers(bs, ss) == rp_covers(bs, ss) : Bool}

law replace_rank_cut:
  for +s: String
  {Rp.rank(String.take(s, 65n)) == Rp.rank(s) : List<&2, Nat>}

law replace_ffi_relation:
  for +c: String
  for +d: String
  for +ic: String
  for +id: String
  for +f: {Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d))) == True{} : Bool}
  {FRp.ffi(FRp.put_req(FRp.ReqRelation{c, d, String.eq(ic, id)}, "")) == FRp.put_rel(Rp.relation(Rp.Build.of(c, ic), Rp.Build.of(d, id)), "") : String}

law replace_ffi_verdict:
  for +c: String
  for +d: String
  for +ic: String
  for +id: String
  for +k: Rp.Caller
  for +f: {Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d))) == True{} : Bool}
  {FRp.ffi(FRp.put_req(FRp.ReqVerdict{c, d, String.eq(ic, id), k}, "")) == FRp.put_verdict(Rp.verdict(Rp.Build.of(c, ic), Rp.Build.of(d, id), k), "") : String}

law replace_ffi_example:
  {[FRp.ffi("1,7,0.10.4013,0.9.9-main.46F0,"), FRp.ffi("1,7,0.10.407,0.10.40T0,"), FRp.ffi("0,13,0.9.9-main.467,0.10.40F"), FRp.ffi("0,7,0.10.40")] == ["0,", "1,0,", "2,", Wr.err("replace: malformed request")] : List<&2, String>}

def rp_spell_caller(k: Rp.Caller, rest: String) -> String:
  match k:
    case Rp.Interactive{}:
      Wr.put_nat(0n, rest)
    case Rp.Background{}:
      Wr.put_nat(1n, rest)

def rp_spell_rel(r: Rp.Rel, rest: String) -> String:
  match r:
    case Rp.Same{}:
      Wr.put_nat(0n, rest)
    case Rp.Older{}:
      Wr.put_nat(1n, rest)
    case Rp.Newer{}:
      Wr.put_nat(2n, rest)
    case Rp.Other{}:
      Wr.put_nat(3n, rest)

def rp_spell_verdict(v: Rp.Verdict, rest: String) -> String:
  match v:
    case Rp.Replace{}:
      Wr.put_nat(0n, rest)
    case Rp.Keep{r}:
      Wr.put_nat(1n, rp_spell_rel(r, rest))

def rp_spell_req(q: FRp.Req, rest: String) -> String:
  match q:
    case FRp.ReqRelation{c, d, same}:
      Wr.put_nat(0n, Wr.put_str(c, Wr.put_str(d, Wr.put_bool(same, rest))))
    case FRp.ReqVerdict{c, d, same, k}:
      Wr.put_nat(1n, Wr.put_str(c, Wr.put_str(d, Wr.put_bool(same, rp_spell_caller(k, rest)))))

def rp_req_fits(q: FRp.Req) -> Bool:
  match q:
    case FRp.ReqRelation{c, d, same}:
      Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d)))
    case FRp.ReqVerdict{c, d, same, k}:
      Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d)))

def rp_rel_of(+c: String, +d: String, same: Bool) -> Rp.Rel:
  +rc = rank_spec(c)
  +rd = rank_spec(d)
  rel_spec.pick(same, rank_below(rd, rc), rank_below(rc, rd))

def rp_spell_answer(q: FRp.Req) -> String:
  match q:
    case FRp.ReqRelation{c, d, same}:
      rp_spell_rel(rp_rel_of(c, d, same), "")
    case FRp.ReqVerdict{c, d, same, k}:
      rp_spell_verdict(verdict_spec(rp_rel_of(c, d, same), k), "")

law replace_ffi_relation_spelled:
  for +c: String
  for +d: String
  for +same: Bool
  for +f: {Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d))) == True{} : Bool}
  {FRp.ffi(rp_spell_req(FRp.ReqRelation{c, d, same}, "")) == rp_spell_answer(FRp.ReqRelation{c, d, same}) : String}

law replace_ffi_verdict_spelled:
  for +c: String
  for +d: String
  for +same: Bool
  for +k: Rp.Caller
  for +f: {Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d))) == True{} : Bool}
  {FRp.ffi(rp_spell_req(FRp.ReqVerdict{c, d, same, k}, "")) == rp_spell_answer(FRp.ReqVerdict{c, d, same, k}) : String}

law replace_ffi_unknown_request:
  for +n: Nat
  for +rest: String
  {FRp.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("replace: malformed request") : String}

law replace_ffi_unknown_caller:
  for +c: String
  for +d: String
  for +f: {Bool.and(LawsBase.wire_fits(String.length(c)), LawsBase.wire_fits(String.length(d))) == True{} : Bool}
  for +same: Bool
  for +n: Nat
  for +rest: String
  {FRp.ffi(Wr.put_nat(1n, Wr.put_str(c, Wr.put_str(d, Wr.put_bool(same, Wr.put_nat(2n+n, rest)))))) == Wr.err("replace: malformed request") : String}

law replace_ffi_left_over:
  for +q: FRp.Req
  for f: {rp_req_fits(q) == True{} : Bool}
  for +ch: Char
  for +t: String
  {FRp.ffi(rp_spell_req(q, SCon{ch, t})) == Wr.err("replace: input left over") : String}

law replace_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRp.ffi(s)) == False{} : Bool}
  exs q: FRp.Req
  {(s, (rp_req_fits(q), FRp.ffi(s))) == (rp_spell_req(q, ""), (True{}, rp_spell_answer(q))) : String & (Bool & String)}

law replace_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FRp.ffi(s), Wr.err("replace: malformed request")) == False{} : Bool}
  exs q: FRp.Req
  exs rest: String
  {(s, rp_req_fits(q)) == (rp_spell_req(q, rest), True{}) : String & Bool}

law replace_ffi_tags_example:
  {[FRp.ffi("0,5,1.0.05,1.0.0T"), FRp.ffi("0,5,1.0.15,1.0.0F"), FRp.ffi("0,5,1.0.05,1.0.1F"), FRp.ffi("0,5,1.0.05,1.0.0F"), FRp.ffi("1,5,1.0.15,1.0.0F0,"), FRp.ffi("1,5,1.0.05,1.0.1F0,"), FRp.ffi("1,5,1.0.05,1.0.0F0,"), FRp.ffi("1,5,1.0.15,1.0.0F1,"), FRp.ffi("1,5,1.0.05,1.0.0F2,"), FRp.ffi("2,5,1.0.05,1.0.0F"), FRp.ffi("0,5,1.0.05,1.0.0Tx")] == ["0,", "1,", "2,", "3,", "0,", "1,2,", "1,3,", "1,1,", "E replace: malformed request", "E replace: malformed request", "E replace: input left over"] : List<&2, String>}

def rp_read.caller(c: String, d: String, same: Bool, r: Wr.Dec<Nat>) -> Wr.Dec<FRp.Req>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          Wr.Got{FRp.ReqVerdict{c, d, same, Rp.Interactive{}}, s}
        case 1n:
          Wr.Got{FRp.ReqVerdict{c, d, same, Rp.Background{}}, s}
        case 2n+p:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def rp_read.same(verdict: Bool, c: String, d: String, r: Wr.Dec<Bool>) -> Wr.Dec<FRp.Req>:
  match verdict:
    case False{}:
      match r:
        case Wr.Got{same, s}:
          Wr.Got{FRp.ReqRelation{c, d, same}, s}
        case Wr.Bad{}:
          Wr.Bad{}
    case True{}:
      match r:
        case Wr.Got{same, s}:
          rp_read.caller(c, d, same, Wr.get_nat(s))
        case Wr.Bad{}:
          Wr.Bad{}

def rp_read.daemon(verdict: Bool, c: String, r: Wr.Dec<String>) -> Wr.Dec<FRp.Req>:
  match r:
    case Wr.Got{d, s}:
      rp_read.same(verdict, c, d, Wr.get_bool(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rp_read.client(verdict: Bool, r: Wr.Dec<String>) -> Wr.Dec<FRp.Req>:
  match r:
    case Wr.Got{c, s}:
      rp_read.daemon(verdict, c, Wr.get_str(s))
    case Wr.Bad{}:
      Wr.Bad{}

def rp_read.tag(r: Wr.Dec<Nat>) -> Wr.Dec<FRp.Req>:
  match r:
    case Wr.Got{t, s}:
      match t:
        case 0n:
          rp_read.client(False{}, Wr.get_str(s))
        case 1n:
          rp_read.client(True{}, Wr.get_str(s))
        case 2n+p:
          Wr.Bad{}
    case Wr.Bad{}:
      Wr.Bad{}

def rp_read(s: String) -> Wr.Dec<FRp.Req>:
  rp_read.tag(Wr.get_nat(s))

def rp_rel(+c: String, +d: String, same: Bool) -> Rp.Rel:
  +rc = rank_spec(c)
  +rd = rank_spec(d)
  rel_spec.pick(same, rank_below(rd, rc), rank_below(rc, rd))

def rp_reply(q: FRp.Req) -> String:
  match q:
    case FRp.ReqRelation{c, d, same}:
      rp_spell_rel(rp_rel(c, d, same), "")
    case FRp.ReqVerdict{c, d, same, k}:
      rp_spell_verdict(verdict_spec(rp_rel(c, d, same), k), "")

def rp_entry.of(d: Wr.Dec<FRp.Req>) -> String:
  match d:
    case Wr.Got{q, r}:
      match r:
        case SNil{}:
          rp_reply(q)
        case SCon{c, t}:
          Wr.err("replace: input left over")
    case Wr.Bad{}:
      Wr.err("replace: malformed request")

def rp_entry(s: String) -> String:
  rp_entry.of(rp_read(s))

law replace_ffi_exact:
  for +s: String
  {FRp.ffi(s) == rp_entry(s) : String}

law replace_ffi_exact_example:
  {[rp_entry("1,7,0.10.4013,0.9.9-main.46F0,"), rp_entry("1,7,0.10.407,0.10.40T0,"), rp_entry("0,13,0.9.9-main.467,0.10.40F"), rp_entry("1,7,0.10.4013,0.9.9-main.46F1,"), rp_entry("0,7,0.10.40"), rp_entry("0,1,11,1F,")] == ["0,", "1,0,", "2,", "1,1,", Wr.err("replace: malformed request"), Wr.err("replace: input left over")] : List<&2, String>}
