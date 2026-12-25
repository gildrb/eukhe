import Base
import ../../bend/cvar.bend as Cv
import ../../bend/ffi_cvar.bend as FCv
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase
import ./model.bend as CvarModel

def spec_no_alias(as: List<&2, Cv.Alias>, +n: Nat) -> Bool:
  match as:
    case Nil{}:
      True{}
    case Cv.Alias{m, b} <> rest:
      Bool.and(Bool.not(Nat.is_eq(m, n)), spec_no_alias(rest, n))

def spec_sets(c: Cv.Cmd) -> Bool:
  match c:
    case Cv.CSet{i, v}:
      True{}
    case Cv.CToggle{i}:
      True{}
    case Cv.CRun{n}:
      False{}
    case Cv.CGone{n}:
      False{}

def spec_sets_only(cs: List<&2, Cv.Cmd>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case c <> rest:
      Bool.and(spec_sets(c), spec_sets_only(rest))

def spec_no_bind(bs: List<&2, Cv.KeyBind>, +k: Nat) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case Cv.KeyBind{j, c} <> rest:
      Bool.and(Bool.not(Nat.is_eq(j, k)), spec_no_bind(rest, k))

law alias_sets_stay:
  for +cs: List<&2, Cv.Cmd>
  for +as: List<&2, Cv.Alias>
  for only: {spec_sets_only(cs) == True{} : Bool}
  {Cv.expand(cs, as) == Cv.Flat{cs} : Cv.Exp}

law alias_gone_reported:
  for +n: Nat
  for +rest: List<&2, Cv.Cmd>
  for +as: List<&2, Cv.Alias>
  {Cv.expand(Cv.CGone{n} <> rest, as) == Cv.Unknown{n} : Cv.Exp}

law alias_runs_first_of_name:
  for +pre: List<&2, Cv.Alias>
  for +n: Nat
  for +b: List<&2, Cv.Cmd>
  for +post: List<&2, Cv.Alias>
  for fresh: {spec_no_alias(pre, n) == True{} : Bool}
  for only: {spec_sets_only(b) == True{} : Bool}
  {Cv.expand([Cv.CRun{n}], List.append(&2, Cv.Alias, pre, Cv.Alias{n, b} <> post)) == Cv.Flat{b} : Cv.Exp}

law alias_missing_unknown:
  for +n: Nat
  for +as: List<&2, Cv.Alias>
  for none: {spec_no_alias(as, n) == True{} : Bool}
  {Cv.expand([Cv.CRun{n}], as) == Cv.Unknown{n} : Cv.Exp}

def spec_alias.pick(hit: Bool, b: List<&2, Cv.Cmd>, r: Maybe<&2, List<&2, Cv.Cmd>>) -> Maybe<&2, List<&2, Cv.Cmd>>:
  match hit:
    case True{}:
      Some{b}
    case False{}:
      r

def spec_alias(as: List<&2, Cv.Alias>, +n: Nat) -> Maybe<&2, List<&2, Cv.Cmd>>:
  match as:
    case Nil{}:
      None{}
    case Cv.Alias{m, b} <> rest:
      spec_alias.pick(Nat.is_eq(m, n), b, spec_alias(rest, n))

law alias_runs_nested:
  for +as: List<&2, Cv.Alias>
  for +a: Nat
  for +b: Nat
  for +ps: List<&2, Cv.Cmd>
  for +qs: List<&2, Cv.Cmd>
  for fp: {spec_sets_only(ps) == True{} : Bool}
  for fq: {spec_sets_only(qs) == True{} : Bool}
  for ha: {spec_alias(as, a) == Some{List.append(&2, Cv.Cmd, ps, [Cv.CRun{b}])} : Maybe<&2, List<&2, Cv.Cmd>>}
  for hb: {spec_alias(as, b) == Some{qs} : Maybe<&2, List<&2, Cv.Cmd>>}
  {Cv.expand([Cv.CRun{a}], as) == Cv.Flat{List.append(&2, Cv.Cmd, ps, qs)} : Cv.Exp}

def spec_in(ns: List<&2, Nat>, +n: Nat) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case +m <> rest:
      Bool.or(Nat.is_eq(m, n), spec_in(rest, n))

def spec_runs_into(cs: List<&2, Cv.Cmd>, +ns: List<&2, Nat>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> rest:
      match c:
        case Cv.CSet{i, v}:
          spec_runs_into(rest, ns)
        case Cv.CToggle{i}:
          spec_runs_into(rest, ns)
        case Cv.CRun{m}:
          spec_in(ns, m)
        case Cv.CGone{m}:
          False{}

def spec_runs_into.at(m: Maybe<&2, List<&2, Cv.Cmd>>, +ns: List<&2, Nat>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{cs}:
      spec_runs_into(cs, ns)

def spec_closed(+as: List<&2, Cv.Alias>, xs: List<&2, Nat>, +ns: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case +x <> rest:
      Bool.and(spec_runs_into.at(spec_alias(as, x), ns), spec_closed(as, rest, ns))

def spec_cycle_in(e: Cv.Exp, +ns: List<&2, Nat>) -> Bool:
  match e:
    case Cv.Flat{cs}:
      False{}
    case Cv.Cycle{n}:
      spec_in(ns, n)
    case Cv.Unknown{n}:
      False{}

law alias_cycle_closed:
  for +as: List<&2, Cv.Alias>
  for +ns: List<&2, Nat>
  for +n: Nat
  for one: {spec_in(ns, n) == True{} : Bool}
  for closed: {spec_closed(as, ns, ns) == True{} : Bool}
  {spec_cycle_in(Cv.expand([Cv.CRun{n}], as), ns) == True{} : Bool}

law alias_nesting_example:
  {(spec_alias([Cv.Alias{3n, [Cv.CToggle{1n}, Cv.CRun{4n}]}, Cv.Alias{4n, [Cv.CToggle{2n}]}], 3n), Cv.expand([Cv.CRun{3n}], [Cv.Alias{3n, [Cv.CToggle{1n}, Cv.CRun{4n}]}, Cv.Alias{4n, [Cv.CToggle{2n}]}])) == (Some{[Cv.CToggle{1n}, Cv.CRun{4n}]}, Cv.Flat{[Cv.CToggle{1n}, Cv.CToggle{2n}]}) : Maybe<&2, List<&2, Cv.Cmd>> & Cv.Exp} &
  {(spec_closed([Cv.Alias{0n, [Cv.CToggle{9n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{0n}, Cv.CToggle{8n}]}, Cv.Alias{2n, [Cv.CToggle{7n}]}], [0n, 1n], [0n, 1n]), Cv.expand([Cv.CRun{0n}], [Cv.Alias{0n, [Cv.CToggle{9n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{0n}, Cv.CToggle{8n}]}, Cv.Alias{2n, [Cv.CToggle{7n}]}])) == (True{}, Cv.Cycle{0n}) : Bool & Cv.Exp}

def spec_body.of(m: Maybe<&2, List<&2, Cv.Cmd>>, +n: Nat) -> List<&2, Cv.Cmd>:
  match m:
    case None{}:
      [Cv.CGone{n}]
    case Some{b}:
      b

def spec_body(+as: List<&2, Cv.Alias>, +n: Nat) -> List<&2, Cv.Cmd>:
  spec_body.of(spec_alias(as, n), n)

def spec_put(c: Cv.Cmd, m: Maybe<&2, Cv.Exp>) -> Maybe<&2, Cv.Exp>:
  match m:
    case None{}:
      None{}
    case Some{e}:
      match e:
        case Cv.Flat{xs}:
          Some{Cv.Flat{c <> xs}}
        case Cv.Cycle{k}:
          Some{Cv.Cycle{k}}
        case Cv.Unknown{k}:
          Some{Cv.Unknown{k}}

def spec_then(a: Maybe<&2, Cv.Exp>, b: Maybe<&2, Cv.Exp>) -> Maybe<&2, Cv.Exp>:
  match a:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Cv.Flat{xs}:
          match b:
            case None{}:
              None{}
            case Some{y}:
              match y:
                case Cv.Flat{ys}:
                  Some{Cv.Flat{List.append(&2, Cv.Cmd, xs, ys)}}
                case Cv.Cycle{k}:
                  Some{Cv.Cycle{k}}
                case Cv.Unknown{k}:
                  Some{Cv.Unknown{k}}
        case Cv.Cycle{k}:
          Some{Cv.Cycle{k}}
        case Cv.Unknown{k}:
          Some{Cv.Unknown{k}}

def spec_run(on_path: Bool, b: Maybe<&2, Cv.Exp>, r: Maybe<&2, Cv.Exp>) -> Maybe<&2, Cv.Exp>:
  match on_path:
    case True{}:
      None{}
    case False{}:
      spec_then(b, r)

def spec_exp(f: Nat, cs: List<&2, Cv.Cmd>, +as: List<&2, Cv.Alias>, +p: List<&2, Nat>) -> Maybe<&2, Cv.Exp>:
  match f:
    case 0n:
      match cs:
        case Nil{}:
          Some{Cv.Flat{Nil{}}}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              spec_put(Cv.CSet{i, v}, spec_exp(0n, rest, as, p))
            case Cv.CToggle{i}:
              spec_put(Cv.CToggle{i}, spec_exp(0n, rest, as, p))
            case Cv.CRun{n}:
              None{}
            case Cv.CGone{n}:
              Some{Cv.Unknown{n}}
    case 1n+(+g):
      match cs:
        case Nil{}:
          Some{Cv.Flat{Nil{}}}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              spec_put(Cv.CSet{i, v}, spec_exp(1n+g, rest, as, p))
            case Cv.CToggle{i}:
              spec_put(Cv.CToggle{i}, spec_exp(1n+g, rest, as, p))
            case Cv.CRun{+n}:
              spec_run(spec_in(p, n), spec_exp(g, spec_body(as, n), as, n <> p), spec_exp(1n+g, rest, as, p))
            case Cv.CGone{n}:
              Some{Cv.Unknown{n}}

law alias_expands_any_depth:
  for +f: Nat
  for +cs: List<&2, Cv.Cmd>
  for +as: List<&2, Cv.Alias>
  for +e: Cv.Exp
  for ends: {spec_exp(f, cs, as, Nil{}) == Some{e} : Maybe<&2, Cv.Exp>}
  {Cv.expand(cs, as) == e : Cv.Exp}

law alias_any_depth_example:
  {(spec_exp(3n, [Cv.CRun{0n}], [Cv.Alias{0n, [Cv.CToggle{1n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{2n}, Cv.CToggle{2n}]}, Cv.Alias{2n, [Cv.CToggle{3n}]}], Nil{}), Cv.expand([Cv.CRun{0n}], [Cv.Alias{0n, [Cv.CToggle{1n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{2n}, Cv.CToggle{2n}]}, Cv.Alias{2n, [Cv.CToggle{3n}]}])) == (Some{Cv.Flat{[Cv.CToggle{1n}, Cv.CToggle{3n}, Cv.CToggle{2n}]}}, Cv.Flat{[Cv.CToggle{1n}, Cv.CToggle{3n}, Cv.CToggle{2n}]}) : Maybe<&2, Cv.Exp> & Cv.Exp}

def spec_loop.then(lb: Bool, eb: Maybe<&2, Cv.Exp>, lr: Bool) -> Bool:
  match lb:
    case True{}:
      True{}
    case False{}:
      match eb:
        case None{}:
          False{}
        case Some{x}:
          match x:
            case Cv.Flat{xs}:
              lr
            case Cv.Cycle{k}:
              False{}
            case Cv.Unknown{k}:
              False{}

def spec_loop.run(on_path: Bool, lb: Bool, eb: Maybe<&2, Cv.Exp>, lr: Bool) -> Bool:
  match on_path:
    case True{}:
      True{}
    case False{}:
      spec_loop.then(lb, eb, lr)

def spec_loop(f: Nat, cs: List<&2, Cv.Cmd>, +as: List<&2, Cv.Alias>, +p: List<&2, Nat>) -> Bool:
  match f:
    case 0n:
      match cs:
        case Nil{}:
          False{}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              spec_loop(0n, rest, as, p)
            case Cv.CToggle{i}:
              spec_loop(0n, rest, as, p)
            case Cv.CRun{n}:
              spec_in(p, n)
            case Cv.CGone{n}:
              False{}
    case 1n+(+g):
      match cs:
        case Nil{}:
          False{}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              spec_loop(1n+g, rest, as, p)
            case Cv.CToggle{i}:
              spec_loop(1n+g, rest, as, p)
            case Cv.CRun{+n}:
              spec_loop.run(spec_in(p, n), spec_loop(g, spec_body(as, n), as, n <> p), spec_exp(g, spec_body(as, n), as, n <> p), spec_loop(1n+g, rest, as, p))
            case Cv.CGone{n}:
              False{}

def spec_is_cycle(e: Cv.Exp) -> Bool:
  match e:
    case Cv.Flat{cs}:
      False{}
    case Cv.Cycle{n}:
      True{}
    case Cv.Unknown{n}:
      False{}

law alias_endless_is_cycle:
  for +f: Nat
  for +cs: List<&2, Cv.Cmd>
  for +as: List<&2, Cv.Alias>
  for loops: {spec_loop(f, cs, as, Nil{}) == True{} : Bool}
  {spec_is_cycle(Cv.expand(cs, as)) == True{} : Bool}

law alias_endless_example:
  {(spec_loop(4n, [Cv.CRun{0n}], [Cv.Alias{0n, [Cv.CToggle{1n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{2n}, Cv.CToggle{2n}]}, Cv.Alias{2n, [Cv.CRun{3n}, Cv.CRun{1n}]}, Cv.Alias{3n, [Cv.CToggle{3n}]}], Nil{}), spec_is_cycle(Cv.expand([Cv.CRun{0n}], [Cv.Alias{0n, [Cv.CToggle{1n}, Cv.CRun{1n}]}, Cv.Alias{1n, [Cv.CRun{2n}, Cv.CToggle{2n}]}, Cv.Alias{2n, [Cv.CRun{3n}, Cv.CRun{1n}]}, Cv.Alias{3n, [Cv.CToggle{3n}]}]))) == (True{}, True{}) : Bool & Bool}

law bind_absent_runs_nothing:
  for +bs: List<&2, Cv.KeyBind>
  for +k: Nat
  for +as: List<&2, Cv.Alias>
  for +none: {spec_no_bind(bs, k) == True{} : Bool}
  {Cv.press(bs, k, as) == Cv.Flat{Nil{}} : Cv.Exp}

law bind_other_key_skipped:
  for +j: Nat
  for +c: List<&2, Cv.Cmd>
  for +bs: List<&2, Cv.KeyBind>
  for +k: Nat
  for +as: List<&2, Cv.Alias>
  for other: {Nat.is_eq(j, k) == False{} : Bool}
  {Cv.press(Cv.KeyBind{j, c} <> bs, k, as) == Cv.press(bs, k, as) : Cv.Exp}

def cvar_val_fits(v: Cv.Val) -> Bool:
  match v:
    case Cv.VNat{n}:
      LawsBase.wire_fits(n)
    case Cv.VBool{b}:
      True{}

def cvar_cmd_fits(c: Cv.Cmd) -> Bool:
  match c:
    case Cv.CSet{i, v}:
      Bool.and(LawsBase.wire_fits(i), cvar_val_fits(v))
    case Cv.CToggle{i}:
      LawsBase.wire_fits(i)
    case Cv.CRun{n}:
      LawsBase.wire_fits(n)
    case Cv.CGone{n}:
      LawsBase.wire_fits(n)

def cvar_cmds_all(xs: List<&2, Cv.Cmd>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(cvar_cmd_fits(x), cvar_cmds_all(t))

def cvar_cmds_fit(+cs: List<&2, Cv.Cmd>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.Cmd, cs)), cvar_cmds_all(cs))

def cvar_alias_fits(a: Cv.Alias) -> Bool:
  match a:
    case Cv.Alias{n, b}:
      Bool.and(LawsBase.wire_fits(n), cvar_cmds_fit(b))

def cvar_aliases_all(xs: List<&2, Cv.Alias>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(cvar_alias_fits(x), cvar_aliases_all(t))

def cvar_bind_fits(k: Cv.KeyBind) -> Bool:
  match k:
    case Cv.KeyBind{n, c}:
      Bool.and(LawsBase.wire_fits(n), cvar_cmds_fit(c))

def cvar_binds_all(xs: List<&2, Cv.KeyBind>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(cvar_bind_fits(x), cvar_binds_all(t))

def cvar_aliases_fit(+as: List<&2, Cv.Alias>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.Alias, as)), cvar_aliases_all(as))

def cvar_binds_fit(+bs: List<&2, Cv.KeyBind>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.KeyBind, bs)), cvar_binds_all(bs))

law cvar_ffi_round_trip:
  for +as: List<&2, Cv.Alias>
  for +cs: List<&2, Cv.Cmd>
  for +rest: String
  for h: {Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs)) == True{} : Bool}
  {FCv.get_xreq(FCv.put_xreq(FCv.Xreq{as, cs}, rest)) == Wr.Got{FCv.Xreq{as, cs}, rest} : Wr.Dec<FCv.Xreq>}

law cvar_ffi_is_expand:
  for +as: List<&2, Cv.Alias>
  for +cs: List<&2, Cv.Cmd>
  for h: {Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs)) == True{} : Bool}
  {FCv.ffi(FCv.put_xreq(FCv.Xreq{as, cs}, "")) == FCv.put_exp(Cv.expand(cs, as), "") : String}

law cvar_ffi_malformed:
  for +s: String
  for h: {FCv.get_xreq(s) == Wr.Bad{} : Wr.Dec<FCv.Xreq>}
  {FCv.ffi(s) == Wr.err("cvar: malformed expand request") : String}

law cvar_ffi_open:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for h: {Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as)) == True{} : Bool}
  {FCv.open(FCv.put_table(bs, as, "")) == (FCv.Table{bs, as}, "") : FCv.St & String}

