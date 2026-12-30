import Base
import ../../bend/cvar.bend as Cv

def spec_id(d: Cv.Decl) -> Nat:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      i

def spec_ty(d: Cv.Decl) -> Cv.Ty:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      t

def spec_init(d: Cv.Decl) -> Cv.Val:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      v

def spec_local(d: Cv.Decl) -> Bool:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      match c:
        case Cv.Global{}:
          False{}
        case Cv.Local{}:
          True{}

def spec_flag(d: Cv.Decl, f: Cv.Flag) -> Bool:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      match f:
        case Cv.Persist{}:
          p
        case Cv.Replicate{}:
          r

def spec_typed(v: Cv.Val, t: Cv.Ty) -> Bool:
  match v:
    case Cv.VNat{n}:
      match t:
        case Cv.TNat{}:
          True{}
        case Cv.TBool{}:
          False{}
    case Cv.VBool{b}:
      match t:
        case Cv.TNat{}:
          False{}
        case Cv.TBool{}:
          True{}

def spec_good(d: Cv.Decl) -> Bool:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      spec_typed(v, t)

def spec_bid(s: Cv.Bind) -> Nat:
  match s:
    case Cv.Bind{i, v}:
      i

def spec_bval(s: Cv.Bind) -> Cv.Val:
  match s:
    case Cv.Bind{i, v}:
      v

def spec_no_id(ds: List<&2, Cv.Decl>, +x: Nat) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case d <> rest:
      Bool.and(Bool.not(Nat.is_eq(spec_id(d), x)), spec_no_id(rest, x))

law cvar_find_first:
  for +pre: List<&2, Cv.Decl>
  for +d: Cv.Decl
  for +post: List<&2, Cv.Decl>
  for fresh: {spec_no_id(pre, spec_id(d)) == True{} : Bool}
  {Cv.find(List.append(&2, Cv.Decl, pre, d <> post), spec_id(d)) == Some{d} : Maybe<&2, Cv.Decl>}

law cvar_find_absent:
  for +ds: List<&2, Cv.Decl>
  for +x: Nat
  for none: {spec_no_id(ds, x) == True{} : Bool}
  {Cv.find(ds, x) == None{} : Maybe<&2, Cv.Decl>}

def spec_counts.at(m: Maybe<&2, Cv.Decl>, l: Cv.Layer, v: Cv.Val) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+d}:
      match l:
        case Cv.Config{}:
          spec_typed(v, spec_ty(d))
        case Cv.Agent{}:
          Bool.and(spec_typed(v, spec_ty(d)), spec_local(d))

def spec_counts(+ds: List<&2, Cv.Decl>, l: Cv.Layer, +s: Cv.Bind) -> Bool:
  spec_counts.at(Cv.find(ds, spec_bid(s)), l, spec_bval(s))

type LSet is Data:
  LSet{layer: Cv.Layer, set: Cv.Bind}

def spec_tag(+l: Cv.Layer, ss: List<&2, Cv.Bind>) -> List<&2, LSet>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      LSet{l, s} <> spec_tag(l, rest)

def spec_flat_fam(fam: List<&2, Cv.Ag>) -> List<&2, LSet>:
  match fam:
    case Nil{}:
      Nil{}
    case Cv.Ag{p, s} <> rest:
      List.append(&2, LSet, spec_tag(Cv.Agent{}, p), List.append(&2, LSet, spec_tag(Cv.Agent{}, s), spec_flat_fam(rest)))

def spec_flat(cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>) -> List<&2, LSet>:
  List.append(&2, LSet, spec_tag(Cv.Config{}, cfg), spec_flat_fam(fam))

def spec_latest.or(later: Maybe<&2, Cv.Val>, here: Bool, v: Cv.Val) -> Maybe<&2, Cv.Val>:
  match later:
    case Some{w}:
      Some{w}
    case None{}:
      match here:
        case True{}:
          Some{v}
        case False{}:
          None{}

