import Base
import ../../bend/ffi_path_policy.bend as FPp
import ../../bend/path_policy.bend as Pp
import ../../bend/tools.bend as Tl
import ../../bend/wire.bend as Wr
import ../../bend/wire_flat.bend as Fl
import ../base.bend as LawsBase

law path_real_has_no_link:
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  {Bool.or(Pp.Res.looped(Pp.real(ls, segs)), Pp.linkfree(ls, Pp.Res.at(Pp.real(ls, segs)))) == True{} : Bool}

law path_secret_wins:
  for +pol: Pp.Pol
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for hit: {Pp.any_under(Pp.Pol.secret(pol), Pp.Res.at(Pp.real(ls, segs))) == True{} : Bool}
  {Pp.class(pol, ls, segs) == Pp.Secret{} : Pp.Cls}

law path_inside_is_safe:
  for +pol: Pp.Pol
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for inside: {Pp.class(pol, ls, segs) == Pp.Inside{} : Pp.Cls}
  {Pp.safe(pol, Pp.real(ls, segs)) == True{} : Bool}

law path_ancestor_guarded:
  for +pol: Pp.Pol
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for anc: {Pp.any_ancestor(List.append(&2, List<&2, Nat>, Pp.entries(Pp.Pol.rules(pol)), Pp.Pol.secret(pol)), Pp.Res.at(Pp.real(ls, segs))) == True{} : Bool}
  {Pp.Cls.guarded(Pp.class(pol, ls, segs)) == True{} : Bool}

law path_judge_class:
  for +pol: Pp.Pol
  for +r: Pp.Res
  {Pp.Judged.cls(Pp.judge(pol, r)) == Pp.class_res(pol, r) : Pp.Cls}

law path_judge_holds:
  for +pol: Pp.Pol
  for +r: Pp.Res
  {Pp.Judged.holds(Pp.judge(pol, r)) == Bool.or(Pp.any_under(Pp.Pol.secret(pol), Pp.Res.at(r)), Pp.any_ancestor(Pp.Pol.secret(pol), Pp.Res.at(r))) : Bool}

law path_policy_ffi_request_round_trip:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +at: List<&2, Nat>
  for +l: Bool
  for +rest: String
  for h: {Bool.and(Bool.and(Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(ro))), LawsBase.wire_nats_fit(Fl.flat(ro))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(FPp.rules(ru)))), LawsBase.wire_nats_fit(Fl.flat(FPp.rules(ru))))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(se))), LawsBase.wire_nats_fit(Fl.flat(se)))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, at)), LawsBase.wire_nats_fit(at))) == True{} : Bool}
  {FPp.get_req(FPp.put_req(FPp.Req{Pp.Pol{ro, ru, se}, Pp.Res{at, l}}, rest)) == Wr.Got{FPp.Req{Pp.Pol{ro, ru, se}, Pp.Res{at, l}}, rest} : Wr.Dec<FPp.Req>}

law path_policy_ffi_answers:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +at: List<&2, Nat>
  for +l: Bool
  for h: {Bool.and(Bool.and(Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(ro))), LawsBase.wire_nats_fit(Fl.flat(ro))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(FPp.rules(ru)))), LawsBase.wire_nats_fit(Fl.flat(FPp.rules(ru))))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, Fl.flat(se))), LawsBase.wire_nats_fit(Fl.flat(se)))), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, at)), LawsBase.wire_nats_fit(at))) == True{} : Bool}
  {FPp.ffi(FPp.put_req(FPp.Req{Pp.Pol{ro, ru, se}, Pp.Res{at, l}}, "")) == FPp.put_judged(Pp.judge(Pp.Pol{ro, ru, se}, Pp.Res{at, l}), "") : String}

law path_policy_ffi_rejects_malformed:
  for +s: String
  for bad: {FPp.get_req(s) == Wr.Bad{} : Wr.Dec<FPp.Req>}
  {LawsBase.wire_opens_err(FPp.ffi(s)) == True{} : Bool}