law cvar_ffi_open_malformed:
  for +s: String
  for h: {FCv.get_table(s) == Wr.Bad{} : Wr.Dec<FCv.St>}
  {FCv.open(s) == (FCv.Refused{}, Wr.err("cvar: malformed press table")) : FCv.St & String}

law cvar_ffi_press:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for +k: Nat
  for h: {LawsBase.wire_fits(k) == True{} : Bool}
  {FCv.step(FCv.Table{bs, as}, Wr.put_nat(k, "")) == (FCv.Table{bs, as}, FCv.put_exp(Cv.press(bs, k, as), "")) : FCv.St & String}

law cvar_ffi_refused:
  for +s: String
  {FCv.step(FCv.Refused{}, s) == (FCv.Refused{}, Wr.err("cvar: the press table was refused")) : FCv.St & String}

law cvar_fits_example:
  {Bool.and(cvar_binds_fit([Cv.KeyBind{0n, [Cv.CRun{1n}, Cv.CToggle{0n}]}]), Bool.and(cvar_aliases_fit([Cv.Alias{1n, [Cv.CSet{2n, Cv.VBool{True{}}}, Cv.CGone{3n}]}]), cvar_cmds_fit([Cv.CSet{0n, Cv.VNat{7n}}]))) == True{} : Bool}

