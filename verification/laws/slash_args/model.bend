import Base
import ../../bend/slash_args.bend as Sa
import ../gateway_answer.bend as GatewayAnswer

def sa_in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), sa_in(x, rest))

def sa_ws() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def sa_white(c: Char) -> Bool:
  sa_in(Char.to_u32(c), sa_ws())

def sa_qc(+c: Char) -> Bool:
  Bool.or(Char.is_eq(c, '"'), Char.is_eq(c, '\''))

def sa_step.out(b: Bool, c: Char) -> Maybe<&2, Char>:
  match b:
    case True{}:
      Some{c}
    case False{}:
      None{}

def sa_step.in(b: Bool, x: Char) -> Maybe<&2, Char>:
  match b:
    case True{}:
      None{}
    case False{}:
      Some{x}

def sa_step(+c: Char, q: Maybe<&2, Char>) -> Maybe<&2, Char>:
  match q:
    case None{}:
      sa_step.out(sa_qc(c), c)
    case Some{+x}:
      sa_step.in(Char.is_eq(c, x), x)

def sa_end(s: String, q: Maybe<&2, Char>) -> Maybe<&2, Char>:
  match s:
    case SNil{}:
      q
    case SCon{+c, t}:
      sa_end(t, sa_step(c, q))

def sa_none(m: Maybe<&2, Char>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      False{}

def sa_closed(s: String) -> Bool:
  sa_none(sa_end(s, None{}))

def sa_mark(+c: Char, q: Maybe<&2, Char>) -> Bool:
  match q:
    case None{}:
      sa_qc(c)
    case Some{x}:
      Char.is_eq(c, x)

def sa_unquote.at(b: Bool, c: Char, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, r}

def sa_unquote(s: String, +q: Maybe<&2, Char>) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      sa_unquote.at(sa_mark(c, q), c, sa_unquote(t, sa_step(c, q)))

def sa_tight.at(q: Maybe<&2, Char>, c: Char) -> Bool:
  match q:
    case None{}:
      Bool.not(sa_white(c))
    case Some{x}:
      True{}

def sa_tight(s: String, +q: Maybe<&2, Char>) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+c, t}:
      Bool.and(sa_tight.at(q, c), sa_tight(t, sa_step(c, q)))

def sa_usage() -> String:
  "Usage: /auto [status|off|<task>] or /auto on [--max-continuations <n|unlimited>] [--max-turns <n|unlimited>] [--max-tokens <n|unlimited>] [--timeout-ms <n|unlimited>] [--gate <command>] [--gate-retries <n>] [--gate-timeout-ms <n>] [--subagent-keep-alive-ms <n>]"

def sa_err(+head: String, w: String) -> String:
  String.concat([head, w, ". ", sa_usage()])

def sa_on(+l: String) -> Bool:
  Bool.or(String.eq(l, "on"), Bool.or(String.eq(l, "enable"), String.eq(l, "enabled")))

def sa_off(+l: String) -> Bool:
  Bool.or(String.eq(l, "off"), Bool.or(String.eq(l, "disable"), String.eq(l, "disabled")))

def sa_known(+n: String) -> Bool:
  Bool.or(String.eq(n, "max-continuations"), Bool.or(String.eq(n, "max-turns"), Bool.or(String.eq(n, "max-tokens"), Bool.or(String.eq(n, "timeout-ms"), Bool.or(String.eq(n, "gate"), Bool.or(String.eq(n, "gate-retries"), Bool.or(String.eq(n, "gate-timeout-ms"), String.eq(n, "subagent-keep-alive-ms"))))))))

def sa_raw.at(e: Bool, c: Char, r: String) -> String:
  match e:
    case True{}:
      SNil{}
    case False{}:
      SCon{c, r}

