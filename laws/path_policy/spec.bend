import Base
import ../../bend/ffi_path_policy.bend as FPp
import ../../bend/path_policy.bend as Pp
import ../../bend/tools.bend as Tl
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def pp_same(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} y <> yr:
      False{}
    case x <> xr Nil{}:
      False{}
    case x <> xr y <> yr:
      Bool.and(Nat.is_eq(x, y), pp_same(xr, yr))

def pp_in(+p: List<&2, Nat>, ps: List<&2, List<&2, Nat>>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case q <> rest:
      Bool.or(pp_same(p, q), pp_in(p, rest))

def pp_lineage(at: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  match at:
    case Nil{}:
      [Nil{}]
    case +x <> +r:
      (x <> r) <> pp_lineage(r)

def pp_under_any(ps: List<&2, List<&2, Nat>>, +at: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(pp_in(p, pp_lineage(at)), pp_under_any(rest, at))

def pp_above_any(ps: List<&2, List<&2, Nat>>, +at: List<&2, Nat>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case +p <> rest:
      Bool.or(Bool.and(pp_in(at, pp_lineage(p)), Bool.not(pp_same(at, p))), pp_above_any(rest, at))

def pp_entries(rs: List<&2, Pp.Rule>) -> List<&2, List<&2, Nat>>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      match r:
        case Pp.Tree{p}:
          p <> pp_entries(rest)
        case Pp.Dir{p}:
          p <> pp_entries(rest)
        case Pp.Named{n}:
          pp_entries(rest)

def pp_below.at(root: Bool, x: Nat, names: List<&2, Nat>) -> List<&2, Nat>:
  match root:
    case True{}:
      Nil{}
    case False{}:
      x <> names

def pp_below(+roots: List<&2, List<&2, Nat>>, at: List<&2, Nat>) -> List<&2, Nat>:
  match at:
    case Nil{}:
      Nil{}
    case +x <> +r:
      pp_below.at(pp_in(x <> r, roots), x, pp_below(roots, r))

def pp_has(ns: List<&2, Nat>, +n: Nat) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case m <> rest:
      Bool.or(Nat.is_eq(m, n), pp_has(rest, n))

def pp_parent_is(at: List<&2, Nat>, +p: List<&2, Nat>) -> Bool:
  match at:
    case Nil{}:
      False{}
    case x <> r:
      pp_same(r, p)

def pp_covers(r: Pp.Rule, +at: List<&2, Nat>, +low: List<&2, Nat>) -> Bool:
  match r:
    case Pp.Tree{p}:
      pp_in(p, pp_lineage(at))
    case Pp.Dir{+p}:
      Bool.or(pp_same(at, p), pp_parent_is(at, p))
    case Pp.Named{n}:
      pp_has(low, n)

def pp_covers_any(rs: List<&2, Pp.Rule>, +at: List<&2, Nat>, +low: List<&2, Nat>) -> Bool:
  match rs:
    case Nil{}:
      False{}
    case r <> rest:
      Bool.or(pp_covers(r, at, low), pp_covers_any(rest, at, low))

def pp_pick(sec: Bool, prot: Bool, ins: Bool, looped: Bool) -> Pp.Cls:
  match sec:
    case True{}:
      Pp.Secret{}
    case False{}:
      match prot:
        case True{}:
          Pp.Protected{}
        case False{}:
          match ins:
            case True{}:
              match looped:
                case True{}:
                  Pp.Outside{}
                case False{}:
                  Pp.Inside{}
            case False{}:
              Pp.Outside{}

def pp_class(pol: Pp.Pol, r: Pp.Res) -> Pp.Cls:
  match pol r:
    case Pp.Pol{+ro, +ru, +se} Pp.Res{+at, l}:
      pp_pick(pp_under_any(se, at), Bool.or(pp_covers_any(ru, at, pp_below(ro, at)), pp_above_any(List.append(&2, List<&2, Nat>, pp_entries(ru), se), at)), pp_under_any(ro, at), l)

def pp_holds(pol: Pp.Pol, +at: List<&2, Nat>) -> Bool:
  match pol:
    case Pp.Pol{ro, ru, +se}:
      Bool.or(pp_under_any(se, at), pp_above_any(se, at))

law path_class_spec:
  for +pol: Pp.Pol
  for +r: Pp.Res
  {Pp.class_res(pol, r) == pp_class(pol, r) : Pp.Cls}

law path_holds_spec:
  for +pol: Pp.Pol
  for +at: List<&2, Nat>
  {Pp.holds_at(pol, at) == pp_holds(pol, at) : Bool}

def pp_link_pick(hit: Bool, l: Pp.Link, rest: Maybe<&2, Pp.Link>) -> Maybe<&2, Pp.Link>:
  match hit:
    case True{}:
      Some{l}
    case False{}:
      rest

def pp_link_at(ls: List<&2, Pp.Link>, +at: List<&2, Nat>) -> Maybe<&2, Pp.Link>:
  match ls:
    case Nil{}:
      None{}
    case l <> rest:
      match l:
        case Pp.Link{+la, abs, to}:
          pp_link_pick(pp_same(la, at), Pp.Link{la, abs, to}, pp_link_at(rest, at))

def pp_parent(at: List<&2, Nat>) -> List<&2, Nat>:
  match at:
    case Nil{}:
      Nil{}
    case x <> r:
      r

def pp_hop(m: Maybe<&2, Pp.Link>, followed: Pp.Res, stepped: Pp.Res) -> Pp.Res:
  match m:
    case None{}:
      stepped
    case Some{l}:
      followed

def pp_hop_segs(m: Maybe<&2, Pp.Link>, rest: List<&2, Tl.Seg>) -> List<&2, Tl.Seg>:
  match m:
    case None{}:
      rest
    case Some{l}:
      match l:
        case Pp.Link{la, abs, to}:
          List.append(&2, Tl.Seg, to, rest)

def pp_hop_from(m: Maybe<&2, Pp.Link>, dir: List<&2, Nat>) -> List<&2, Nat>:
  match m:
    case None{}:
      dir
    case Some{l}:
      match l:
        case Pp.Link{la, abs, to}:
          match abs:
            case True{}:
              Nil{}
            case False{}:
              dir

def pp_resolve(+fuel: Nat, segs: List<&2, Tl.Seg>, +ls: List<&2, Pp.Link>, +at: List<&2, Nat>, +looped: Bool) -> Pp.Res:
  match fuel:
    case 0n:
      match segs:
        case Nil{}:
          Pp.Res{at, looped}
        case s <> rest:
          match s:
            case Tl.Name{+n}:
              pp_resolve(0n, rest, ls, n <> at, Bool.or(looped, Maybe.is_some(&2, Pp.Link, pp_link_at(ls, n <> at))))
            case Tl.Up{}:
              pp_resolve(0n, rest, ls, pp_parent(at), looped)
            case Tl.Here{}:
              pp_resolve(0n, rest, ls, at, looped)
    case 1n+f:
      match segs:
        case Nil{}:
          Pp.Res{at, looped}
        case s <> +rest:
          match s:
            case Tl.Name{+n}:
              +m = pp_link_at(ls, n <> at)
              pp_hop(m, pp_resolve(f, pp_hop_segs(m, rest), ls, pp_hop_from(m, at), looped), pp_resolve(1n+f, rest, ls, n <> at, looped))
            case Tl.Up{}:
              pp_resolve(1n+f, rest, ls, pp_parent(at), looped)
            case Tl.Here{}:
              pp_resolve(1n+f, rest, ls, at, looped)

def pp_real(+ls: List<&2, Pp.Link>, segs: List<&2, Tl.Seg>) -> Pp.Res:
  pp_resolve(40n, segs, ls, Nil{}, False{})

law path_real_spec:
  for +ls: List<&2, Pp.Link>
  for +segs: List<&2, Tl.Seg>
  {Pp.real(ls, segs) == pp_real(ls, segs) : Pp.Res}

def pp_read_mark(c: Pp.Cls) -> List<&2, Nat>:
  match c:
    case Pp.Inside{}:
      Nil{}
    case Pp.Outside{}:
      Nil{}
    case Pp.Protected{}:
      Nil{}
    case Pp.Secret{}:
      [6n]

def pp_write_mark(c: Pp.Cls) -> List<&2, Nat>:
  match c:
    case Pp.Inside{}:
      Nil{}
    case Pp.Outside{}:
      [4n]
    case Pp.Protected{}:
      [5n]
    case Pp.Secret{}:
      [6n]

def pp_effs(c: Pp.Cls, a: Pp.Acc) -> List<&2, Nat>:
  match a:
    case Pp.Rd{}:
      0n <> pp_read_mark(c)
    case Pp.Ls{}:
      0n <> pp_read_mark(c)
    case Pp.Sr{h}:
      match h:
        case True{}:
          [0n, 6n]
        case False{}:
          0n <> pp_read_mark(c)
    case Pp.Wr{}:
      1n <> pp_write_mark(c)

law gate_effs_spec:
  for c: Pp.Cls
  for a: Pp.Acc
  {Pp.effs(c, a) == pp_effs(c, a) : List<&2, Nat>}

def pp_succ(xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      (1n+x) <> pp_succ(rest)

def pp_flat(xss: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match xss:
    case Nil{}:
      Nil{}
    case xs <> rest:
      List.append(&2, Nat, pp_succ(xs), 0n <> pp_flat(rest))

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

def pp_spell_req(q: FPp.Req, rest: String) -> String:
  match q:
    case FPp.Req{p, r}:
      match p r:
        case Pp.Pol{ro, ru, se} Pp.Res{at, l}:
          LawsBase.wire_spell_nats(pp_flat(ro), LawsBase.wire_spell_nats(pp_flat(pp_rules(ru)), LawsBase.wire_spell_nats(pp_flat(se), LawsBase.wire_spell_nats(at, Wr.put_bool(l, rest)))))

def pp_ns_fit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def pp_req_fits(q: FPp.Req) -> Bool:
  match q:
    case FPp.Req{p, r}:
      match p r:
        case Pp.Pol{ro, ru, se} Pp.Res{at, l}:
          Bool.and(Bool.and(Bool.and(pp_ns_fit(pp_flat(ro)), pp_ns_fit(pp_flat(pp_rules(ru)))), pp_ns_fit(pp_flat(se))), pp_ns_fit(at))

def pp_code(c: Pp.Cls) -> Nat:
  match c:
    case Pp.Inside{}:
      0n
    case Pp.Outside{}:
      1n
    case Pp.Protected{}:
      2n
    case Pp.Secret{}:
      3n

def pp_spell_reply(q: FPp.Req) -> String:
  match q:
    case FPp.Req{+p, r}:
      match r:
        case Pp.Res{+at, l}:
          Wr.put_nat(pp_code(pp_class(p, Pp.Res{at, l})), Wr.put_bool(pp_holds(p, at), ""))

law path_policy_ffi_decides:
  for +q: FPp.Req
  for fit: {pp_req_fits(q) == True{} : Bool}
  {FPp.ffi(pp_spell_req(q, "")) == pp_spell_reply(q) : String}

law path_policy_ffi_spelled_left_over:
  for +q: FPp.Req
  for +rest: String
  for fit: {pp_req_fits(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FPp.ffi(pp_spell_req(q, rest)) == Wr.err("path_policy: input left over") : String}

law path_policy_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FPp.ffi(s)) == False{} : Bool}
  exs q: FPp.Req
  {s == pp_spell_req(q, "") : String} & {pp_req_fits(q) == True{} : Bool}

law path_policy_ffi_example:
  {[FPp.ffi("5,2,0,6,2,0,3,3,6,0,0,3,7,5,1,F"), FPp.ffi("3,6,2,0,3,3,8,0,3,10,2,0,3,7,5,1,F"), FPp.ffi("3,6,2,0,0,3,10,2,0,1,1,F"), FPp.ffi("3,6,2,0,4,2,6,2,0,0,3,7,5,1,F"), FPp.ffi("3,6,2,0,4,2,6,2,0,0,4,8,7,5,1,F"), FPp.ffi("3,6,2,0,0,0,3,7,5,1,T"), FPp.ffi("0,4,4,6,2,0,0,0,F"), FPp.ffi("1,5,0,0,0,F"), FPp.ffi("0,0,0,0,Fx")] == ["0,F", "2,F", "2,T", "2,F", "0,F", "1,F", Wr.err("path_policy: malformed request"), Wr.err("path_policy: malformed request"), Wr.err("path_policy: input left over")] : List<&2, String>}