def cvar_spell_val(v: Cv.Val, rest: String) -> String:
  match v:
    case Cv.VNat{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case Cv.VBool{b}:
      Wr.put_nat(1n, Wr.put_bool(b, rest))

def cvar_spell_cmd(c: Cv.Cmd, rest: String) -> String:
  match c:
    case Cv.CSet{i, v}:
      Wr.put_nat(0n, Wr.put_nat(i, cvar_spell_val(v, rest)))
    case Cv.CToggle{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))
    case Cv.CRun{n}:
      Wr.put_nat(2n, Wr.put_nat(n, rest))
    case Cv.CGone{n}:
      Wr.put_nat(3n, Wr.put_nat(n, rest))

def cvar_spell_cmds.items(cs: List<&2, Cv.Cmd>, rest: String) -> String:
  match cs:
    case Nil{}:
      rest
    case Con{c, t}:
      cvar_spell_cmd(c, cvar_spell_cmds.items(t, rest))

def cvar_spell_cmds(+cs: List<&2, Cv.Cmd>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.Cmd, cs), cvar_spell_cmds.items(cs, rest))

def cvar_spell_alias(a: Cv.Alias, rest: String) -> String:
  match a:
    case Cv.Alias{n, b}:
      Wr.put_nat(n, cvar_spell_cmds(b, rest))

