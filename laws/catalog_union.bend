import Base
import ../bend/catalog_union.bend as CU
import ../bend/ffi_catalog_union.bend as FCu
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law union_hides_nothing:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  {CU.has(CU.union(bs, cs), k) == Bool.or(CU.has(bs, k), CU.has(cs, k)) : Bool}

law union_lists_each_model_once:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for ub: {Nat.is_le(CU.count(bs, k), 1n) == True{} : Bool}
  for uc: {Nat.is_le(CU.count(cs, k), 1n) == True{} : Bool}
  {Nat.is_le(CU.count(CU.union(bs, cs), k), 1n) == True{} : Bool}

law union_bundled_only:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +b: CU.Ent
  for hb: {CU.find(bs, k) == Some{b} : Maybe<&2, CU.Ent>}
  for hc: {CU.find(cs, k) == None{} : Maybe<&2, CU.Ent>}
  {CU.find(CU.union(bs, cs), k) == Some{b} : Maybe<&2, CU.Ent>}

law union_compiled_only:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +c: CU.Ent
  for hb: {CU.find(bs, k) == None{} : Maybe<&2, CU.Ent>}
  for hc: {CU.find(cs, k) == Some{c} : Maybe<&2, CU.Ent>}
  {CU.find(CU.union(bs, cs), k) == Some{c} : Maybe<&2, CU.Ent>}

law union_both_keeps_bundled:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +b: CU.Ent
  for +c: CU.Ent
  for +f: CU.Fld
  for +v: Nat
  for hb: {CU.find(bs, k) == Some{b} : Maybe<&2, CU.Ent>}
  for hc: {CU.find(cs, k) == Some{c} : Maybe<&2, CU.Ent>}
  for hv: {CU.Ent.opt(b, f) == Some{v} : Maybe<&2, Nat>}
  {CU.slot(CU.find(CU.union(bs, cs), k), f) == Some{CU.Slot{CU.Ent.key(b), CU.Ent.api(b), CU.Ent.data(b), Some{v}}} : Maybe<&2, CU.Slot>}

law union_both_fills_from_compiled:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +b: CU.Ent
  for +c: CU.Ent
  for +f: CU.Fld
  for hb: {CU.find(bs, k) == Some{b} : Maybe<&2, CU.Ent>}
  for hc: {CU.find(cs, k) == Some{c} : Maybe<&2, CU.Ent>}
  for hn: {CU.Ent.opt(b, f) == None{} : Maybe<&2, Nat>}
  for ha: {Nat.is_eq(CU.Ent.api(b), CU.Ent.api(c)) == True{} : Bool}
  {CU.slot(CU.find(CU.union(bs, cs), k), f) == Some{CU.Slot{CU.Ent.key(b), CU.Ent.api(b), CU.Ent.data(b), CU.Ent.opt(c, f)}} : Maybe<&2, CU.Slot>}

law union_both_other_api:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +b: CU.Ent
  for +c: CU.Ent
  for +f: CU.Fld
  for hb: {CU.find(bs, k) == Some{b} : Maybe<&2, CU.Ent>}
  for hc: {CU.find(cs, k) == Some{c} : Maybe<&2, CU.Ent>}
  for hn: {CU.Ent.opt(b, f) == None{} : Maybe<&2, Nat>}
  for ha: {Nat.is_eq(CU.Ent.api(b), CU.Ent.api(c)) == False{} : Bool}
  {CU.slot(CU.find(CU.union(bs, cs), k), f) == Some{CU.Slot{CU.Ent.key(b), CU.Ent.api(b), CU.Ent.data(b), None{}}} : Maybe<&2, CU.Slot>}

law union_fields_example:
  {[CU.Ent.opt(CU.Ent{0n, 0n, 0n, Some{1n}, Some{2n}, Some{3n}, Some{4n}}, CU.Tlm{}), CU.Ent.opt(CU.Ent{0n, 0n, 0n, Some{1n}, Some{2n}, Some{3n}, Some{4n}}, CU.Compat{}), CU.Ent.opt(CU.Ent{0n, 0n, 0n, Some{1n}, Some{2n}, Some{3n}, Some{4n}}, CU.Featured{}), CU.Ent.opt(CU.Ent{0n, 0n, 0n, Some{1n}, Some{2n}, Some{3n}, Some{4n}}, CU.Headers{})] == [Some{1n}, Some{2n}, Some{3n}, Some{4n}] : List<&2, Maybe<&2, Nat>>}

law union_fast:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  {CU.fast(bs, cs) == CU.union(bs, cs) : List<&2, CU.Ent>}