def sa_raw(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      sa_raw.at(Char.is_eq(c, '='), c, sa_raw(t))

def sa_name.at(a: Bool, d: Bool, +f: String) -> String:
  match a:
    case True{}:
      String.drop(f, 13n)
    case False{}:
      match d:
        case True{}:
          String.drop(f, 2n)
        case False{}:
          f

def sa_name(+f: String) -> String:
  sa_name.at(String.starts_with(f, "--autonomous-"), String.starts_with(f, "--"), f)

def sa_alone.at(st: Bool, on: Bool, off: Bool, s: String) -> Sa.Auto:
  match st:
    case True{}:
      Sa.AStatus{}
    case False{}:
      match on:
        case True{}:
          Sa.AOn{Sa.Conf{None{}, None{}, None{}, None{}, None{}, None{}}}
        case False{}:
          match off:
            case True{}:
              Sa.AOff{}
            case False{}:
              Sa.ATask{s}

def sa_alone(+l: String, s: String) -> Sa.Auto:
  sa_alone.at(String.eq(l, "status"), sa_on(l), sa_off(l), s)

def sa_after.at(e: Bool, t: String, r: String) -> String:
  match e:
    case True{}:
      t
    case False{}:
      r

def sa_after(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      sa_after.at(Char.is_eq(c, '='), t, sa_after(t))

def sa_value.next(f: Bool, v: String) -> Maybe<&2, String>:
  match f:
    case True{}:
      None{}
    case False{}:
      Some{v}

def sa_value.at(e: Bool, x: String, t: List<&2, String>) -> Maybe<&2, String>:
  match e:
    case True{}:
      Some{sa_after(x)}
    case False{}:
      match t:
        case Nil{}:
          None{}
        case +v <> u:
          sa_value.next(String.starts_with(v, "--"), v)

def sa_value(+x: String, t: List<&2, String>) -> Maybe<&2, String>:
  sa_value.at(String.contains(x, "="), x, t)

def sa_given(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{v}:
      Bool.not(String.is_empty(v))

def sa_prefix(p: Bool) -> String:
  match p:
    case True{}:
      "--autonomous-"
    case False{}:
      "--"

def sa_flag_name(k: Nat) -> String:
  match k:
    case 0n:
      "max-continuations"
    case 1n:
      "max-turns"
    case 2n:
      "max-tokens"
    case 3n:
      "timeout-ms"
    case 4n:
      "gate"
    case 5n:
      "gate-retries"
    case 6n:
      "gate-timeout-ms"
    case 7n+u:
      "subagent-keep-alive-ms"

def sa_ungroup.at(b: Bool, c: Char, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, r}

def sa_ungroup(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      sa_ungroup.at(Bool.or(Char.is_eq(c, ','), Char.is_eq(c, '_')), c, sa_ungroup(t))

def sa_lim_conf(k: Nat, l: Sa.Lim) -> Sa.Conf:
  match k:
    case 0n:
      Sa.Conf{Some{l}, Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, None{}, None{}}
    case 1n:
      Sa.Conf{Some{Sa.LUnl{}}, Some{l}, Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, None{}, None{}}
    case 2n:
      Sa.Conf{Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, Some{l}, Some{Sa.LUnl{}}, None{}, None{}}
    case 3n+u:
      Sa.Conf{Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, Some{Sa.LUnl{}}, Some{l}, None{}, None{}}

def sa_option.lim(k: Nat, +n: String, unl: Bool, num: Bool, d: String) -> Sa.Auto:
  match unl:
    case True{}:
      Sa.AOn{sa_lim_conf(k, Sa.LUnl{})}
    case False{}:
      match num:
        case True{}:
          Sa.AOn{sa_lim_conf(k, Sa.LNum{d})}
        case False{}:
          Sa.AErr{String.concat(["--", n, " must be a positive integer or \"unlimited\". ", sa_usage()])}

def sa_option.num(ok: Bool, +n: String, c: Sa.Conf) -> Sa.Auto:
  match ok:
    case True{}:
      Sa.AOn{c}
    case False{}:
      Sa.AErr{String.concat(["--", n, " must be a positive integer. ", sa_usage()])}

def sa_option.keep(ok: Bool, d: String) -> Sa.Auto:
  match ok:
    case True{}:
      Sa.AOn{Sa.Conf{None{}, None{}, None{}, None{}, None{}, Some{d}}}
    case False{}:
      Sa.AErr{String.concat(["--subagent-keep-alive-ms must be 0 or a positive integer up to 2147483647. ", sa_usage()])}

def sa_option(k: Nat, +v: String) -> Sa.Auto:
  match k:
    case 0n:
      sa_option.lim(0n, "max-continuations", String.eq(String.to_lower(v), "unlimited"), Sa.u64(sa_ungroup(v)), sa_ungroup(v))
    case 1n:
      sa_option.lim(1n, "max-turns", String.eq(String.to_lower(v), "unlimited"), Sa.u64(sa_ungroup(v)), sa_ungroup(v))
    case 2n:
      sa_option.lim(2n, "max-tokens", String.eq(String.to_lower(v), "unlimited"), Sa.u64(sa_ungroup(v)), sa_ungroup(v))
    case 3n:
      sa_option.lim(3n, "timeout-ms", String.eq(String.to_lower(v), "unlimited"), Sa.u64(sa_ungroup(v)), sa_ungroup(v))
    case 4n:
      Sa.AOn{Sa.Conf{None{}, None{}, None{}, None{}, Some{Sa.Gates{Some{[v]}, None{}, None{}}}, None{}}}
    case 5n:
      sa_option.num(Sa.u64(sa_ungroup(v)), "gate-retries", Sa.Conf{None{}, None{}, None{}, None{}, Some{Sa.Gates{None{}, Some{sa_ungroup(v)}, None{}}}, None{}})
    case 6n:
      sa_option.num(Sa.u64(sa_ungroup(v)), "gate-timeout-ms", Sa.Conf{None{}, None{}, None{}, None{}, Some{Sa.Gates{None{}, None{}, Some{sa_ungroup(v)}}}, None{}})
    case 7n+u:
      sa_option.keep(Sa.keep_ok(sa_ungroup(v)), sa_ungroup(v))

def sa_option_or_missing(k: Nat, +raw: String, v: String) -> Sa.Auto:
  match v:
    case SNil{}:
      Sa.AErr{sa_err("Missing value for ", raw)}
    case SCon{c, t}:
      sa_option(k, SCon{c, t})

law slash_args_words_split:
  for +s: String
  for cl: {sa_closed(s) == True{} : Bool}
  for +c: Char
  for cw: {sa_white(c) == True{} : Bool}
  for +t: String
  {Sa.words(String.append(s, SCon{c, t})) == List.append(&2, String, Sa.words(s), Sa.words(t)) : List<&2, String>}

law slash_args_words_one:
  for +c: Char
  for +t: String
  for ti: {sa_tight(SCon{c, t}, None{}) == True{} : Bool}
  {Sa.words(SCon{c, t}) == [sa_unquote(SCon{c, t}, None{})] : List<&2, String>}

law slash_args_auto_none:
  for +s: String
  for ws: {Sa.words(s) == [] : List<&2, String>}
  {Sa.auto(s) == Sa.AStatus{} : Sa.Auto}

law slash_args_auto_alone:
  for +s: String
  for +w: String
  for ws: {Sa.words(s) == [w] : List<&2, String>}
  {Sa.auto(s) == sa_alone(String.to_lower(w), s) : Sa.Auto}

law slash_args_auto_more:
  for +s: String
  for +w: String
  for +v: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> v <> t : List<&2, String>}
  for k: {Bool.or(String.eq(String.to_lower(w), "status"), sa_off(String.to_lower(w))) == True{} : Bool}
  {Sa.auto(s) == Sa.AErr{sa_err("Unexpected autonomous argument: ", v)} : Sa.Auto}

law slash_args_auto_task:
  for +s: String
  for +w: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> t : List<&2, String>}
  for k: {Bool.or(String.eq(String.to_lower(w), "status"), Bool.or(sa_on(String.to_lower(w)), sa_off(String.to_lower(w)))) == False{} : Bool}
  {Sa.auto(s) == Sa.ATask{s} : Sa.Auto}

law slash_args_auto_unexpected:
  for +s: String
  for +w: String
  for +x: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> x <> t : List<&2, String>}
  for k: {sa_on(String.to_lower(w)) == True{} : Bool}
  for d: {String.starts_with(x, "--") == False{} : Bool}
  {Sa.auto(s) == Sa.AErr{sa_err("Unexpected autonomous argument: ", x)} : Sa.Auto}

law slash_args_auto_unknown:
  for +s: String
  for +w: String
  for +x: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> x <> t : List<&2, String>}
  for k: {sa_on(String.to_lower(w)) == True{} : Bool}
  for d: {String.starts_with(x, "--") == True{} : Bool}
  for u: {sa_known(sa_name(sa_raw(x))) == False{} : Bool}
  {Sa.auto(s) == Sa.AErr{sa_err("Unknown autonomous budget flag: ", sa_raw(x))} : Sa.Auto}