def cvar_spell_aliases.items(xs: List<&2, Cv.Alias>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      cvar_spell_alias(x, cvar_spell_aliases.items(t, rest))

def cvar_spell_aliases(+xs: List<&2, Cv.Alias>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.Alias, xs), cvar_spell_aliases.items(xs, rest))

def cvar_spell_bind(k: Cv.KeyBind, rest: String) -> String:
  match k:
    case Cv.KeyBind{n, c}:
      Wr.put_nat(n, cvar_spell_cmds(c, rest))

def cvar_spell_binds.items(xs: List<&2, Cv.KeyBind>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      cvar_spell_bind(x, cvar_spell_binds.items(t, rest))

def cvar_spell_binds(+xs: List<&2, Cv.KeyBind>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.KeyBind, xs), cvar_spell_binds.items(xs, rest))

def cvar_spell_exp(e: Cv.Exp, rest: String) -> String:
  match e:
    case Cv.Flat{cs}:
      Wr.put_nat(0n, cvar_spell_cmds(cs, rest))
    case Cv.Cycle{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))
    case Cv.Unknown{n}:
      Wr.put_nat(2n, Wr.put_nat(n, rest))

def cvar_st_of(r: FCv.St & String) -> FCv.St:
  match r:
    case (st, a):
      st