def spec_latest.at(ls: LSet, later: Maybe<&2, Cv.Val>, +ds: List<&2, Cv.Decl>, +x: Nat) -> Maybe<&2, Cv.Val>:
  match ls:
    case LSet{l, +s}:
      spec_latest.or(later, Bool.and(Nat.is_eq(spec_bid(s), x), spec_counts(ds, l, s)), spec_bval(s))

def spec_latest(ts: List<&2, LSet>, +ds: List<&2, Cv.Decl>, +x: Nat) -> Maybe<&2, Cv.Val>:
  match ts:
    case Nil{}:
      None{}
    case t <> rest:
      spec_latest.at(t, spec_latest(rest, ds, x), ds, x)

law cvar_layered_last:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +x: Nat
  {Cv.layered(ds, cfg, fam, x) == spec_latest(spec_flat(cfg, fam), ds, x) : Maybe<&2, Cv.Val>}

def spec_value.at(m: Maybe<&2, Cv.Decl>, l: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match m:
    case None{}:
      None{}
    case Some{d}:
      Some{Maybe.default(&2, Cv.Val, l, spec_init(d))}

law cvar_value_from_layers:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +x: Nat
  {Cv.value(ds, cfg, fam, x) == spec_value.at(Cv.find(ds, x), Cv.layered(ds, cfg, fam, x)) : Maybe<&2, Cv.Val>}

def spec_ck_fine(c: Cv.Check) -> Bool:
  match c:
    case Cv.CkUndeclared{}:
      False{}
    case Cv.CkGlobal{}:
      False{}
    case Cv.CkType{}:
      False{}
    case Cv.CkFine{}:
      True{}

def spec_ck_undeclared(c: Cv.Check) -> Bool:
  match c:
    case Cv.CkUndeclared{}:
      True{}
    case Cv.CkGlobal{}:
      False{}
    case Cv.CkType{}:
      False{}
    case Cv.CkFine{}:
      False{}

def spec_ck_global(c: Cv.Check) -> Bool:
  match c:
    case Cv.CkUndeclared{}:
      False{}
    case Cv.CkGlobal{}:
      True{}
    case Cv.CkType{}:
      False{}
    case Cv.CkFine{}:
      False{}

def spec_one_cfg(l: Cv.Layer, s: Cv.Bind) -> List<&2, Cv.Bind>:
  match l:
    case Cv.Config{}:
      [s]
    case Cv.Agent{}:
      Nil{}

def spec_one_fam(l: Cv.Layer, s: Cv.Bind) -> List<&2, Cv.Ag>:
  match l:
    case Cv.Config{}:
      Nil{}
    case Cv.Agent{}:
      [Cv.Ag{Nil{}, [s]}]

def spec_global_in(l: Cv.Layer, m: Maybe<&2, Cv.Decl>) -> Bool:
  match l:
    case Cv.Config{}:
      False{}
    case Cv.Agent{}:
      match m:
        case None{}:
          False{}
        case Some{d}:
          Bool.not(spec_local(d))

law cvar_check_fine:
  for +ds: List<&2, Cv.Decl>
  for +l: Cv.Layer
  for +s: Cv.Bind
  {spec_ck_fine(Cv.check(ds, l, s)) == Maybe.is_some(&2, Cv.Val, Cv.layered(ds, spec_one_cfg(l, s), spec_one_fam(l, s), spec_bid(s))) : Bool}

law cvar_check_undeclared:
  for +ds: List<&2, Cv.Decl>
  for l: Cv.Layer
  for +s: Cv.Bind
  {spec_ck_undeclared(Cv.check(ds, l, s)) == Bool.not(Maybe.is_some(&2, Cv.Decl, Cv.find(ds, spec_bid(s)))) : Bool}

law cvar_check_global:
  for +ds: List<&2, Cv.Decl>
  for +l: Cv.Layer
  for +s: Cv.Bind
  {spec_ck_global(Cv.check(ds, l, s)) == spec_global_in(l, Cv.find(ds, spec_bid(s))) : Bool}

law cvar_tog_undeclared:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for l: Cv.Layer
  for +x: Nat
  for none: {Cv.find(ds, x) == None{} : Maybe<&2, Cv.Decl>}
  {Cv.tog(ds, cfg, fam, l, x) == Cv.TgUndeclared{} : Cv.Tog}

law cvar_tog_global:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +x: Nat
  for +d: Cv.Decl
  for found: {Cv.find(ds, x) == Some{d} : Maybe<&2, Cv.Decl>}
  for global: {spec_local(d) == False{} : Bool}
  {Cv.tog(ds, cfg, fam, Cv.Agent{}, x) == Cv.TgGlobal{} : Cv.Tog}

law cvar_tog_flips:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +l: Cv.Layer
  for +x: Nat
  for +b: Bool
  for allowed: {spec_global_in(l, Cv.find(ds, x)) == False{} : Bool}
  for val: {Cv.value(ds, cfg, fam, x) == Some{Cv.VBool{b}} : Maybe<&2, Cv.Val>}
  {Cv.tog(ds, cfg, fam, l, x) == Cv.TgFlip{Cv.Bind{x, Cv.VBool{Bool.not(b)}}} : Cv.Tog}

law cvar_tog_not_bool:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +l: Cv.Layer
  for +x: Nat
  for +n: Nat
  for allowed: {spec_global_in(l, Cv.find(ds, x)) == False{} : Bool}
  for val: {Cv.value(ds, cfg, fam, x) == Some{Cv.VNat{n}} : Maybe<&2, Cv.Val>}
  {Cv.tog(ds, cfg, fam, l, x) == Cv.TgNotBool{} : Cv.Tog}

def spec_has_flag(m: Maybe<&2, Cv.Decl>, f: Cv.Flag) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{d}:
      spec_flag(d, f)

def spec_keep_if(ok: Bool, s: Cv.Bind) -> List<&2, Cv.Bind>:
  match ok:
    case True{}:
      [s]
    case False{}:
      Nil{}

law cvar_written_append:
  for +a: List<&2, Cv.Bind>
  for +b: List<&2, Cv.Bind>
  for +ds: List<&2, Cv.Decl>
  for +f: Cv.Flag
  {Cv.written(List.append(&2, Cv.Bind, a, b), ds, f) == List.append(&2, Cv.Bind, Cv.written(a, ds, f), Cv.written(b, ds, f)) : List<&2, Cv.Bind>}

law cvar_written_one:
  for +s: Cv.Bind
  for +ds: List<&2, Cv.Decl>
  for +f: Cv.Flag
  {Cv.written([s], ds, f) == spec_keep_if(Bool.and(spec_has_flag(Cv.find(ds, spec_bid(s)), f), spec_ck_fine(Cv.check(ds, Cv.Agent{}, s))), s) : List<&2, Cv.Bind>}

def spec_doc_src.pick(local: Bool, merged: List<&2, Cv.Bind>, global: List<&2, Cv.Bind>) -> List<&2, Cv.Bind>:
  match local:
    case True{}:
      merged
    case False{}:
      global

def spec_doc_src(m: Maybe<&2, Cv.Decl>, merged: List<&2, Cv.Bind>, global: List<&2, Cv.Bind>) -> List<&2, Cv.Bind>:
  match m:
    case None{}:
      Nil{}
    case Some{d}:
      spec_doc_src.pick(spec_local(d), merged, global)

def spec_drop_nat.pick(hit: Bool, y: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match hit:
    case True{}:
      rest
    case False{}:
      y <> rest

def spec_drop_nat(xs: List<&2, Nat>, +x: Nat) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case +y <> rest:
      spec_drop_nat.pick(Nat.is_eq(x, y), y, spec_drop_nat(rest, x))

def spec_first_ids(ds: List<&2, Cv.Decl>) -> List<&2, Nat>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> rest:
      +i = spec_id(d)
      i <> spec_drop_nat(spec_first_ids(rest), i)

def spec_doc_one(x: Nat, m: Maybe<&2, Cv.Val>, rest: List<&2, Cv.Bind>) -> List<&2, Cv.Bind>:
  match m:
    case None{}:
      rest
    case Some{v}:
      Cv.Bind{x, v} <> rest

def spec_doc_of(+ds: List<&2, Cv.Decl>, +merged: List<&2, Cv.Bind>, +global: List<&2, Cv.Bind>, xs: List<&2, Nat>) -> List<&2, Cv.Bind>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> rest:
      spec_doc_one(x, Cv.layered(ds, spec_doc_src(Cv.find(ds, x), merged, global), Nil{}, x), spec_doc_of(ds, merged, global, rest))

law cvar_document_per_cvar:
  for +ds: List<&2, Cv.Decl>
  for +merged: List<&2, Cv.Bind>
  for +global: List<&2, Cv.Bind>
  {Cv.document(ds, merged, global) == spec_doc_of(ds, merged, global, spec_first_ids(ds)) : List<&2, Cv.Bind>}

def spec_sets_of.pick(hit: Bool, s: Cv.Bind, rest: List<&2, Cv.Bind>) -> List<&2, Cv.Bind>:
  match hit:
    case True{}:
      s <> rest
    case False{}:
      rest

def spec_sets_of(ss: List<&2, Cv.Bind>, +x: Nat) -> List<&2, Cv.Bind>:
  match ss:
    case Nil{}:
      Nil{}
    case Cv.Bind{+i, +v} <> rest:
      spec_sets_of.pick(Nat.is_eq(i, x), Cv.Bind{i, v}, spec_sets_of(rest, x))

law cvar_cfg_written_reads_back:
  for +ds: List<&2, Cv.Decl>
  for +doc: List<&2, Cv.Bind>
  for +g: List<&2, Cv.Bind>
  for +p: List<&2, Cv.Bind>
  for +x: Nat
  for +v: Cv.Val
  for once: {spec_sets_of(g, x) == [Cv.Bind{x, v}] : List<&2, Cv.Bind>}
  for ok: {Cv.valid(ds, Cv.Config{}, Cv.Bind{x, v}) == True{} : Bool}
  for quiet: {Cv.layer(p, ds, Cv.Config{}, x, None{}) == None{} : Maybe<&2, Cv.Val>}
  {Cv.layered(ds, Cv.stores(doc, g, p), Nil{}, x) == Some{v} : Maybe<&2, Cv.Val>}

law cvar_cfg_written_keeps_others:
  for +ds: List<&2, Cv.Decl>
  for +doc: List<&2, Cv.Bind>
  for +g: List<&2, Cv.Bind>
  for +g2: List<&2, Cv.Bind>
  for +p: List<&2, Cv.Bind>
  for +y: Nat
  for same: {spec_sets_of(g2, y) == spec_sets_of(g, y) : List<&2, Cv.Bind>}
  {Cv.layered(ds, Cv.stores(doc, g2, p), Nil{}, y) == Cv.layered(ds, Cv.stores(doc, g, p), Nil{}, y) : Maybe<&2, Cv.Val>}

law cvar_cfg_project_wins:
  for +ds: List<&2, Cv.Decl>
  for +doc: List<&2, Cv.Bind>
  for +g: List<&2, Cv.Bind>
  for +p: List<&2, Cv.Bind>
  for +x: Nat
  for +w: Cv.Val
  for set: {Cv.layer(p, ds, Cv.Config{}, x, None{}) == Some{w} : Maybe<&2, Cv.Val>}
  {Cv.layered(ds, Cv.stores(doc, g, p), Nil{}, x) == Some{w} : Maybe<&2, Cv.Val>}

law cvar_save_once:
  for +g: List<&2, Cv.Bind>
  for +x: Nat
  for +v: Cv.Val
  {spec_sets_of(Cv.save(g, Cv.Bind{x, v}), x) == [Cv.Bind{x, v}] : List<&2, Cv.Bind>}

law cvar_save_example:
  {(spec_sets_of([Cv.Bind{1n, Cv.VBool{True{}}}, Cv.Bind{0n, Cv.VNat{3n}}], 0n), Cv.layered([Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, True{}, True{}, Cv.VNat{0n}}], Cv.stores([Cv.Bind{0n, Cv.VNat{1n}}], [Cv.Bind{1n, Cv.VBool{True{}}}, Cv.Bind{0n, Cv.VNat{3n}}], Nil{}), Nil{}, 0n)) == ([Cv.Bind{0n, Cv.VNat{3n}}], Some{Cv.VNat{3n}}) : List<&2, Cv.Bind> & Maybe<&2, Cv.Val>} & {Cv.layered([Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, True{}, True{}, Cv.VNat{0n}}], Cv.stores([Cv.Bind{0n, Cv.VNat{3n}}], [Cv.Bind{0n, Cv.VNat{2n}}], Nil{}), Nil{}, 0n) == Some{Cv.VNat{2n}} : Maybe<&2, Cv.Val>}

