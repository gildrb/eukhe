import Base
import ../../bend/cvar.bend as Cv
import ./resolution.bend as Cvar

def spec_pick.at(k: Bool, d: Cv.Decl, rest: List<&2, Cv.Decl>) -> List<&2, Cv.Decl>:
  match k:
    case True{}:
      d <> rest
    case False{}:
      rest

def spec_pick(xs: List<&2, Cv.Decl>, keep: List<&2, Bool>) -> List<&2, Cv.Decl>:
  match xs:
    case Nil{}:
      Nil{}
    case d <> rest:
      match keep:
        case Nil{}:
          Nil{}
        case k <> ks:
          spec_pick.at(k, d, spec_pick(rest, ks))

law cvar_registry_sublist:
  for xs: List<&2, Cv.Decl>
  exs keep: List<&2, Bool>
  {spec_pick(xs, keep) == Cv.registry(xs) : List<&2, Cv.Decl>}

def spec_no_good_id(ds: List<&2, Cv.Decl>, +x: Nat) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case +d <> rest:
      Bool.and(Bool.not(Bool.and(Nat.is_eq(Cvar.spec_id(d), x), Cvar.spec_good(d))), spec_no_good_id(rest, x))

law cvar_registry_keeps_first:
  for +pre: List<&2, Cv.Decl>
  for +d: Cv.Decl
  for +post: List<&2, Cv.Decl>
  for good: {Cvar.spec_good(d) == True{} : Bool}
  for first: {spec_no_good_id(pre, Cvar.spec_id(d)) == True{} : Bool}
  {Cv.find(Cv.registry(List.append(&2, Cv.Decl, pre, d <> post)), Cvar.spec_id(d)) == Some{d} : Maybe<&2, Cv.Decl>}

def spec_whole(xs: List<&2, Cv.Decl>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +d <> +rest:
      Bool.and(Cvar.spec_good(d), Bool.and(Cvar.spec_no_id(rest, Cvar.spec_id(d)), spec_whole(rest)))

law cvar_refusal_accepts:
  for +xs: List<&2, Cv.Decl>
  for whole: {spec_whole(xs) == True{} : Bool}
  {Cv.refusal(xs) == Cv.Accept{} : Cv.Refusal}

def spec_reason(free: Bool, i: Nat) -> Cv.Refusal:
  match free:
    case True{}:
      Cv.BadInit{i}
    case False{}:
      Cv.Twice{i}

law cvar_refusal_first_drop:
  for +pre: List<&2, Cv.Decl>
  for +d: Cv.Decl
  for +post: List<&2, Cv.Decl>
  for whole: {spec_whole(pre) == True{} : Bool}
  for drop: {Bool.and(Cvar.spec_no_id(pre, Cvar.spec_id(d)), Cvar.spec_good(d)) == False{} : Bool}
  {Cv.refusal(List.append(&2, Cv.Decl, pre, d <> post)) == spec_reason(Cvar.spec_no_id(pre, Cvar.spec_id(d)), Cvar.spec_id(d)) : Cv.Refusal}

def spec_toggled.pick(go: Bool, b: Bool, v: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match go:
    case True{}:
      Some{Cv.VBool{Bool.not(b)}}
    case False{}:
      v

def spec_toggled.at(eq: Bool, m: Maybe<&2, Cv.Decl>, w: Cv.Val) -> Maybe<&2, Cv.Val>:
  match w:
    case Cv.VNat{n}:
      Some{Cv.VNat{n}}
    case Cv.VBool{+b}:
      spec_toggled.pick(Bool.and(eq, Cvar.spec_counts.at(m, Cv.Agent{}, Cv.VBool{Bool.not(b)})), b, Some{Cv.VBool{b}})

def spec_toggled(eq: Bool, m: Maybe<&2, Cv.Decl>, v: Maybe<&2, Cv.Val>) -> Maybe<&2, Cv.Val>:
  match v:
    case None{}:
      None{}
    case Some{w}:
      spec_toggled.at(eq, m, w)

law cvar_toggle_values:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +a: Cv.Ag
  for +x: Nat
  for +y: Nat
  {Cv.value(ds, cfg, List.append(&2, Cv.Ag, fam, [Cv.toggle(ds, cfg, fam, a, x)]), y) == spec_toggled(Nat.is_eq(x, y), Cv.find(ds, x), Cv.value(ds, cfg, List.append(&2, Cv.Ag, fam, [a]), y)) : Maybe<&2, Cv.Val>}

law cvar_terms_example:
  {[Cv.unique([Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}, Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}]), Cv.all_typed([Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VBool{True{}}}]), Cv.typed.at(None{}, Some{Cv.VNat{0n}}), Cv.typed.at(Some{Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}}, None{}), Cv.typed.at(Some{Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}}, Some{Cv.VBool{True{}}}), Cv.all_flag([Cv.Bind{0n, Cv.VNat{1n}}], [Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}], Cv.Persist{}), Cv.Exp.plain(Cv.Flat{[Cv.CRun{0n}]}), Cv.Exp.plain(Cv.Flat{[Cv.CGone{0n}]})] == [False{}, False{}, False{}, False{}, False{}, False{}, False{}, False{}] : List<&2, Bool>} &
  {[Cv.unique([Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}, Cv.Decl{1n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}]), Cv.all_typed([Cv.Decl{0n, Cv.TBool{}, Cv.Local{}, False{}, False{}, Cv.VBool{True{}}}]), Cv.typed.at(Some{Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, False{}, False{}, Cv.VNat{0n}}}, Some{Cv.VNat{3n}}), Cv.all_flag([Cv.Bind{0n, Cv.VNat{1n}}], [Cv.Decl{0n, Cv.TNat{}, Cv.Local{}, True{}, False{}, Cv.VNat{0n}}], Cv.Persist{}), Cv.Exp.plain(Cv.Flat{[Cv.CToggle{0n}]})] == [True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

def spec_tog_apply(a: Cv.Ag, t: Cv.Tog) -> Cv.Ag:
  match a:
    case Cv.Ag{p, ss}:
      match t:
        case Cv.TgUndeclared{}:
          Cv.Ag{p, ss}
        case Cv.TgGlobal{}:
          Cv.Ag{p, ss}
        case Cv.TgNotBool{}:
          Cv.Ag{p, ss}
        case Cv.TgFlip{s}:
          Cv.Ag{p, List.append(&2, Cv.Bind, ss, [s])}

law cvar_toggle_exact:
  for +ds: List<&2, Cv.Decl>
  for +cfg: List<&2, Cv.Bind>
  for +fam: List<&2, Cv.Ag>
  for +a: Cv.Ag
  for +x: Nat
  {Cv.toggle(ds, cfg, fam, a, x) == spec_tog_apply(a, Cvar.spec_tog(ds, cfg, List.append(&2, Cv.Ag, fam, [a]), Cv.Config{}, x)) : Cv.Ag}