law path_policy_ffi_rejects_left_over:
  for +s: String
  for +q: FPp.Req
  for +r: String
  for got: {FPp.get_req(s) == Wr.Got{q, r} : Wr.Dec<FPp.Req>}
  for more: {String.is_empty(r) == False{} : Bool}
  {LawsBase.wire_opens_err(FPp.ffi(s)) == True{} : Bool}

def pp_same(xs: List<&2, Nat>, ys: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      match ys:
        case Nil{}:
          True{}
        case y <> yr:
          False{}
    case x <> xr:
      match ys:
        case Nil{}:
          False{}
        case y <> yr:
          Bool.and(Nat.is_eq(x, y), pp_same(xr, yr))

def pp_link_at(ls: List<&2, Pp.Link>, +k: List<&2, Nat>) -> Bool:
  match ls:
    case Nil{}:
      False{}
    case l <> rest:
      match l:
        case Pp.Link{a, b, t}:
          Bool.or(pp_same(a, k), pp_link_at(rest, k))

def pp_linkfree(+ls: List<&2, Pp.Link>, at: List<&2, Nat>) -> Bool:
  match at:
    case Nil{}:
      True{}
    case +a <> +above:
      Bool.and(Bool.not(pp_link_at(ls, a <> above)), pp_linkfree(ls, above))

def pp_chain(n: Nat) -> List<&2, Pp.Link>:
  match n:
    case 0n:
      Nil{}
    case 1n++k:
      Pp.Link{[1n+k], True{}, [Tl.Name{k}]} <> pp_chain(k)

law path_real_reaches_no_link:
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  {Bool.or(Pp.Res.looped(Pp.real(ls, segs)), pp_linkfree(ls, Pp.Res.at(Pp.real(ls, segs)))) == True{} : Bool}

law path_real_links_example:
  {[Pp.real([Pp.Link{[1n], True{}, [Tl.Name{2n}]}], [Tl.Name{1n}, Tl.Name{3n}]), Pp.real([Pp.Link{[1n, 2n], False{}, [Tl.Name{4n}]}], [Tl.Name{2n}, Tl.Name{1n}]), Pp.real([Pp.Link{[1n], True{}, [Tl.Name{1n}]}], [Tl.Name{1n}]), Pp.real(pp_chain(40n), [Tl.Name{40n}]), Pp.real(pp_chain(41n), [Tl.Name{41n}])] == [Pp.Res{[3n, 2n], False{}}, Pp.Res{[4n, 2n], False{}}, Pp.Res{[1n], True{}}, Pp.Res{[0n], False{}}, Pp.Res{[1n], True{}}] : List<&2, Pp.Res>} & {pp_linkfree([Pp.Link{[1n], True{}, [Tl.Name{2n}]}], [3n, 1n]) == False{} : Bool}

law path_judge_secret_under:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se1: List<&2, List<&2, Nat>>
  for +s: List<&2, Nat>
  for +se2: List<&2, List<&2, Nat>>
  for +k: List<&2, Nat>
  for +l: Bool
  {Pp.Judged.cls(Pp.judge(Pp.Pol{ro, ru, List.append(&2, List<&2, Nat>, se1, s <> se2)}, Pp.Res{List.append(&2, Nat, k, s), l})) == Pp.Secret{} : Pp.Cls}

law path_judge_secret_has_entry:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +at: List<&2, Nat>
  for +l: Bool
  for sec: {Pp.Judged.cls(Pp.judge(Pp.Pol{ro, ru, se}, Pp.Res{at, l})) == Pp.Secret{} : Pp.Cls}
  exs se1: List<&2, List<&2, Nat>>
  exs s: List<&2, Nat>
  exs se2: List<&2, List<&2, Nat>>
  exs k: List<&2, Nat>
  {se == List.append(&2, List<&2, Nat>, se1, s <> se2) : List<&2, List<&2, Nat>>} & {at == List.append(&2, Nat, k, s) : List<&2, Nat>}

law path_holds_at_or_under_secret:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se1: List<&2, List<&2, Nat>>
  for +s: List<&2, Nat>
  for +se2: List<&2, List<&2, Nat>>
  for +k: List<&2, Nat>
  for +l: Bool
  {Pp.Judged.holds(Pp.judge(Pp.Pol{ro, ru, List.append(&2, List<&2, Nat>, se1, s <> se2)}, Pp.Res{List.append(&2, Nat, k, s), l})) == True{} : Bool}

law path_holds_above_secret:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se1: List<&2, List<&2, Nat>>
  for +m: Nat
  for +k: List<&2, Nat>
  for +at: List<&2, Nat>
  for +se2: List<&2, List<&2, Nat>>
  for +l: Bool
  {Pp.Judged.holds(Pp.judge(Pp.Pol{ro, ru, List.append(&2, List<&2, Nat>, se1, (m <> List.append(&2, Nat, k, at)) <> se2)}, Pp.Res{at, l})) == True{} : Bool}

law path_holds_only_with_secret:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +at: List<&2, Nat>
  for +l: Bool
  for holds: {Pp.Judged.holds(Pp.judge(Pp.Pol{ro, ru, se}, Pp.Res{at, l})) == True{} : Bool}
  exs se1: List<&2, List<&2, Nat>>
  exs s: List<&2, Nat>
  exs se2: List<&2, List<&2, Nat>>
  exs k1: List<&2, Nat>
  exs k2: List<&2, Nat>
  {se == List.append(&2, List<&2, Nat>, se1, s <> se2) : List<&2, List<&2, Nat>>} & {List.append(&2, Nat, k1, s) == List.append(&2, Nat, k2, at) : List<&2, Nat>}

law path_judge_guards_secret_ancestor:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se1: List<&2, List<&2, Nat>>
  for +m: Nat
  for +k: List<&2, Nat>
  for +at: List<&2, Nat>
  for +se2: List<&2, List<&2, Nat>>
  for +l: Bool
  {Pp.Cls.guarded(Pp.Judged.cls(Pp.judge(Pp.Pol{ro, ru, List.append(&2, List<&2, Nat>, se1, (m <> List.append(&2, Nat, k, at)) <> se2)}, Pp.Res{at, l}))) == True{} : Bool}

law path_judge_secret_example:
  {[Pp.judge(Pp.Pol{Nil{}, Nil{}, [[5n, 3n]]}, Pp.Res{[5n, 3n], False{}}), Pp.judge(Pp.Pol{Nil{}, Nil{}, [[5n, 3n]]}, Pp.Res{[3n], False{}}), Pp.judge(Pp.Pol{Nil{}, Nil{}, [[5n, 3n]]}, Pp.Res{[7n, 3n], False{}})] == [Pp.Judged{Pp.Secret{}, True{}}, Pp.Judged{Pp.Protected{}, True{}}, Pp.Judged{Pp.Outside{}, False{}}] : List<&2, Pp.Judged>}

def pp_flat_one(xs: List<&2, Nat>, rest: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      0n <> rest
    case x <> t:
      {1n+x : Nat} <> pp_flat_one(t, rest)

def pp_flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> t:
      pp_flat_one(xs, pp_flat(t))

def pp_rule(r: Pp.Rule) -> List<&2, Nat>:
  match r:
    case Pp.Tree{p}:
      0n <> p
    case Pp.Dir{p}:
      1n <> p
    case Pp.Named{n}:
      [2n, n]

def pp_rules(rs: List<&2, Pp.Rule>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      pp_rule(r) <> pp_rules(rest)

def pp_nats_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def pp_spell_req(q: FPp.Req, rest: String) -> String:
  match q:
    case FPp.Req{p, r}:
      match p r:
        case Pp.Pol{ro, ru, se} Pp.Res{at, l}:
          LawsBase.wire_spell_nats(pp_flat(ro), LawsBase.wire_spell_nats(pp_flat(pp_rules(ru)), LawsBase.wire_spell_nats(pp_flat(se), LawsBase.wire_spell_nats(at, Wr.put_bool(l, rest)))))

def pp_req_fits(q: FPp.Req) -> Bool:
  match q:
    case FPp.Req{p, r}:
      match p r:
        case Pp.Pol{ro, ru, se} Pp.Res{at, l}:
          Bool.and(Bool.and(Bool.and(pp_nats_fit(pp_flat(ro)), pp_nats_fit(pp_flat(pp_rules(ru)))), pp_nats_fit(pp_flat(se))), pp_nats_fit(at))

def pp_cls_tag(c: Pp.Cls) -> Nat:
  match c:
    case Pp.Inside{}:
      0n
    case Pp.Outside{}:
      1n
    case Pp.Protected{}:
      2n
    case Pp.Secret{}:
      3n

def pp_spell_answer(q: FPp.Req) -> String:
  match q:
    case FPp.Req{p, r}:
      match p r:
        case Pp.Pol{+ro, +ru, +se} Pp.Res{+at, +l}:
          Wr.put_nat(pp_cls_tag(Pp.Judged.cls(Pp.judge(Pp.Pol{ro, ru, se}, Pp.Res{at, l}))), Wr.put_bool(Pp.Judged.holds(Pp.judge(Pp.Pol{ro, ru, se}, Pp.Res{at, l})), ""))

law path_policy_ffi_answers_spelled:
  for +q: FPp.Req
  for fits: {pp_req_fits(q) == True{} : Bool}
  {FPp.ffi(pp_spell_req(q, "")) == pp_spell_answer(q) : String}

law path_policy_ffi_left_over_spelled:
  for +q: FPp.Req
  for fits: {pp_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FPp.ffi(pp_spell_req(q, SCon{c, t})) == Wr.err("path_policy: input left over") : String}

law path_policy_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FPp.ffi(s)) == False{} : Bool}
  exs q: FPp.Req
  {(s, (pp_req_fits(q), FPp.ffi(s))) == (pp_spell_req(q, ""), (True{}, pp_spell_answer(q))) : String & (Bool & String)}

law path_policy_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FPp.ffi(s), Wr.err("path_policy: malformed request")) == False{} : Bool}
  exs q: FPp.Req
  exs rest: String
  {(s, pp_req_fits(q)) == (pp_spell_req(q, rest), True{}) : String & Bool}