law union_order_free:
  for +k: Nat
  for +xs: List<&2, CU.Ent>
  for +xs2: List<&2, CU.Ent>
  for +ys: List<&2, CU.Ent>
  for +ys2: List<&2, CU.Ent>
  for sx: {CU.find(xs, k) == CU.find(xs2, k) : Maybe<&2, CU.Ent>}
  for sy: {CU.find(ys, k) == CU.find(ys2, k) : Maybe<&2, CU.Ent>}
  {CU.find(CU.read(CU.Cat{CU.Bundled{}, xs}, CU.Cat{CU.Compiled{}, ys}), k) == CU.find(CU.read(CU.Cat{CU.Compiled{}, ys2}, CU.Cat{CU.Bundled{}, xs2}), k) : Maybe<&2, CU.Ent>}

def cu_keys(xs: List<&2, CU.Ent>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case CU.Ent{k, a, d, t, c, f, h} <> rest:
      k <> cu_keys(rest)

def cu_kad(xs: List<&2, CU.Ent>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case CU.Ent{k, a, d, t, c, f, h} <> rest:
      k <> a <> d <> cu_kad(rest)

def cu_in(ks: List<&2, Nat>, +k: Nat) -> Bool:
  match ks:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Nat.is_eq(x, k), cu_in(rest, k))

def cu_bump(hit: Bool, n: Nat) -> Nat:
  match hit:
    case True{}:
      1n+n
    case False{}:
      n

def cu_times(ks: List<&2, Nat>, +k: Nat) -> Nat:
  match ks:
    case Nil{}:
      0n
    case x <> rest:
      cu_bump(Nat.is_eq(x, k), cu_times(rest, k))

def cu_sel(keep: Bool, x: CU.Ent, rest: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  match keep:
    case True{}:
      x <> rest
    case False{}:
      rest

def cu_select(m: List<&2, Bool>, xs: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  match m:
    case Nil{}:
      Nil{}
    case keep <> mr:
      match xs:
        case Nil{}:
          Nil{}
        case x <> rest:
          cu_sel(keep, x, cu_select(mr, rest))

law union_nil_compiled:
  for +bs: List<&2, CU.Ent>
  {CU.union(bs, Nil{}) == bs : List<&2, CU.Ent>}

law union_nil_bundled:
  for +cs: List<&2, CU.Ent>
  {CU.union(Nil{}, cs) == cs : List<&2, CU.Ent>}

law union_head_is_bundle:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  {cu_kad(List.take(&2, CU.Ent, CU.union(bs, cs), List.length(&2, CU.Ent, bs))) == cu_kad(bs) : List<&2, Nat>}

law union_tail_in_compiled_order:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  exs m: List<&2, Bool>
  {cu_select(m, cs) == List.drop(&2, CU.Ent, CU.union(bs, cs), List.length(&2, CU.Ent, bs)) : List<&2, CU.Ent>}

law union_tail_lacks_bundled:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for hb: {cu_in(cu_keys(bs), k) == True{} : Bool}
  {cu_times(cu_keys(List.drop(&2, CU.Ent, CU.union(bs, cs), List.length(&2, CU.Ent, bs))), k) == 0n : Nat}

law union_tail_keeps_compiled_only:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for hb: {cu_in(cu_keys(bs), k) == False{} : Bool}
  {cu_times(cu_keys(List.drop(&2, CU.Ent, CU.union(bs, cs), List.length(&2, CU.Ent, bs))), k) == cu_times(cu_keys(cs), k) : Nat}

law union_at_bundled_alone:
  for +bp: List<&2, CU.Ent>
  for +bq: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +k: Nat
  for +a: Nat
  for +d: Nat
  for +t: Maybe<&2, Nat>
  for +cm: Maybe<&2, Nat>
  for +ft: Maybe<&2, Nat>
  for +hd: Maybe<&2, Nat>
  for hc: {cu_in(cu_keys(cs), k) == False{} : Bool}
  {List.get(&2, CU.Ent, CU.union(List.append(&2, CU.Ent, bp, CU.Ent{k, a, d, t, cm, ft, hd} <> bq), cs), List.length(&2, CU.Ent, bp)) == Some{CU.Ent{k, a, d, t, cm, ft, hd}} : Maybe<&2, CU.Ent>}

law union_at_both_same_api:
  for +bp: List<&2, CU.Ent>
  for +bq: List<&2, CU.Ent>
  for +cp: List<&2, CU.Ent>
  for +cq: List<&2, CU.Ent>
  for +k: Nat
  for +a: Nat
  for +d: Nat
  for +t: Maybe<&2, Nat>
  for +cm: Maybe<&2, Nat>
  for +ft: Maybe<&2, Nat>
  for +hd: Maybe<&2, Nat>
  for +cd: Nat
  for +ct: Maybe<&2, Nat>
  for +cc: Maybe<&2, Nat>
  for +cf: Maybe<&2, Nat>
  for +ch: Maybe<&2, Nat>
  for hp: {cu_in(cu_keys(cp), k) == False{} : Bool}
  {List.get(&2, CU.Ent, CU.union(List.append(&2, CU.Ent, bp, CU.Ent{k, a, d, t, cm, ft, hd} <> bq), List.append(&2, CU.Ent, cp, CU.Ent{k, a, cd, ct, cc, cf, ch} <> cq)), List.length(&2, CU.Ent, bp)) == Some{CU.Ent{k, a, d, Maybe.or(&2, Nat, t, ct), Maybe.or(&2, Nat, cm, cc), Maybe.or(&2, Nat, ft, cf), Maybe.or(&2, Nat, hd, ch)}} : Maybe<&2, CU.Ent>}

law union_at_both_apis_differ:
  for +bp: List<&2, CU.Ent>
  for +bq: List<&2, CU.Ent>
  for +cp: List<&2, CU.Ent>
  for +cq: List<&2, CU.Ent>
  for +k: Nat
  for +a: Nat
  for +d: Nat
  for +t: Maybe<&2, Nat>
  for +cm: Maybe<&2, Nat>
  for +ft: Maybe<&2, Nat>
  for +hd: Maybe<&2, Nat>
  for +ca: Nat
  for +cd: Nat
  for +ct: Maybe<&2, Nat>
  for +cc: Maybe<&2, Nat>
  for +cf: Maybe<&2, Nat>
  for +ch: Maybe<&2, Nat>
  for hp: {cu_in(cu_keys(cp), k) == False{} : Bool}
  for ha: {Nat.is_eq(a, ca) == False{} : Bool}
  {List.get(&2, CU.Ent, CU.union(List.append(&2, CU.Ent, bp, CU.Ent{k, a, d, t, cm, ft, hd} <> bq), List.append(&2, CU.Ent, cp, CU.Ent{k, ca, cd, ct, cc, cf, ch} <> cq)), List.length(&2, CU.Ent, bp)) == Some{CU.Ent{k, a, d, t, cm, ft, hd}} : Maybe<&2, CU.Ent>}

law catalog_union_ffi_request_round_trip:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for +rest: String
  for h: {Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, FCu.ents(bs))), LawsBase.wire_nats_fit(FCu.ents(bs))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, FCu.ents(cs))), LawsBase.wire_nats_fit(FCu.ents(cs)))) == True{} : Bool}
  {FCu.get_req(FCu.put_req(FCu.Req{bs, cs}, rest)) == Wr.Got{FCu.Req{bs, cs}, rest} : Wr.Dec<FCu.Req>}