law slash_args_auto_missing:
  for +s: String
  for +w: String
  for +x: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> x <> t : List<&2, String>}
  for k: {sa_on(String.to_lower(w)) == True{} : Bool}
  for d: {String.starts_with(x, "--") == True{} : Bool}
  for u: {sa_known(sa_name(sa_raw(x))) == True{} : Bool}
  for g: {sa_given(sa_value(x, t)) == False{} : Bool}
  {Sa.auto(s) == Sa.AErr{sa_err("Missing value for ", sa_raw(x))} : Sa.Auto}

law slash_args_auto_option:
  for +s: String
  for +w: String
  for +p: Bool
  for +k: Nat
  for +v: String
  for ws: {Sa.words(s) == [w, String.append(sa_prefix(p), String.append(sa_flag_name(k), SCon{'=', v}))] : List<&2, String>}
  for on: {sa_on(String.to_lower(w)) == True{} : Bool}
  {Sa.auto(s) == sa_option_or_missing(k, String.append(sa_prefix(p), sa_flag_name(k)), v) : Sa.Auto}

type SaOpt is Data:
  SaOpt{p: Bool, k: Nat, e: Bool, v: String}

def sa_opt_words.at(e: Bool, f: String, v: String) -> List<&2, String>:
  match e:
    case True{}:
      [String.append(f, SCon{'=', v})]
    case False{}:
      [f, v]