law path_policy_ffi_tags_example:
  {[FPp.ffi("2,2,0,0,0,1,1,F"), FPp.ffi("2,2,0,0,0,1,1,T"), FPp.ffi("0,0,0,1,1,F"), FPp.ffi("0,0,3,6,4,0,2,5,3,F"), FPp.ffi("0,0,3,6,4,0,1,3,F"), FPp.ffi("0,3,1,8,0,0,3,9,8,7,F"), FPp.ffi("0,3,2,8,0,0,3,9,8,7,F"), FPp.ffi("0,3,3,10,0,0,3,9,8,7,F"), FPp.ffi("0,2,4,0,0,0,F"), FPp.ffi("0,0,0,0,Fx")] == ["0,F", "1,F", "1,F", "3,T", "2,T", "2,F", "1,F", "2,F", Wr.err("path_policy: malformed request"), Wr.err("path_policy: input left over")] : List<&2, String>}

def pp_is_root(ps: List<&2, List<&2, Nat>>, +p: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case q <> rest:
      Bool.or(pp_same(q, p), pp_is_root(rest, p))

def pp_below_pick(hit: Bool, x: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match hit:
    case True{}:
      Nil{}
    case False{}:
      x <> rest

def pp_below_root(+ro: List<&2, List<&2, Nat>>, at: List<&2, Nat>) -> List<&2, Nat>:
  match at:
    case Nil{}:
      Nil{}
    case +x <> +r:
      pp_below_pick(pp_is_root(ro, x <> r), x, pp_below_root(ro, r))

def pp_entry_rule(tree: Bool, p: List<&2, Nat>) -> Pp.Rule:
  match tree:
    case True{}:
      Pp.Tree{p}
    case False{}:
      Pp.Dir{p}

law path_tree_rule_protects:
  for +ro: List<&2, List<&2, Nat>>
  for +ru1: List<&2, Pp.Rule>
  for +p: List<&2, Nat>
  for +ru2: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +k: List<&2, Nat>
  for +l: Bool
  for res: {Pp.real(ls, segs) == Pp.Res{List.append(&2, Nat, k, p), l} : Pp.Res}
  for ns: {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Tree{p} <> ru2), se}, ls, segs) != Pp.Secret{} : Pp.Cls}
  {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Tree{p} <> ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}