def cvar_reply_of(r: FCv.St & String) -> String:
  match r:
    case (st, a):
      a

def cvar_refused_with.at(st: FCv.St, a: String, text: String) -> Bool:
  match st:
    case FCv.Table{bs, as}:
      False{}
    case FCv.Refused{}:
      String.eq(a, Wr.err(text))

def cvar_refused_with(r: FCv.St & String, text: String) -> Bool:
  match r:
    case (st, a):
      cvar_refused_with.at(st, a, text)

law cvar_ffi_answers_spelled:
  for +as: List<&2, Cv.Alias>
  for +cs: List<&2, Cv.Cmd>
  for fits: {Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs)) == True{} : Bool}
  {FCv.ffi(cvar_spell_aliases(as, cvar_spell_cmds(cs, ""))) == cvar_spell_exp(Cv.expand(cs, as), "") : String}

law cvar_ffi_left_over_spelled:
  for +as: List<&2, Cv.Alias>
  for +cs: List<&2, Cv.Cmd>
  for fits: {Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs)) == True{} : Bool}
  for +c: Char
  for +t: String
  {FCv.ffi(cvar_spell_aliases(as, cvar_spell_cmds(cs, SCon{c, t}))) == Wr.err("cvar: input left over") : String}

law cvar_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCv.ffi(s)) == False{} : Bool}
  exs as: List<&2, Cv.Alias>
  exs cs: List<&2, Cv.Cmd>
  {(s, (Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs)), FCv.ffi(s))) == (cvar_spell_aliases(as, cvar_spell_cmds(cs, "")), (True{}, cvar_spell_exp(Cv.expand(cs, as), ""))) : String & (Bool & String)}