law catalog_union_ffi_answers:
  for +bs: List<&2, CU.Ent>
  for +cs: List<&2, CU.Ent>
  for h: {Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, FCu.ents(bs))), LawsBase.wire_nats_fit(FCu.ents(bs))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, FCu.ents(cs))), LawsBase.wire_nats_fit(FCu.ents(cs)))) == True{} : Bool}
  {FCu.ffi(FCu.put_req(FCu.Req{bs, cs}, "")) == FCu.put_ns(FCu.ents(CU.fast(bs, cs)), "") : String}

law catalog_union_ffi_rejects_malformed:
  for +s: String
  for bad: {FCu.get_req(s) == Wr.Bad{} : Wr.Dec<FCu.Req>}
  {LawsBase.wire_opens_err(FCu.ffi(s)) == True{} : Bool}

law catalog_union_ffi_rejects_left_over:
  for +s: String
  for +q: FCu.Req
  for +r: String
  for got: {FCu.get_req(s) == Wr.Got{q, r} : Wr.Dec<FCu.Req>}
  for more: {String.is_empty(r) == False{} : Bool}
  {LawsBase.wire_opens_err(FCu.ffi(s)) == True{} : Bool}

def cu_opt(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{v}:
      1n+v

def cu_ents(es: List<&2, CU.Ent>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case CU.Ent{k, a, d, t, c, f, h} <> rest:
      k <> a <> d <> cu_opt(t) <> cu_opt(c) <> cu_opt(f) <> cu_opt(h) <> cu_ents(rest)

def cu_spell_req(q: FCu.Req, rest: String) -> String:
  match q:
    case FCu.Req{b, c}:
      LawsBase.wire_spell_nats(cu_ents(b), LawsBase.wire_spell_nats(cu_ents(c), rest))

def cu_req_fits(q: FCu.Req) -> Bool:
  match q:
    case FCu.Req{b, c}:
      +eb = cu_ents(b)
      +ec = cu_ents(c)
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, eb)), LawsBase.wire_nats_fit(eb)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ec)), LawsBase.wire_nats_fit(ec)))