law path_dir_rule_protects:
  for +ro: List<&2, List<&2, Nat>>
  for +ru1: List<&2, Pp.Rule>
  for +p: List<&2, Nat>
  for +ru2: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +k: List<&2, Nat>
  for +l: Bool
  for one: {Nat.is_lt(List.length(&2, Nat, k), 2n) == True{} : Bool}
  for res: {Pp.real(ls, segs) == Pp.Res{List.append(&2, Nat, k, p), l} : Pp.Res}
  for ns: {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Dir{p} <> ru2), se}, ls, segs) != Pp.Secret{} : Pp.Cls}
  {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Dir{p} <> ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}

law path_named_rule_protects:
  for +ro: List<&2, List<&2, Nat>>
  for +ru1: List<&2, Pp.Rule>
  for +n: Nat
  for +ru2: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for +l: Bool
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  for res: {Pp.real(ls, segs) == Pp.Res{at, l} : Pp.Res}
  for named: {pp_below_root(ro, at) == List.append(&2, Nat, xs, n <> ys) : List<&2, Nat>}
  for ns: {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Named{n} <> ru2), se}, ls, segs) != Pp.Secret{} : Pp.Cls}
  {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, Pp.Named{n} <> ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}

law path_entry_ancestor_protects:
  for +ro: List<&2, List<&2, Nat>>
  for +ru1: List<&2, Pp.Rule>
  for +tree: Bool
  for +m: Nat
  for +k: List<&2, Nat>
  for +ru2: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for +l: Bool
  for res: {Pp.real(ls, segs) == Pp.Res{at, l} : Pp.Res}
  for ns: {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, pp_entry_rule(tree, m <> List.append(&2, Nat, k, at)) <> ru2), se}, ls, segs) != Pp.Secret{} : Pp.Cls}
  {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, pp_entry_rule(tree, m <> List.append(&2, Nat, k, at)) <> ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}