def sa_opt_words(o: SaOpt) -> List<&2, String>:
  match o:
    case SaOpt{p, k, e, v}:
      sa_opt_words.at(e, String.append(sa_prefix(p), sa_flag_name(k)), v)

def sa_opts_words(os: List<&2, SaOpt>) -> List<&2, String>:
  match os:
    case Nil{}:
      Nil{}
    case o <> t:
      List.append(&2, String, sa_opt_words(o), sa_opts_words(t))

def sa_is_on(a: Sa.Auto) -> Bool:
  match a:
    case Sa.AOn{c}:
      True{}
    case Sa.AStatus{}:
      False{}
    case Sa.AOff{}:
      False{}
    case Sa.AErr{x}:
      False{}
    case Sa.ATask{x}:
      False{}

def sa_is_err(a: Sa.Auto) -> Bool:
  match a:
    case Sa.AErr{x}:
      True{}
    case Sa.AStatus{}:
      False{}
    case Sa.AOn{c}:
      False{}
    case Sa.AOff{}:
      False{}
    case Sa.ATask{x}:
      False{}

def sa_opt_given(o: SaOpt) -> Bool:
  match o:
    case SaOpt{p, k, e, +v}:
      Bool.and(Bool.not(String.is_empty(v)), Bool.or(e, Bool.not(String.starts_with(v, "--"))))

def sa_opt_read(o: SaOpt) -> Sa.Auto:
  match o:
    case SaOpt{p, k, e, v}:
      sa_option(k, v)

def sa_opt_ok(+o: SaOpt) -> Bool:
  Bool.and(sa_opt_given(o), sa_is_on(sa_opt_read(o)))

def sa_opts_ok(os: List<&2, SaOpt>) -> Bool:
  match os:
    case Nil{}:
      True{}
    case o <> t:
      Bool.and(sa_opt_ok(o), sa_opts_ok(t))

def sa_named.at(b: Bool, v: String) -> Maybe<&2, String>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      None{}

def sa_named(o: SaOpt, +k: Nat) -> Maybe<&2, String>:
  match o:
    case SaOpt{p, j, e, v}:
      sa_named.at(String.eq(sa_flag_name(j), sa_flag_name(k)), v)