law cvar_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FCv.ffi(s), Wr.err("cvar: malformed expand request")) == False{} : Bool}
  exs as: List<&2, Cv.Alias>
  exs cs: List<&2, Cv.Cmd>
  exs rest: String
  {(s, Bool.and(cvar_aliases_fit(as), cvar_cmds_fit(cs))) == (cvar_spell_aliases(as, cvar_spell_cmds(cs, rest)), True{}) : String & Bool}

law cvar_open_answers_spelled:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for fits: {Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as)) == True{} : Bool}
  {FCv.open(cvar_spell_binds(bs, cvar_spell_aliases(as, ""))) == (FCv.Table{bs, as}, "") : FCv.St & String}

law cvar_open_left_over_spelled:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for fits: {Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as)) == True{} : Bool}
  for +c: Char
  for +t: String
  {FCv.open(cvar_spell_binds(bs, cvar_spell_aliases(as, SCon{c, t}))) == (FCv.Refused{}, Wr.err("cvar: input left over")) : FCv.St & String}

law cvar_open_reads_only_tables:
  for +s: String
  for ok: {LawsBase.wire_opens_err(cvar_reply_of(FCv.open(s))) == False{} : Bool}
  exs bs: List<&2, Cv.KeyBind>
  exs as: List<&2, Cv.Alias>
  {(s, (Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as)), FCv.open(s))) == (cvar_spell_binds(bs, cvar_spell_aliases(as, "")), (True{}, (FCv.Table{bs, as}, ""))) : String & (Bool & (FCv.St & String))}

law cvar_open_malformed_unless_table:
  for +s: String
  for other: {cvar_refused_with(FCv.open(s), "cvar: malformed press table") == False{} : Bool}
  exs bs: List<&2, Cv.KeyBind>
  exs as: List<&2, Cv.Alias>
  exs rest: String
  {(s, Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as))) == (cvar_spell_binds(bs, cvar_spell_aliases(as, rest)), True{}) : String & Bool}