law path_protected_has_cause:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for +l: Bool
  for res: {Pp.real(ls, segs) == Pp.Res{at, l} : Pp.Res}
  for tree: @ru1: List<&2, Pp.Rule> -> @p: List<&2, Nat> -> @ru2: List<&2, Pp.Rule> -> @k: List<&2, Nat> -> {ru == List.append(&2, Pp.Rule, ru1, Pp.Tree{p} <> ru2) : List<&2, Pp.Rule>} -> {at == List.append(&2, Nat, k, p) : List<&2, Nat>} -> Empty
  for dir: @ru1: List<&2, Pp.Rule> -> @p: List<&2, Nat> -> @ru2: List<&2, Pp.Rule> -> @k: List<&2, Nat> -> {ru == List.append(&2, Pp.Rule, ru1, Pp.Dir{p} <> ru2) : List<&2, Pp.Rule>} -> {at == List.append(&2, Nat, k, p) : List<&2, Nat>} -> {Nat.is_lt(List.length(&2, Nat, k), 2n) == True{} : Bool} -> Empty
  for named: @ru1: List<&2, Pp.Rule> -> @n: Nat -> @ru2: List<&2, Pp.Rule> -> @xs: List<&2, Nat> -> @ys: List<&2, Nat> -> {ru == List.append(&2, Pp.Rule, ru1, Pp.Named{n} <> ru2) : List<&2, Pp.Rule>} -> {pp_below_root(ro, at) == List.append(&2, Nat, xs, n <> ys) : List<&2, Nat>} -> Empty
  for entry: @ru1: List<&2, Pp.Rule> -> @t: Bool -> @m: Nat -> @k: List<&2, Nat> -> @ru2: List<&2, Pp.Rule> -> {ru == List.append(&2, Pp.Rule, ru1, pp_entry_rule(t, m <> List.append(&2, Nat, k, at)) <> ru2) : List<&2, Pp.Rule>} -> Empty
  for secret: @se1: List<&2, List<&2, Nat>> -> @m: Nat -> @k: List<&2, Nat> -> @se2: List<&2, List<&2, Nat>> -> {se == List.append(&2, List<&2, Nat>, se1, (m <> List.append(&2, Nat, k, at)) <> se2) : List<&2, List<&2, Nat>>} -> Empty
  {Pp.class(Pp.Pol{ro, ru, se}, ls, segs) != Pp.Protected{} : Pp.Cls}