law cvar_save_keeps_others:
  for +ds: List<&2, Cv.Decl>
  for +doc: List<&2, Cv.Bind>
  for +g: List<&2, Cv.Bind>
  for +p: List<&2, Cv.Bind>
  for +x: Nat
  for +v: Cv.Val
  for +y: Nat
  for +ne: {Nat.is_eq(x, y) == False{} : Bool}
  {Cv.layered(ds, Cv.stores(doc, Cv.save(g, Cv.Bind{x, v}), p), Nil{}, y) == Cv.layered(ds, Cv.stores(doc, g, p), Nil{}, y) : Maybe<&2, Cv.Val>}

def spec_find.pick(hit: Bool, d: Cv.Decl, r: Maybe<&2, Cv.Decl>) -> Maybe<&2, Cv.Decl>:
  match hit:
    case True{}:
      Some{d}
    case False{}:
      r

def spec_find(ds: List<&2, Cv.Decl>, +x: Nat) -> Maybe<&2, Cv.Decl>:
  match ds:
    case Nil{}:
      None{}
    case +d <> rest:
      spec_find.pick(Nat.is_eq(spec_id(d), x), d, spec_find(rest, x))

def spec_flag.at(m: Maybe<&2, Cv.Decl>, f: Cv.Flag) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{d}:
      spec_flag(d, f)