def cu_spell_answer(q: FCu.Req) -> String:
  match q:
    case FCu.Req{+b, +c}:
      LawsBase.wire_spell_nats(cu_ents(CU.union(b, c)), "")

law catalog_union_ffi_answers_spelled:
  for +q: FCu.Req
  for fits: {cu_req_fits(q) == True{} : Bool}
  {FCu.ffi(cu_spell_req(q, "")) == cu_spell_answer(q) : String}

law catalog_union_ffi_left_over_spelled:
  for +q: FCu.Req
  for fits: {cu_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FCu.ffi(cu_spell_req(q, SCon{c, t})) == Wr.err("catalog_union: input left over") : String}

law catalog_union_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCu.ffi(s)) == False{} : Bool}
  exs q: FCu.Req
  {(s, (cu_req_fits(q), FCu.ffi(s))) == (cu_spell_req(q, ""), (True{}, cu_spell_answer(q))) : String & (Bool & String)}

law catalog_union_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FCu.ffi(s), Wr.err("catalog_union: malformed request")) == False{} : Bool}
  exs q: FCu.Req
  exs rest: String
  {(s, cu_req_fits(q)) == (cu_spell_req(q, rest), True{}) : String & Bool}

law catalog_union_ffi_tags_example:
  {[FCu.ffi("7,0,0,0,1,0,0,0,0,"), FCu.ffi("7,0,0,0,0,0,0,0,7,0,0,1,2,0,0,0,"), FCu.ffi("7,0,0,0,0,0,0,0,7,0,1,1,2,0,0,0,"), FCu.ffi("0,7,1,0,0,0,1,0,0,"), FCu.ffi("7,0,0,0,0,0,0,0,7,1,0,1,0,0,0,0,"), FCu.ffi("6,0,0,0,0,0,0,0,"), FCu.ffi("0,1,0,"), FCu.ffi("0,"), FCu.ffi("0,0,x")] == ["7,0,0,0,1,0,0,0,", "7,0,0,0,2,0,0,0,", "7,0,0,0,0,0,0,0,", "7,1,0,0,0,1,0,0,", "14,0,0,0,0,0,0,0,1,0,1,0,0,0,0,", Wr.err("catalog_union: malformed request"), Wr.err("catalog_union: malformed request"), Wr.err("catalog_union: malformed request"), Wr.err("catalog_union: input left over")] : List<&2, String>}

def cu_sp_pick(b: Bool, e: CU.Ent, r: Maybe<&2, CU.Ent>) -> Maybe<&2, CU.Ent>:
  match b:
    case True{}:
      Some{e}
    case False{}:
      r

def cu_sp_key(e: CU.Ent) -> Nat:
  match e:
    case CU.Ent{k, a, d, t, c, f, h}:
      k

def cu_sp_find(xs: List<&2, CU.Ent>, +k: Nat) -> Maybe<&2, CU.Ent>:
  match xs:
    case Nil{}:
      None{}
    case +e <> rest:
      cu_sp_pick(Nat.is_eq(cu_sp_key(e), k), e, cu_sp_find(rest, k))

def cu_sp_fill(o: Maybe<&2, Nat>, c: Maybe<&2, Nat>, same: Bool) -> Maybe<&2, Nat>:
  match o:
    case Some{v}:
      Some{v}
    case None{}:
      match same:
        case True{}:
          c
        case False{}:
          None{}

def cu_sp_merge(b: CU.Ent, c: CU.Ent) -> CU.Ent:
  match b c:
    case CU.Ent{bk, +ba, bd, bt, bc, bf, bh} CU.Ent{ck, +ca, cd, ct, cc, cf, ch}:
      +same = Nat.is_eq(ba, ca)
      CU.Ent{bk, ba, bd, cu_sp_fill(bt, ct, same), cu_sp_fill(bc, cc, same), cu_sp_fill(bf, cf, same), cu_sp_fill(bh, ch, same)}

def cu_sp_with(b: CU.Ent, m: Maybe<&2, CU.Ent>) -> CU.Ent:
  match m:
    case None{}:
      b
    case Some{c}:
      cu_sp_merge(b, c)