law path_root_inside:
  for +ro1: List<&2, List<&2, Nat>>
  for +q: List<&2, Nat>
  for +ro2: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +k: List<&2, Nat>
  for res: {Pp.real(ls, segs) == Pp.Res{List.append(&2, Nat, k, q), False{}} : Pp.Res}
  for np: {Pp.class(Pp.Pol{List.append(&2, List<&2, Nat>, ro1, q <> ro2), ru, se}, ls, segs) != Pp.Protected{} : Pp.Cls}
  for ns: {Pp.class(Pp.Pol{List.append(&2, List<&2, Nat>, ro1, q <> ro2), ru, se}, ls, segs) != Pp.Secret{} : Pp.Cls}
  {Pp.class(Pp.Pol{List.append(&2, List<&2, Nat>, ro1, q <> ro2), ru, se}, ls, segs) == Pp.Inside{} : Pp.Cls}

law path_inside_needs_root:
  for +ro: List<&2, List<&2, Nat>>
  for +ru: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for +l: Bool
  for res: {Pp.real(ls, segs) == Pp.Res{at, l} : Pp.Res}
  for inside: {Pp.class(Pp.Pol{ro, ru, se}, ls, segs) == Pp.Inside{} : Pp.Cls}
  exs ro1: List<&2, List<&2, Nat>>
  exs q: List<&2, Nat>
  exs ro2: List<&2, List<&2, Nat>>
  exs k: List<&2, Nat>
  {ro == List.append(&2, List<&2, Nat>, ro1, q <> ro2) : List<&2, List<&2, Nat>>} & {at == List.append(&2, Nat, k, q) : List<&2, Nat>}

law path_looped_never_inside:
  for +pol: Pp.Pol
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for res: {Pp.real(ls, segs) == Pp.Res{at, True{}} : Pp.Res}
  {Pp.class(pol, ls, segs) != Pp.Inside{} : Pp.Cls}

law path_rule_never_unprotects:
  for +ro: List<&2, List<&2, Nat>>
  for +ru1: List<&2, Pp.Rule>
  for +r: Pp.Rule
  for +ru2: List<&2, Pp.Rule>
  for +se: List<&2, List<&2, Nat>>
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for prot: {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}
  {Pp.class(Pp.Pol{ro, List.append(&2, Pp.Rule, ru1, r <> ru2), se}, ls, segs) == Pp.Protected{} : Pp.Cls}

law path_judge_class_example:
  {[Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], Nil{}, Nil{}}, Pp.Res{[2n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], Nil{}, Nil{}}, Pp.Res{[2n, 1n], True{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{Nil{}, Nil{}, Nil{}}, Pp.Res{[2n, 3n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], Nil{}, [[4n, 1n]]}, Pp.Res{[7n, 4n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], Nil{}, [[4n, 1n]]}, Pp.Res{[1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], [Pp.Dir{[1n]}], Nil{}}, Pp.Res{[2n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], [Pp.Dir{[1n]}], Nil{}}, Pp.Res{[3n, 2n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], [Pp.Tree{[6n, 1n]}], Nil{}}, Pp.Res{[1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n]], [Pp.Tree{[6n, 1n]}], Nil{}}, Pp.Res{[8n, 6n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n], [2n, 1n]], [Pp.Named{2n}], Nil{}}, Pp.Res{[5n, 2n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n], [2n, 1n]], [Pp.Named{2n}], Nil{}}, Pp.Res{[2n, 5n, 1n], False{}})), Pp.Judged.cls(Pp.judge(Pp.Pol{[[1n], [2n, 1n]], [Pp.Named{2n}], Nil{}}, Pp.Res{[2n, 1n], False{}}))] == [Pp.Inside{}, Pp.Outside{}, Pp.Outside{}, Pp.Secret{}, Pp.Protected{}, Pp.Protected{}, Pp.Inside{}, Pp.Protected{}, Pp.Protected{}, Pp.Inside{}, Pp.Protected{}, Pp.Inside{}] : List<&2, Pp.Cls>}