law cvar_step_answers_spelled:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for +k: Nat
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  {FCv.step(FCv.Table{bs, as}, Wr.put_nat(k, "")) == (FCv.Table{bs, as}, cvar_spell_exp(Cv.press(bs, k, as), "")) : FCv.St & String}

law cvar_step_left_over_spelled:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for +k: Nat
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  for +c: Char
  for +t: String
  {FCv.step(FCv.Table{bs, as}, Wr.put_nat(k, SCon{c, t})) == (FCv.Table{bs, as}, Wr.err("cvar: input left over")) : FCv.St & String}

def cvar_feed(ins: List<&2, String>, +st: FCv.St) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case Con{+i, rest}:
      cvar_reply_of(FCv.step(st, i)) <> cvar_feed(rest, cvar_st_of(FCv.step(st, i)))

def cvar_fresh(ins: List<&2, String>, +bs: List<&2, Cv.KeyBind>, +as: List<&2, Cv.Alias>) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case Con{i, rest}:
      cvar_reply_of(FCv.step(FCv.Table{bs, as}, i)) <> cvar_fresh(rest, bs, as)

law cvar_history_keeps_table:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for fits: {Bool.and(cvar_binds_fit(bs), cvar_aliases_fit(as)) == True{} : Bool}
  for +ins: List<&2, String>
  {cvar_feed(ins, cvar_st_of(FCv.open(cvar_spell_binds(bs, cvar_spell_aliases(as, ""))))) == cvar_fresh(ins, bs, as) : List<&2, String>}

law cvar_step_reads_only_keys:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for +s: String
  for ok: {LawsBase.wire_opens_err(cvar_reply_of(FCv.step(FCv.Table{bs, as}, s))) == False{} : Bool}
  exs k: Nat
  {(s, (LawsBase.wire_fits(k), cvar_reply_of(FCv.step(FCv.Table{bs, as}, s)))) == (Wr.put_nat(k, ""), (True{}, cvar_spell_exp(Cv.press(bs, k, as), ""))) : String & (Bool & String)}

law cvar_step_malformed_unless_key:
  for +bs: List<&2, Cv.KeyBind>
  for +as: List<&2, Cv.Alias>
  for +s: String
  for other: {String.eq(cvar_reply_of(FCv.step(FCv.Table{bs, as}, s)), Wr.err("cvar: malformed key")) == False{} : Bool}
  exs k: Nat
  exs rest: String
  {(s, LawsBase.wire_fits(k)) == (Wr.put_nat(k, rest), True{}) : String & Bool}

law cvar_tags_example:
  {[FCv.ffi("1,0,1,1,3,2,1,0,2,0,"), FCv.ffi("1,0,1,2,0,1,2,0,"), FCv.ffi("0,1,2,0,"), FCv.ffi("0,1,3,5,"), FCv.ffi("0,2,0,4,1,T0,9,0,7,"), FCv.ffi("0,1,4,0,"), FCv.ffi("0,1,0,4,2,0,"), FCv.ffi("0,0,x")] == ["0,2,1,0,1,3,", "1,0,", "2,0,", "2,5,", "0,2,0,4,1,T0,9,0,7,", Wr.err("cvar: malformed expand request"), Wr.err("cvar: malformed expand request"), Wr.err("cvar: input left over")] : List<&2, String>} &
  {FCv.open("1,0,1,2,0,1,0,1,1,1,") == (FCv.Table{[Cv.KeyBind{0n, [Cv.CRun{0n}]}], [Cv.Alias{0n, [Cv.CToggle{1n}]}]}, "") : FCv.St & String} &
  {[cvar_reply_of(FCv.step(cvar_st_of(FCv.open("1,0,1,2,0,1,0,1,1,1,")), "0,")), cvar_reply_of(FCv.step(cvar_st_of(FCv.open("1,0,1,2,0,1,0,1,1,1,")), "1,")), cvar_reply_of(FCv.step(cvar_st_of(FCv.open("1,0,1,2,0,1,0,1,1,1,")), "0,x")), cvar_reply_of(FCv.step(cvar_st_of(FCv.open("1,0,1,2,0,1,0,1,1,1,")), "x")), cvar_reply_of(FCv.open("1,")), cvar_reply_of(FCv.open("1,0,1,2,0,1,0,1,1,1,x")), cvar_reply_of(FCv.step(cvar_st_of(FCv.open("1,")), "0,"))] == ["0,1,1,1,", "0,0,", Wr.err("cvar: input left over"), Wr.err("cvar: malformed key"), Wr.err("cvar: malformed press table"), Wr.err("cvar: input left over"), Wr.err("cvar: the press table was refused")] : List<&2, String>}