def cu_sp_bundled(bs: List<&2, CU.Ent>, +cs: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  match bs:
    case Nil{}:
      Nil{}
    case +b <> rest:
      cu_sp_with(b, cu_sp_find(cs, cu_sp_key(b))) <> cu_sp_bundled(rest, cs)

def cu_sp_keep(seen: Bool, c: CU.Ent, r: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  match seen:
    case True{}:
      r
    case False{}:
      c <> r

def cu_sp_extra(cs: List<&2, CU.Ent>, +bs: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  match cs:
    case Nil{}:
      Nil{}
    case +c <> rest:
      cu_sp_keep(Maybe.is_some(&2, CU.Ent, cu_sp_find(bs, cu_sp_key(c))), c, cu_sp_extra(rest, bs))

def cu_sp_union(+bs: List<&2, CU.Ent>, +cs: List<&2, CU.Ent>) -> List<&2, CU.Ent>:
  List.append(&2, CU.Ent, cu_sp_bundled(bs, cs), cu_sp_extra(cs, bs))

def cu_sp_opt(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{v}:
      1n+v

def cu_sp_opt_of(n: Nat) -> Maybe<&2, Nat>:
  match n:
    case 0n:
      None{}
    case 1n+v:
      Some{v}

def cu_sp_ents(es: List<&2, CU.Ent>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case CU.Ent{k, a, d, t, c, f, h} <> rest:
      k <> a <> d <> cu_sp_opt(t) <> cu_sp_opt(c) <> cu_sp_opt(f) <> cu_sp_opt(h) <> cu_sp_ents(rest)

def cu_sp_ents_of.cons(e: CU.Ent, m: Maybe<&2, List<&2, CU.Ent>>) -> Maybe<&2, List<&2, CU.Ent>>:
  match m:
    case None{}:
      None{}
    case Some{es}:
      Some{e <> es}

def cu_sp_ents_of(ns: List<&2, Nat>) -> Maybe<&2, List<&2, CU.Ent>>:
  match ns:
    case Nil{}:
      Some{Nil{}}
    case k <> n1:
      match n1:
        case Nil{}:
          None{}
        case a <> n2:
          match n2:
            case Nil{}:
              None{}
            case d <> n3:
              match n3:
                case Nil{}:
                  None{}
                case t <> n4:
                  match n4:
                    case Nil{}:
                      None{}
                    case c <> n5:
                      match n5:
                        case Nil{}:
                          None{}
                        case f <> n6:
                          match n6:
                            case Nil{}:
                              None{}
                            case h <> rest:
                              cu_sp_ents_of.cons(CU.Ent{k, a, d, cu_sp_opt_of(t), cu_sp_opt_of(c), cu_sp_opt_of(f), cu_sp_opt_of(h)}, cu_sp_ents_of(rest))

def cu_sp_read.both(mb: Maybe<&2, List<&2, CU.Ent>>, mc: Maybe<&2, List<&2, CU.Ent>>, s: String) -> Wr.Dec<FCu.Req>:
  match mb:
    case None{}:
      Wr.Bad{}
    case Some{b}:
      match mc:
        case None{}:
          Wr.Bad{}
        case Some{c}:
          Wr.Got{FCu.Req{b, c}, s}

def cu_sp_read.c(b: List<&2, Nat>, r: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<FCu.Req>:
  match r:
    case Wr.Got{c, s}:
      cu_sp_read.both(cu_sp_ents_of(b), cu_sp_ents_of(c), s)
    case Wr.Bad{}:
      Wr.Bad{}

def cu_sp_read.b(r: Wr.Dec<List<&2, Nat>>) -> Wr.Dec<FCu.Req>:
  match r:
    case Wr.Got{b, s}:
      cu_sp_read.c(b, Wr.get_list(~Nat, ~Wr.get_nat, s))
    case Wr.Bad{}:
      Wr.Bad{}

def cu_sp_read(s: String) -> Wr.Dec<FCu.Req>:
  cu_sp_read.b(Wr.get_list(~Nat, ~Wr.get_nat, s))

def cu_sp.end(whole: Bool, q: FCu.Req) -> String:
  match whole:
    case True{}:
      match q:
        case FCu.Req{b, c}:
          Wr.put_list(~Nat, ~Wr.put_nat, cu_sp_ents(cu_sp_union(b, c)), "")
    case False{}:
      Wr.err("catalog_union: input left over")

def cu_sp.run(r: Wr.Dec<FCu.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      cu_sp.end(Wr.end(s), q)
    case Wr.Bad{}:
      Wr.err("catalog_union: malformed request")

def cu_spec(s: String) -> String:
  cu_sp.run(cu_sp_read(s))

law catalog_union_ffi_exact:
  for +s: String
  {FCu.ffi(s) == cu_spec(s) : String}
