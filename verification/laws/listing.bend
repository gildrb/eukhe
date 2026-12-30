import Base
import ../bend/staging.bend as Sg
import ../bend/listing.bend as Ls
import ./base.bend as LawsBase

def sp_dir(main: Bool, hid: Bool, s: String) -> Ls.Pick:
  match main:
    case True{}:
      match hid:
        case True{}:
          Ls.PSkip{}
        case False{}:
          Ls.PStore{s}
    case False{}:
      Ls.PSkip{}

def sp_legacy(gone: Bool, s: String) -> Ls.Pick:
  match gone:
    case True{}:
      Ls.PSkip{}
    case False{}:
      Ls.PLegacy{s}

def sp_stem(m: Maybe<&2, String>, all: List<&2, Sg.Seen>) -> Ls.Pick:
  match m:
    case None{}:
      Ls.PSkip{}
    case Some{+st}:
      sp_legacy(Bool.or(Bool.or(String.is_empty(st), Bool.or(LawsBase.text_same(st, "."), LawsBase.text_same(st, ".."))), LawsBase.text_has_name(st, all)), st)

def sp_hidden(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Char.is_eq(c, '.')

def sp_pick.utf(k: Sg.Form, +s: String, all: List<&2, Sg.Seen>) -> Ls.Pick:
  match k:
    case Sg.KDir{main}:
      sp_dir(main, sp_hidden(s), s)
    case Sg.KFile{}:
      sp_stem(LawsBase.text_unsuffix(".jsonl", s), all)
    case Sg.KOther{}:
      Ls.PSkip{}

def sp_pick(e: Sg.Seen, all: List<&2, Sg.Seen>) -> Ls.Pick:
  match e:
    case Sg.Seen{n, k}:
      match n:
        case Sg.Utf{s}:
          sp_pick.utf(k, s, all)
        case Sg.Raw{}:
          Ls.PSkip{}

def sp_is_store(+n: String, p: Ls.Pick) -> Bool:
  match p:
    case Ls.PSkip{}:
      False{}
    case Ls.PStore{s}:
      LawsBase.text_same(s, n)
    case Ls.PLegacy{s}:
      False{}

def sp_is_legacy(+n: String, p: Ls.Pick) -> Bool:
  match p:
    case Ls.PSkip{}:
      False{}
    case Ls.PStore{s}:
      False{}
    case Ls.PLegacy{s}:
      LawsBase.text_same(s, n)

def sp_has_store(+n: String, ps: List<&2, Ls.Pick>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(sp_is_store(n, p), sp_has_store(n, rest))

def sp_has_legacy(+n: String, ps: List<&2, Ls.Pick>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(sp_is_legacy(n, p), sp_has_legacy(n, rest))

def sp_lists(+n: String, +ps: List<&2, Ls.Pick>) -> Bool:
  Bool.or(sp_has_store(n, ps), sp_has_legacy(n, ps))

def sp_store_entry(+n: String, e: Sg.Seen) -> Bool:
  match e:
    case Sg.Seen{nm, k}:
      match nm:
        case Sg.Utf{+s}:
          match k:
            case Sg.KDir{main}:
              Bool.and(main, Bool.and(Bool.not(sp_hidden(s)), LawsBase.text_same(s, n)))
            case Sg.KFile{}:
              False{}
            case Sg.KOther{}:
              False{}
        case Sg.Raw{}:
          False{}

def sp_store_named(+n: String, es: List<&2, Sg.Seen>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      Bool.or(sp_store_entry(n, e), sp_store_named(n, rest))

def sp_file_entry(+n: String, e: Sg.Seen) -> Bool:
  match e:
    case Sg.Seen{nm, k}:
      match nm:
        case Sg.Utf{f}:
          match k:
            case Sg.KDir{main}:
              False{}
            case Sg.KFile{}:
              LawsBase.text_same(f, String.append(n, ".jsonl"))
            case Sg.KOther{}:
              False{}
        case Sg.Raw{}:
          False{}

def sp_file_named(+n: String, es: List<&2, Sg.Seen>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      Bool.or(sp_file_entry(n, e), sp_file_named(n, rest))

def sp_legacy_free(+n: String, es: List<&2, Sg.Seen>) -> Bool:
  Bool.not(Bool.or(Bool.or(String.is_empty(n), Bool.or(LawsBase.text_same(n, "."), LawsBase.text_same(n, ".."))), LawsBase.text_has_name(n, es)))

def sp_own1(p: Ls.Pick, e: Sg.Seen) -> Bool:
  match p:
    case Ls.PSkip{}:
      True{}
    case Ls.PStore{s}:
      sp_store_entry(s, e)
    case Ls.PLegacy{st}:
      sp_file_entry(st, e)

def sp_own(ps: List<&2, Ls.Pick>, es: List<&2, Sg.Seen>) -> Bool:
  match ps es:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{e, er}:
      False{}
    case Con{p, pr} Nil{}:
      False{}
    case Con{p, pr} Con{e, er}:
      Bool.and(sp_own1(p, e), sp_own(pr, er))

def sp_imported(es: List<&2, Sg.Seen>, s: String) -> List<&2, Sg.Seen>:
  List.append(&2, Sg.Seen, es, [Sg.Seen{Sg.Utf{s}, Sg.KDir{True{}}}])

def sp_seens(os: List<&2, Ls.Obs>) -> List<&2, Sg.Seen>:
  match os:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Ls.Obs{e, c, ts}:
          e <> sp_seens(rest)

def sp_cwd(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      Bool.not(String.is_empty(s))

def sp_skip(p: Ls.Pick) -> Bool:
  match p:
    case Ls.PSkip{}:
      True{}
    case Ls.PStore{s}:
      False{}
    case Ls.PLegacy{s}:
      False{}

def sp_some(ts: List<&2, Sg.Time>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> rest:
      True{}

def sp_listed(o: Ls.Obs, all: List<&2, Sg.Seen>) -> Bool:
  match o:
    case Ls.Obs{e, c, ts}:
      Bool.and(Bool.not(sp_skip(sp_pick(e, all))), Bool.and(sp_cwd(c), sp_some(ts)))

def sp_codes(s: String) -> List<&2, Nat>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      match c:
        case Chr{x}:
          U32.to_nat(x) <> sp_codes(t)

def sp_lex(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      False{}
    case Nil{} Con{y, v}:
      True{}
    case Con{x, u} Nil{}:
      False{}
    case Con{+x, u} Con{+y, v}:
      Bool.or(Nat.is_lt(x, y), Bool.and(Nat.is_eq(x, y), sp_lex(u, v)))

def sp_same_nats(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, v}:
      False{}
    case Con{x, u} Nil{}:
      False{}
    case Con{x, u} Con{y, v}:
      Bool.and(Nat.is_eq(x, y), sp_same_nats(u, v))

def sp_tkey(t: Sg.Time) -> List<&2, Nat>:
  match t:
    case Sg.Time{s, n}:
      [s, n]

def sp_earlier(a: Sg.Time, b: Sg.Time) -> Bool:
  sp_lex(sp_tkey(a), sp_tkey(b))

def sp_time_same(a: Sg.Time, b: Sg.Time) -> Bool:
  match a b:
    case Sg.Time{s1, n1} Sg.Time{s2, n2}:
      Bool.and(Nat.is_eq(s1, s2), Nat.is_eq(n1, n2))

def sp_time_in(+t: Sg.Time, ts: List<&2, Sg.Time>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case u <> rest:
      Bool.or(sp_time_same(t, u), sp_time_in(t, rest))

def sp_none_later(+t: Sg.Time, ts: List<&2, Sg.Time>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case u <> rest:
      Bool.and(Bool.not(sp_earlier(t, u)), sp_none_later(t, rest))

def sp_newest_ok(+t: Sg.Time, +ts: List<&2, Sg.Time>) -> Bool:
  Bool.and(sp_time_in(t, ts), sp_none_later(t, ts))

def sp_pick_same(a: Ls.Pick, b: Ls.Pick) -> Bool:
  match a b:
    case Ls.PSkip{} Ls.PSkip{}:
      True{}
    case Ls.PSkip{} Ls.PStore{y}:
      False{}
    case Ls.PSkip{} Ls.PLegacy{y}:
      False{}
    case Ls.PStore{x} Ls.PSkip{}:
      False{}
    case Ls.PStore{x} Ls.PStore{y}:
      LawsBase.text_same(x, y)
    case Ls.PStore{x} Ls.PLegacy{y}:
      False{}
    case Ls.PLegacy{x} Ls.PSkip{}:
      False{}
    case Ls.PLegacy{x} Ls.PStore{y}:
      False{}
    case Ls.PLegacy{x} Ls.PLegacy{y}:
      LawsBase.text_same(x, y)

def sp_obs_times(o: Ls.Obs) -> List<&2, Sg.Time>:
  match o:
    case Ls.Obs{e, c, ts}:
      ts

def sp_row_at_ok(os: List<&2, Ls.Obs>, ps: List<&2, Ls.Pick>, +k: Nat, +i: Nat, +p: Ls.Pick, +t: Sg.Time) -> Bool:
  match os:
    case Nil{}:
      False{}
    case o <> rest:
      match ps:
        case Nil{}:
          False{}
        case q <> qs:
          Bool.or(Bool.and(Nat.is_eq(k, i), Bool.and(sp_pick_same(p, q), sp_newest_ok(t, sp_obs_times(o)))), sp_row_at_ok(rest, qs, 1n+k, i, p, t))

def sp_rows_ok(rs: List<&2, Ls.Row>, +ps: List<&2, Ls.Pick>, +os: List<&2, Ls.Obs>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> rest:
      match r:
        case Ls.Row{i, p, t}:
          Bool.and(sp_row_at_ok(os, ps, 0n, i, p, t), sp_rows_ok(rest, ps, os))

def sp_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def sp_count_listed(os: List<&2, Ls.Obs>, +all: List<&2, Sg.Seen>, +k: Nat, +i: Nat) -> Nat:
  match os:
    case Nil{}:
      0n
    case o <> rest:
      Nat.add(sp_bit(Bool.and(Nat.is_eq(k, i), sp_listed(o, all))), sp_count_listed(rest, all, 1n+k, i))

def sp_ats(rs: List<&2, Ls.Row>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Ls.Row{i, p, t}:
          i <> sp_ats(rest)

def sp_count(+i: Nat, xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      Nat.add(sp_bit(Nat.is_eq(x, i)), sp_count(i, rest))

def sp_id(p: Ls.Pick) -> String:
  match p:
    case Ls.PSkip{}:
      ""
    case Ls.PStore{s}:
      s
    case Ls.PLegacy{s}:
      s

def sp_before(a: Ls.Row, b: Ls.Row) -> Bool:
  match a b:
    case Ls.Row{+ia, +pa, +ta} Ls.Row{+ib, +pb, +tb}:
      +ka = sp_codes(sp_id(pa))
      +kb = sp_codes(sp_id(pb))
      Bool.or(sp_earlier(tb, ta), Bool.and(sp_same_nats(sp_tkey(ta), sp_tkey(tb)), Bool.or(sp_lex(ka, kb), Bool.and(sp_same_nats(ka, kb), Nat.is_lt(ia, ib)))))

def sp_all_before(+r: Ls.Row, rs: List<&2, Ls.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case z <> rest:
      Bool.and(sp_before(r, z), sp_all_before(r, rest))

def sp_sorted(rs: List<&2, Ls.Row>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case +r <> +rest:
      Bool.and(sp_all_before(r, rest), sp_sorted(rest))

def sp_blank.o(skip: Bool, e: Sg.Seen, c: Maybe<&2, String>, ts: List<&2, Sg.Time>) -> Ls.Obs:
  match skip:
    case True{}:
      Ls.Obs{e, None{}, Nil{}}
    case False{}:
      Ls.Obs{e, c, ts}

def sp_blank(os: List<&2, Ls.Obs>, +all: List<&2, Sg.Seen>) -> List<&2, Ls.Obs>:
  match os:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Ls.Obs{+e, c, ts}:
          sp_blank.o(sp_skip(sp_pick(e, all)), e, c, ts) <> sp_blank(rest, all)

def sp_nth(ps: List<&2, Ls.Pick>, k: Nat) -> Maybe<&2, Ls.Pick>:
  match ps:
    case Nil{}:
      None{}
    case p <> rest:
      match k:
        case 0n:
          Some{p}
        case 1n+j:
          sp_nth(rest, j)

def sp_is_store.at(+n: String, m: Maybe<&2, Ls.Pick>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{p}:
      sp_is_store(n, p)

def sp_is_legacy.at(+n: String, m: Maybe<&2, Ls.Pick>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{p}:
      sp_is_legacy(n, p)

law scan_names_own_entry:
  for +es: List<&2, Sg.Seen>
  {sp_own(Ls.scan(es), es) == True{} : Bool}

law scan_lists_stores:
  for +es: List<&2, Sg.Seen>
  for +n: String
  {sp_has_store(n, Ls.scan(es)) == sp_store_named(n, es) : Bool}

law scan_lists_legacy:
  for +es: List<&2, Sg.Seen>
  for +n: String
  {sp_has_legacy(n, Ls.scan(es)) == Bool.and(sp_file_named(n, es), sp_legacy_free(n, es)) : Bool}

law scan_verdict_at_entry:
  for +pre: List<&2, Sg.Seen>
  for +e: Sg.Seen
  for +post: List<&2, Sg.Seen>
  for +n: String
  {(sp_is_store.at(n, sp_nth(Ls.scan(List.append(&2, Sg.Seen, pre, e <> post)), List.length(&2, Sg.Seen, pre))), sp_is_legacy.at(n, sp_nth(Ls.scan(List.append(&2, Sg.Seen, pre, e <> post)), List.length(&2, Sg.Seen, pre)))) == (sp_store_entry(n, e), Bool.and(sp_file_entry(n, e), sp_legacy_free(n, List.append(&2, Sg.Seen, pre, e <> post)))) : Bool & Bool}

law scan_one_location:
  for +es: List<&2, Sg.Seen>
  for +n: String
  {Bool.and(sp_has_store(n, Ls.scan(es)), sp_has_legacy(n, Ls.scan(es))) == False{} : Bool}

law scan_import_lists_storage:
  for +es: List<&2, Sg.Seen>
  for +s: String
  for shown: {sp_hidden(s) == False{} : Bool}
  {sp_has_store(s, Ls.scan(sp_imported(es, s))) == True{} : Bool}

law scan_import_keeps_others:
  for +es: List<&2, Sg.Seen>
  for +s: String
  for +n: String
  for ne: {LawsBase.text_same(s, n) == False{} : Bool}
  {sp_lists(n, Ls.scan(sp_imported(es, s))) == sp_lists(n, Ls.scan(es)) : Bool}

law scan_legacy_named:
  for +st: String
  for full: {String.is_empty(st) == False{} : Bool}
  for nd: {Bool.or(LawsBase.text_same(st, "."), LawsBase.text_same(st, "..")) == False{} : Bool}
  {Ls.scan([Sg.Seen{Sg.Utf{String.append(st, ".jsonl")}, Sg.KFile{}}]) == [Ls.PLegacy{st}] : List<&2, Ls.Pick>}

law scan_example:
  {Ls.scan([Sg.Seen{Sg.Utf{"durable-1"}, Sg.KDir{True{}}}, Sg.Seen{Sg.Utf{"legacy-1.jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{".x.import-1"}, Sg.KDir{True{}}}, Sg.Seen{Sg.Utf{"artifacts"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{"durable-1.jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{".jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{"..jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{"a.jsonl.jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{"a.jsonl"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{"x.JSONL"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{"link.jsonl"}, Sg.KOther{}}, Sg.Seen{Sg.Raw{}, Sg.KDir{True{}}}]) == [Ls.PStore{"durable-1"}, Ls.PLegacy{"legacy-1"}, Ls.PSkip{}, Ls.PSkip{}, Ls.PSkip{}, Ls.PSkip{}, Ls.PSkip{}, Ls.PSkip{}, Ls.PLegacy{"a"}, Ls.PSkip{}, Ls.PSkip{}, Ls.PSkip{}] : List<&2, Ls.Pick>}

law rows_each_once:
  for +os: List<&2, Ls.Obs>
  for +i: Nat
  {sp_count(i, sp_ats(Ls.rows(os))) == sp_count_listed(os, sp_seens(os), 0n, i) : Nat}

law rows_are_entries:
  for +os: List<&2, Ls.Obs>
  {sp_rows_ok(Ls.rows(os), Ls.scan(sp_seens(os)), os) == True{} : Bool}

law rows_newest_first:
  for +os: List<&2, Ls.Obs>
  {sp_sorted(Ls.rows(os)) == True{} : Bool}

law rows_ignore_unread:
  for +os: List<&2, Ls.Obs>
  {Ls.rows(sp_blank(os, sp_seens(os))) == Ls.rows(os) : List<&2, Ls.Row>}

law rows_example:
  {Ls.rows([Ls.Obs{Sg.Seen{Sg.Utf{"b"}, Sg.KDir{True{}}}, Some{"/p"}, [Sg.Time{10n, 0n}, Sg.Time{30n, 5n}, Sg.Time{20n, 0n}]}, Ls.Obs{Sg.Seen{Sg.Utf{"a"}, Sg.KDir{True{}}}, Some{"/p"}, [Sg.Time{30n, 5n}]}, Ls.Obs{Sg.Seen{Sg.Utf{"c.jsonl"}, Sg.KFile{}}, Some{"/q"}, [Sg.Time{40n, 0n}]}, Ls.Obs{Sg.Seen{Sg.Utf{"d"}, Sg.KDir{True{}}}, Some{""}, [Sg.Time{50n, 0n}]}, Ls.Obs{Sg.Seen{Sg.Utf{"e"}, Sg.KDir{True{}}}, None{}, [Sg.Time{50n, 0n}]}, Ls.Obs{Sg.Seen{Sg.Utf{"f"}, Sg.KDir{True{}}}, Some{"/x"}, []}, Ls.Obs{Sg.Seen{Sg.Utf{"c"}, Sg.KDir{False{}}}, None{}, []}, Ls.Obs{Sg.Seen{Sg.Utf{"g.jsonl"}, Sg.KFile{}}, Some{"/q"}, [Sg.Time{60n, 0n}]}]) == [Ls.Row{7n, Ls.PLegacy{"g"}, Sg.Time{60n, 0n}}, Ls.Row{1n, Ls.PStore{"a"}, Sg.Time{30n, 5n}}, Ls.Row{0n, Ls.PStore{"b"}, Sg.Time{30n, 5n}}] : List<&2, Ls.Row>}