def sa_pick(m: Maybe<&2, String>, n: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case Some{x}:
      Some{x}
    case None{}:
      n

def sa_last(os: List<&2, SaOpt>, +k: Nat) -> Maybe<&2, String>:
  match os:
    case Nil{}:
      None{}
    case o <> t:
      sa_pick(sa_last(t, k), sa_named(o, k))

def sa_cmds.at(m: Maybe<&2, String>, r: List<&2, String>) -> List<&2, String>:
  match m:
    case Some{v}:
      v <> r
    case None{}:
      r

def sa_cmds(os: List<&2, SaOpt>) -> List<&2, String>:
  match os:
    case Nil{}:
      Nil{}
    case o <> t:
      sa_cmds.at(sa_named(o, 4n), sa_cmds(t))

def sa_lim.at(u: Bool, v: String) -> Sa.Lim:
  match u:
    case True{}:
      Sa.LUnl{}
    case False{}:
      Sa.LNum{sa_ungroup(v)}

def sa_lim(+v: String) -> Sa.Lim:
  sa_lim.at(String.eq(String.to_lower(v), "unlimited"), v)

def sa_is_some(m: Maybe<&2, String>) -> Bool:
  match m:
    case Some{x}:
      True{}
    case None{}:
      False{}

def sa_limit(m: Maybe<&2, String>, n: Bool) -> Maybe<&2, Sa.Lim>:
  match m:
    case Some{v}:
      Some{sa_lim(v)}
    case None{}:
      match n:
        case True{}:
          Some{Sa.LUnl{}}
        case False{}:
          None{}

def sa_digits_of(m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case Some{v}:
      Some{sa_ungroup(v)}
    case None{}:
      None{}

def sa_gates.at(b: Bool, r: Maybe<&2, String>, t: Maybe<&2, String>) -> Maybe<&2, Sa.Gates>:
  match b:
    case True{}:
      Some{Sa.Gates{None{}, r, t}}
    case False{}:
      None{}

def sa_gates(cmds: List<&2, String>, +r: Maybe<&2, String>, +t: Maybe<&2, String>) -> Maybe<&2, Sa.Gates>:
  match cmds:
    case Nil{}:
      sa_gates.at(Bool.or(sa_is_some(r), sa_is_some(t)), r, t)
    case c <> u:
      Some{Sa.Gates{Some{c <> u}, r, t}}

def sa_conf_of(+m0: Maybe<&2, String>, +m1: Maybe<&2, String>, +m2: Maybe<&2, String>, +m3: Maybe<&2, String>, cmds: List<&2, String>, m5: Maybe<&2, String>, m6: Maybe<&2, String>, m7: Maybe<&2, String>) -> Sa.Conf:
  +n = Bool.or(Bool.or(sa_is_some(m0), sa_is_some(m1)), Bool.or(sa_is_some(m2), sa_is_some(m3)))
  Sa.Conf{sa_limit(m0, n), sa_limit(m1, n), sa_limit(m2, n), sa_limit(m3, n), sa_gates(cmds, sa_digits_of(m5), sa_digits_of(m6)), sa_digits_of(m7)}

def sa_read_conf(+os: List<&2, SaOpt>) -> Sa.Conf:
  sa_conf_of(sa_last(os, 0n), sa_last(os, 1n), sa_last(os, 2n), sa_last(os, 3n), sa_cmds(os), sa_last(os, 5n), sa_last(os, 6n), sa_last(os, 7n))

law slash_args_auto_options:
  for +s: String
  for +w: String
  for +os: List<&2, SaOpt>
  for ws: {Sa.words(s) == w <> sa_opts_words(os) : List<&2, String>}
  for on: {sa_on(String.to_lower(w)) == True{} : Bool}
  for +ok: {sa_opts_ok(os) == True{} : Bool}
  {Sa.auto(s) == Sa.AOn{sa_read_conf(os)} : Sa.Auto}

law slash_args_auto_bad_value:
  for +s: String
  for +w: String
  for +o: SaOpt
  for +r: List<&2, String>
  for ws: {Sa.words(s) == w <> List.append(&2, String, sa_opt_words(o), r) : List<&2, String>}
  for on: {sa_on(String.to_lower(w)) == True{} : Bool}
  for g: {sa_opt_given(o) == True{} : Bool}
  for b: {sa_is_on(sa_opt_read(o)) == False{} : Bool}
  {Sa.auto(s) == sa_opt_read(o) : Sa.Auto}

law slash_args_auto_first_error:
  for +s: String
  for +s2: String
  for +w: String
  for +os: List<&2, SaOpt>
  for +r: List<&2, String>
  for ws: {Sa.words(s) == w <> List.append(&2, String, sa_opts_words(os), r) : List<&2, String>}
  for ws2: {Sa.words(s2) == w <> r : List<&2, String>}
  for +on: {sa_on(String.to_lower(w)) == True{} : Bool}
  for +ok: {sa_opts_ok(os) == True{} : Bool}
  for er: {sa_is_err(Sa.auto(s2)) == True{} : Bool}
  {Sa.auto(s) == Sa.auto(s2) : Sa.Auto}

def sa_digits(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Char.is_digit(c), sa_digits(t))

def sa_lead(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, t}:
      Bool.and(Bool.and(Char.is_digit(c), Bool.not(Char.is_eq(c, '0'))), sa_digits(t))

def sa_dval(c: Char) -> Nat:
  Nat.sub(U32.to_nat(Char.to_u32(c)), 48n)

def sa_number(s: String) -> Nat:
  match s:
    case SNil{}:
      0n
    case SCon{c, +t}:
      Nat.add(Nat.mul(sa_dval(c), Nat.pow(10n, String.length(t))), sa_number(t))

law slash_args_digits_value:
  for +d: Char
  for +t: String
  for +dz: {Bool.and(Char.is_digit(d), Bool.not(Char.is_eq(d, '0'))) == True{} : Bool}
  for td: {sa_digits(t) == True{} : Bool}
  {Sa.u64(SCon{d, t}) == Nat.is_le(sa_number(SCon{d, t}), sa_number("18446744073709551615")) : Bool} &
  {Sa.keep_ok(SCon{d, t}) == Nat.is_le(sa_number(SCon{d, t}), sa_number("2147483647")) : Bool}

law slash_args_digits_refused:
  for +s: String
  for n: {sa_lead(s) == False{} : Bool}
  {Sa.u64(s) == False{} : Bool} & {Sa.keep_ok(s) == String.eq(s, "0") : Bool}

law slash_args_auto_errors_example:
  {[Sa.auto("status x"), Sa.auto("on x"), Sa.auto("on --no 1"), Sa.auto("on --gate"), Sa.auto("on --max-turns=0"), Sa.auto("on --gate-retries=unlimited")] == [Sa.AErr{String.append("Unexpected autonomous argument: x. ", sa_usage())}, Sa.AErr{String.append("Unexpected autonomous argument: x. ", sa_usage())}, Sa.AErr{String.append("Unknown autonomous budget flag: --no. ", sa_usage())}, Sa.AErr{String.append("Missing value for --gate. ", sa_usage())}, Sa.AErr{String.append("--max-turns must be a positive integer or \"unlimited\". ", sa_usage())}, Sa.AErr{String.append("--gate-retries must be a positive integer. ", sa_usage())}] : List<&2, Sa.Auto>}

law slash_args_words_example:
  {[Sa.words("a \"b c\" 'd e' \"\""), Sa.words("  "), Sa.words("a'b'c d")] == [["a", "b c", "d e", ""], [], ["abc", "d"]] : List<&2, List<&2, String>>}

def sa_skip.at(skip: Bool, c: Char, t: String, rest: String) -> String:
  match skip:
    case True{}:
      rest
    case False{}:
      SCon{c, t}

def sa_skip(s: String, +white: Bool) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      match white:
        case True{}:
          sa_skip.at(sa_white(c), c, t, sa_skip(t, True{}))
        case False{}:
          sa_skip.at(Bool.not(sa_white(c)), c, t, sa_skip(t, False{}))

def sa_tail(s: String) -> String:
  sa_skip(sa_skip(sa_skip(s, True{}), False{}), True{})

def sa_command_strict(ws: List<&2, String>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case w <> Nil{}:
      True{}
    case w <> +x <> t:
      Bool.or(Bool.not(sa_on(String.to_lower(w))), Bool.and(String.starts_with(x, "-"), Bool.or(Bool.not(String.eq(x, "--")), List.is_empty(&2, String, t))))

law slash_args_command_prompt:
  for +s: String
  for +w: String
  for +x: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> x <> t : List<&2, String>}
  for on: {sa_on(String.to_lower(w)) == True{} : Bool}
  for plain: {String.starts_with(x, "-") == False{} : Bool}
  {Sa.auto_command(s) == Sa.ATask{sa_tail(s)} : Sa.Auto}

law slash_args_command_literal:
  for +s: String
  for +w: String
  for +x: String
  for +t: List<&2, String>
  for ws: {Sa.words(s) == w <> "--" <> x <> t : List<&2, String>}
  for on: {sa_on(String.to_lower(w)) == True{} : Bool}
  {Sa.auto_command(s) == Sa.ATask{sa_tail(sa_tail(s))} : Sa.Auto}

law slash_args_command_strict:
  for +s: String
  for strict: {sa_command_strict(Sa.words(s)) == True{} : Bool}
  {Sa.auto_command(s) == Sa.auto(s) : Sa.Auto}