def pp_link_from(abs: Bool, p: List<&2, Tl.Seg>) -> List<&2, Tl.Seg>:
  match abs:
    case True{}:
      Nil{}
    case False{}:
      p

def pp_names(xs: List<&2, Nat>) -> List<&2, Tl.Seg>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      Tl.Name{x} <> pp_names(rest)

law path_real_here_stays:
  for +ls: List<&2, Pp.Link>
  for +p: List<&2, Tl.Seg>
  for +r: List<&2, Tl.Seg>
  {Pp.real(ls, List.append(&2, Tl.Seg, p, Tl.Here{} <> r)) == Pp.real(ls, List.append(&2, Tl.Seg, p, r)) : Pp.Res}

law path_real_up_cancels_name:
  for +ls: List<&2, Pp.Link>
  for +p: List<&2, Tl.Seg>
  for +n: Nat
  for +r: List<&2, Tl.Seg>
  for +at: List<&2, Nat>
  for +l: Bool
  for reach: {Pp.real(ls, p) == Pp.Res{at, l} : Pp.Res}
  for plain: {pp_link_at(ls, n <> at) == False{} : Bool}
  {Pp.real(ls, List.append(&2, Tl.Seg, p, Tl.Name{n} <> Tl.Up{} <> r)) == Pp.real(ls, List.append(&2, Tl.Seg, p, r)) : Pp.Res}

law path_real_up_at_root:
  for +ls: List<&2, Pp.Link>
  for +p: List<&2, Tl.Seg>
  for +r: List<&2, Tl.Seg>
  for +l: Bool
  for reach: {Pp.real(ls, p) == Pp.Res{Nil{}, l} : Pp.Res}
  {Pp.real(ls, List.append(&2, Tl.Seg, p, Tl.Up{} <> r)) == Pp.real(ls, List.append(&2, Tl.Seg, p, r)) : Pp.Res}

law path_real_link_followed:
  for +ls1: List<&2, Pp.Link>
  for +n: Nat
  for +at: List<&2, Nat>
  for +abs: Bool
  for +to: List<&2, Tl.Seg>
  for +ls2: List<&2, Pp.Link>
  for +p: List<&2, Tl.Seg>
  for +r: List<&2, Tl.Seg>
  for +x: List<&2, Nat>
  for first: {pp_link_at(ls1, n <> at) == False{} : Bool}
  for reach: {Pp.real(List.append(&2, Pp.Link, ls1, Pp.Link{n <> at, abs, to} <> ls2), p) == Pp.Res{at, False{}} : Pp.Res}
  for ok: {Pp.real(List.append(&2, Pp.Link, ls1, Pp.Link{n <> at, abs, to} <> ls2), List.append(&2, Tl.Seg, p, Tl.Name{n} <> r)) == Pp.Res{x, False{}} : Pp.Res}
  {Pp.real(List.append(&2, Pp.Link, ls1, Pp.Link{n <> at, abs, to} <> ls2), List.append(&2, Tl.Seg, pp_link_from(abs, p), List.append(&2, Tl.Seg, to, r))) == Pp.Res{x, False{}} : Pp.Res}

law path_real_chain_within:
  for +k: Nat
  for le: {Nat.is_le(k, 40n) == True{} : Bool}
  {Pp.real(pp_chain(k), [Tl.Name{k}]) == Pp.Res{[0n], False{}} : Pp.Res}