def spec_all_flag(ss: List<&2, Cv.Bind>, +ds: List<&2, Cv.Decl>, +f: Cv.Flag) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case Cv.Bind{i, v} <> rest:
      Bool.and(spec_flag.at(spec_find(ds, i), f), spec_all_flag(rest, ds, f))

def spec_all_typed(ds: List<&2, Cv.Decl>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case +d <> rest:
      Bool.and(spec_typed(spec_init(d), spec_ty(d)), spec_all_typed(rest))

def spec_plain(cs: List<&2, Cv.Cmd>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> rest:
      match c:
        case Cv.CSet{i, v}:
          spec_plain(rest)
        case Cv.CToggle{i}:
          spec_plain(rest)
        case Cv.CRun{n}:
          False{}
        case Cv.CGone{n}:
          False{}

def spec_exp_plain(e: Cv.Exp) -> Bool:
  match e:
    case Cv.Flat{cs}:
      spec_plain(cs)
    case Cv.Cycle{n}:
      True{}
    case Cv.Unknown{n}:
      True{}

def spec_typed_at(m: Maybe<&2, Cv.Decl>, v: Maybe<&2, Cv.Val>) -> Bool:
  match m:
    case None{}:
      match v:
        case None{}:
          True{}
        case Some{y}:
          False{}
    case Some{d}:
      match v:
        case None{}:
          False{}
        case Some{y}:
          spec_typed(y, spec_ty(d))

def spec_ids(ds: List<&2, Cv.Decl>) -> List<&2, Nat>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> rest:
      spec_id(d) <> spec_ids(rest)

def spec_mem(+x: Nat, ys: List<&2, Nat>) -> Bool:
  match ys:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), spec_mem(x, rest))