def spec_body.pick(hit: Bool, b: List<&2, Cv.Cmd>, r: List<&2, Cv.Cmd>) -> List<&2, Cv.Cmd>:
  match hit:
    case True{}:
      b
    case False{}:
      r

def spec_body_orig(as: List<&2, Cv.Alias>, +n: Nat) -> List<&2, Cv.Cmd>:
  match as:
    case Nil{}:
      [Cv.CGone{n}]
    case Cv.Alias{m, b} <> rest:
      spec_body.pick(Nat.is_eq(m, n), b, spec_body_orig(rest, n))

def spec_expand.go(d: Nat, cs: List<&2, Cv.Cmd>, +as: List<&2, Cv.Alias>) -> Cv.Exp:
  match d:
    case 0n:
      match cs:
        case Nil{}:
          Cv.Flat{Nil{}}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              CvarModel.cvar_cat(Cv.Flat{[Cv.CSet{i, v}]}, spec_expand.go(0n, rest, as))
            case Cv.CToggle{i}:
              CvarModel.cvar_cat(Cv.Flat{[Cv.CToggle{i}]}, spec_expand.go(0n, rest, as))
            case Cv.CRun{n}:
              Cv.Cycle{n}
            case Cv.CGone{n}:
              Cv.Unknown{n}
    case 1n+(+e):
      match cs:
        case Nil{}:
          Cv.Flat{Nil{}}
        case c <> rest:
          match c:
            case Cv.CSet{i, v}:
              CvarModel.cvar_cat(Cv.Flat{[Cv.CSet{i, v}]}, spec_expand.go(1n+e, rest, as))
            case Cv.CToggle{i}:
              CvarModel.cvar_cat(Cv.Flat{[Cv.CToggle{i}]}, spec_expand.go(1n+e, rest, as))
            case Cv.CRun{+n}:
              CvarModel.cvar_cat(spec_expand.go(e, spec_body_orig(as, n), as), spec_expand.go(1n+e, rest, as))
            case Cv.CGone{n}:
              Cv.Unknown{n}

def spec_expand(cs: List<&2, Cv.Cmd>, +as: List<&2, Cv.Alias>) -> Cv.Exp:
  spec_expand.go(1n+List.length(&2, Cv.Alias, as), cs, as)

law alias_expand_exact:
  for +cs: List<&2, Cv.Cmd>
  for +as: List<&2, Cv.Alias>
  for +n: Nat
  {Cv.expand(cs, as) == spec_expand(cs, as) : Cv.Exp} & {Cv.body(as, n) == spec_body_orig(as, n) : List<&2, Cv.Cmd>}

def spec_bound.pick(hit: Bool, c: List<&2, Cv.Cmd>, r: List<&2, Cv.Cmd>) -> List<&2, Cv.Cmd>:
  match hit:
    case True{}:
      c
    case False{}:
      r

def spec_bound(bs: List<&2, Cv.KeyBind>, +k: Nat) -> List<&2, Cv.Cmd>:
  match bs:
    case Nil{}:
      Nil{}
    case Cv.KeyBind{j, c} <> rest:
      spec_bound.pick(Nat.is_eq(j, k), c, spec_bound(rest, k))

def spec_press(+bs: List<&2, Cv.KeyBind>, +k: Nat, +as: List<&2, Cv.Alias>) -> Cv.Exp:
  spec_expand(spec_bound(bs, k), as)

law bind_press_exact:
  for +bs: List<&2, Cv.KeyBind>
  for +k: Nat
  for +as: List<&2, Cv.Alias>
  {Cv.press(bs, k, as) == spec_press(bs, k, as) : Cv.Exp} & {Cv.bound(bs, k) == spec_bound(bs, k) : List<&2, Cv.Cmd>}