law path_real_chain_past:
  for +j: Nat
  {Pp.real(pp_chain(Nat.add(41n, j)), [Tl.Name{Nat.add(41n, j)}]) == Pp.Res{[1n+j], True{}} : Pp.Res}

law path_real_no_link_never_loops:
  for +segs: List<&2, Tl.Seg>
  {Pp.Res.looped(Pp.real(Nil{}, segs)) == False{} : Bool}

law path_real_names_resolve:
  for +xs: List<&2, Nat>
  {Pp.real(Nil{}, pp_names(xs)) == Pp.Res{List.reverse(&2, Nat, xs), False{}} : Pp.Res}

law path_real_dots_example:
  {[Pp.real(Nil{}, [Tl.Name{3n}, Tl.Name{7n}, Tl.Up{}, Tl.Name{5n}]), Pp.real(Nil{}, [Tl.Name{3n}, Tl.Name{5n}, Tl.Up{}, Tl.Name{7n}]), Pp.real(Nil{}, [Tl.Up{}, Tl.Name{1n}, Tl.Here{}, Tl.Name{2n}]), Pp.real([Pp.Link{[3n, 2n, 1n], False{}, [Tl.Up{}, Tl.Name{4n}]}], [Tl.Name{1n}, Tl.Name{2n}, Tl.Name{3n}, Tl.Name{5n}]), Pp.real([Pp.Link{[2n, 1n], True{}, [Tl.Name{9n}, Tl.Name{8n}]}], [Tl.Name{1n}, Tl.Name{2n}, Tl.Up{}, Tl.Name{6n}]), Pp.real([Pp.Link{[1n], False{}, [Tl.Here{}, Tl.Name{3n}, Tl.Up{}, Tl.Name{4n}]}], [Tl.Name{1n}, Tl.Name{7n}])] == [Pp.Res{[5n, 3n], False{}}, Pp.Res{[7n, 3n], False{}}, Pp.Res{[2n, 1n], False{}}, Pp.Res{[5n, 4n, 1n], False{}}, Pp.Res{[6n, 9n], False{}}, Pp.Res{[7n, 4n], False{}}] : List<&2, Pp.Res>} & {[Pp.class(Pp.Pol{[[3n]], Nil{}, [[5n, 3n]]}, Nil{}, [Tl.Name{3n}, Tl.Name{7n}, Tl.Up{}, Tl.Name{5n}]), Pp.class(Pp.Pol{[[3n]], Nil{}, [[5n, 3n]]}, Nil{}, [Tl.Name{3n}, Tl.Name{5n}, Tl.Up{}, Tl.Name{7n}])] == [Pp.Secret{}, Pp.Inside{}] : List<&2, Pp.Cls>}

law path_safe_is_inside:
  for +pol: Pp.Pol
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  for safe: {Pp.safe(pol, Pp.real(ls, segs)) == True{} : Bool}
  {Pp.class(pol, ls, segs) == Pp.Inside{} : Pp.Cls}

law path_class_example:
  {[Pp.class(Pp.Pol{[[3n]], [Pp.Tree{[9n, 3n]}], Nil{}}, Nil{}, [Tl.Name{3n}, Tl.Name{9n}]), Pp.class(Pp.Pol{[[3n]], [Pp.Tree{[9n, 3n]}], Nil{}}, Nil{}, [Tl.Name{3n}, Tl.Name{9n}, Tl.Name{1n}]), Pp.class(Pp.Pol{[[3n]], [Pp.Tree{[9n, 3n]}], Nil{}}, Nil{}, [Tl.Name{3n}, Tl.Name{7n}])] == [Pp.Protected{}, Pp.Protected{}, Pp.Inside{}] : List<&2, Pp.Cls>} & {[Pp.safe(Pp.Pol{[[3n]], [Pp.Tree{[9n, 3n]}], Nil{}}, Pp.Res{[9n, 3n], False{}}), Pp.safe(Pp.Pol{[[3n]], [Pp.Tree{[9n, 3n]}], Nil{}}, Pp.Res{[7n, 3n], False{}})] == [False{}, True{}] : List<&2, Bool>}