def spec_unique(ds: List<&2, Cv.Decl>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case +d <> +rest:
      Bool.and(Bool.not(spec_mem(spec_id(d), spec_ids(rest))), spec_unique(rest))

law cvar_terms_exact:
  for +ds: List<&2, Cv.Decl>
  for m: Maybe<&2, Cv.Decl>
  for v: Maybe<&2, Cv.Val>
  for ss: List<&2, Cv.Bind>
  for +es: List<&2, Cv.Decl>
  for +f: Cv.Flag
  for e: Cv.Exp
  {Cv.unique(ds) == spec_unique(ds) : Bool} & {Cv.all_typed(ds) == spec_all_typed(ds) : Bool} & {Cv.typed.at(m, v) == spec_typed_at(m, v) : Bool} & {Cv.all_flag(ss, es, f) == spec_all_flag(ss, es, f) : Bool} & {Cv.Exp.plain(e) == spec_exp_plain(e) : Bool}

def spec_tog.flip(x: Nat, m: Maybe<&2, Cv.Val>) -> Cv.Tog:
  match m:
    case None{}:
      Cv.TgNotBool{}
    case Some{v}:
      match v:
        case Cv.VNat{n}:
          Cv.TgNotBool{}
        case Cv.VBool{b}:
          Cv.TgFlip{Cv.Bind{x, Cv.VBool{Bool.not(b)}}}

def spec_last.pick(ok: Bool, v: Cv.Val, cur: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match ok:
    case True{}:
      Some{v}
    case False{}:
      cur

def spec_valid.agent(local: Bool, ok: Bool) -> Bool:
  match local:
    case True{}:
      ok
    case False{}:
      False{}

def spec_valid.at(m: Maybe<&2, Cv.Decl>, l: Cv.Layer, v: Cv.Val) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{+d}:
      match l:
        case Cv.Config{}:
          spec_typed(v, spec_ty(d))
        case Cv.Agent{}:
          spec_valid.agent(spec_local(d), spec_typed(v, spec_ty(d)))

def spec_valid(+ds: List<&2, Cv.Decl>, l: Cv.Layer, s: Cv.Bind) -> Bool:
  match s:
    case Cv.Bind{i, v}:
      spec_valid.at(spec_find(ds, i), l, v)

def spec_last(ss: List<&2, Cv.Bind>, +ds: List<&2, Cv.Decl>, +l: Cv.Layer, +x: Nat, cur: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match ss:
    case Nil{}:
      cur
    case Cv.Bind{+i, +v} <> rest:
      spec_last(rest, ds, l, x, spec_last.pick(Bool.and(Nat.is_eq(i, x), spec_valid(ds, l, Cv.Bind{i, v})), v, cur))

def spec_agents(fam: List<&2, Cv.Ag>, +ds: List<&2, Cv.Decl>, +x: Nat, cur: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match fam:
    case Nil{}:
      cur
    case Cv.Ag{p, s} <> rest:
      spec_agents(rest, ds, x, spec_last(s, ds, Cv.Agent{}, x, spec_last(p, ds, Cv.Agent{}, x, cur)))

def spec_layered(+ds: List<&2, Cv.Decl>, cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>, +x: Nat) -> Maybe<&2, Cv.Val>:
  spec_agents(fam, ds, x, spec_last(cfg, ds, Cv.Config{}, x, None{}))

def spec_value(+ds: List<&2, Cv.Decl>, cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>, +x: Nat) -> Maybe<&2, Cv.Val>:
  spec_value.at(spec_find(ds, x), spec_layered(ds, cfg, fam, x))

def spec_tog.agent(local: Bool, +ds: List<&2, Cv.Decl>, cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>, +x: Nat) -> Cv.Tog:
  match local:
    case True{}:
      spec_tog.flip(x, spec_value(ds, cfg, fam, x))
    case False{}:
      Cv.TgGlobal{}

def spec_tog.at(m: Maybe<&2, Cv.Decl>, l: Cv.Layer, +ds: List<&2, Cv.Decl>, cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>, +x: Nat) -> Cv.Tog:
  match m:
    case None{}:
      Cv.TgUndeclared{}
    case Some{d}:
      match l:
        case Cv.Config{}:
          spec_tog.flip(x, spec_value(ds, cfg, fam, x))
        case Cv.Agent{}:
          spec_tog.agent(spec_local(d), ds, cfg, fam, x)

def spec_tog(+ds: List<&2, Cv.Decl>, cfg: List<&2, Cv.Bind>, fam: List<&2, Cv.Ag>, l: Cv.Layer, +x: Nat) -> Cv.Tog:
  spec_tog.at(spec_find(ds, x), l, ds, cfg, fam, x)
