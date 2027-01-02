import Base
import ./wire.bend as W
import ./effect_owner.bend as E

type Req is Data:
  QRoute{child: Bool, parent: Bool}
  QAdmit{
    same_root: Bool,
    run_ok: Bool,
    origin_is_root: Bool,
    has_agent: Bool,
    agent_id: Nat,
    root: Nat,
    origin: Nat,
    key: Nat,
    run: Nat,
    exists: Bool,
    same_identity: Bool,
    existing_id: Nat,
    count: Nat
  }

type Args is Data:
  Args{
    a: Nat,
    b: Nat,
    c: Nat,
    d: Nat,
    e: Nat,
    f: Nat,
    g: Nat,
    h: Nat,
    i: Nat,
    j: Nat,
    k: Nat,
    l: Nat,
    m: Nat
  }

def err() -> String:
  W.err("effect_owner: malformed request")

def flag_bool(eq: Bool) -> Bool:
  match eq:
    case True{}:
      True{}
    case False{}:
      False{}

def flag(n: Nat) -> Bool:
  flag_bool(Nat.is_eq(n, 1n))

def flag_ok(n: Nat) -> Bool:
  Nat.is_lt(n, 2n)

def flags_ok(args: Args) -> Bool:
  match args:
    case Args{a, b, c, d, _, _, _, _, _, j, k, _, _}:
      Bool.and(flag_ok(a), Bool.and(flag_ok(b), Bool.and(flag_ok(c), Bool.and(flag_ok(d), Bool.and(flag_ok(j), flag_ok(k))))))

def route_out(r: E.Route) -> String:
  match r:
    case E.Local{}:
      W.put_nat(0n, "")
    case E.Relay{}:
      W.put_nat(1n, "")
    case E.Refuse{}:
      W.put_nat(2n, "")

def admit_out(o: E.Outcome) -> String:
  match o:
    case E.New{id, entry}:
      W.put_nat(0n, W.put_nat(id, ""))
    case E.Known{id}:
      W.put_nat(1n, W.put_nat(id, ""))
    case E.Refused{why}:
      W.put_nat(2n, W.put_nat(why, ""))

def admit_args(acc: Args, index: Nat, value: Nat) -> Args:
  match acc:
    case Args{a, b, c, d, e, f, g, h, i, j, k, l, m}:
      match index:
        case 0n:
          Args{value, b, c, d, e, f, g, h, i, j, k, l, m}
        case 1n:
          Args{a, value, c, d, e, f, g, h, i, j, k, l, m}
        case 2n:
          Args{a, b, value, d, e, f, g, h, i, j, k, l, m}
        case 3n:
          Args{a, b, c, value, e, f, g, h, i, j, k, l, m}
        case 4n:
          Args{a, b, c, d, value, f, g, h, i, j, k, l, m}
        case 5n:
          Args{a, b, c, d, e, value, g, h, i, j, k, l, m}
        case 6n:
          Args{a, b, c, d, e, f, value, h, i, j, k, l, m}
        case 7n:
          Args{a, b, c, d, e, f, g, value, i, j, k, l, m}
        case 8n:
          Args{a, b, c, d, e, f, g, h, value, j, k, l, m}
        case 9n:
          Args{a, b, c, d, e, f, g, h, i, value, k, l, m}
        case 10n:
          Args{a, b, c, d, e, f, g, h, i, j, value, l, m}
        case 11n:
          Args{a, b, c, d, e, f, g, h, i, j, k, value, m}
        case 12n:
          Args{a, b, c, d, e, f, g, h, i, j, k, l, value}
        case 13n+x:
          Args{a, b, c, d, e, f, g, h, i, j, k, l, m}

def take_finish(ok: Bool, acc: Args) -> Maybe<&2, Args>:
  match ok:
    case True{}:
      Some{acc}
    case False{}:
      None{}

def take_args(xs: List<&2, Nat>, acc: Args, +index: Nat) -> Maybe<&2, Args>:
  match xs:
    case Nil{}:
      take_finish(Nat.is_eq(index, 13n), acc)
    case x <> rest:
      take_args(rest, admit_args(acc, index, x), 1n+index)

def admit_flag_ready(ok: Bool, args: Args) -> String:
  match ok:
    case True{}:
      match args:
        case Args{a, b, c, d, e, f, g, h, i, j, k, l, m}:
          admit_out(E.admit(flag(a), flag(b), flag(c), flag(d), e, f, g, h, i, flag(j), flag(k), l, m))
    case False{}:
      err()

def admit_end(end: Bool, +args: Args) -> String:
  match end:
    case True{}:
      admit_flag_ready(flags_ok(args), args)
    case False{}:
      err()

def admit_checked(args: Args, rest: String) -> String:
  admit_end(W.end(rest), args)

def admit_args_dec(m: Maybe<&2, Args>, rest: String) -> String:
  match m:
    case Some{args}:
      admit_checked(args, rest)
    case None{}:
      err()

def admit_ready(xs: List<&2, Nat>, rest: String, acc: Args, index: Nat) -> String:
  admit_args_dec(take_args(xs, acc, index), rest)

def admit_dec(d: W.Dec<List<&2, Nat>>) -> String:
  match d:
    case W.Got{xs, rest}:
      admit_ready(xs, rest, Args{0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n, 0n}, 0n)
    case W.Bad{}:
      err()

def route_flag_ready(ok: Bool, child_tag: Nat, parent_tag: Nat) -> String:
  match ok:
    case True{}:
      route_out(E.route(flag(child_tag), flag(parent_tag)))
    case False{}:
      err()

def route_end(end: Bool, ok: Bool, child_tag: Nat, parent_tag: Nat) -> String:
  match end:
    case True{}:
      route_flag_ready(ok, child_tag, parent_tag)
    case False{}:
      err()

def route_ready(ok: Bool, child_tag: Nat, parent_tag: Nat, rest: String) -> String:
  route_end(W.end(rest), ok, child_tag, parent_tag)

def route_parent(+child_tag: Nat, d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{+parent_tag, rest}:
      route_ready(Bool.and(Nat.is_lt(child_tag, 2n), Nat.is_lt(parent_tag, 2n)), child_tag, parent_tag, rest)
    case W.Bad{}:
      err()

def route_req(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{child_tag, rest}:
      route_parent(child_tag, W.get_nat(rest))
    case W.Bad{}:
      err()

def admit_from(tag: Nat, rest: String) -> String:
  match tag:
    case 1n:
      admit_dec(W.get_list(~Nat, ~W.get_nat, rest))
    case other:
      err()

def route_from(tag: Nat, rest: String) -> String:
  match tag:
    case 0n:
      route_req(W.get_nat(rest))
    case 1n+p:
      admit_from(tag, rest)

def ffi_dec(d: W.Dec<Nat>) -> String:
  match d:
    case W.Got{tag, rest}:
      route_from(tag, rest)
    case W.Bad{}:
      err()

def ffi(s: String) -> String:
  ffi_dec(W.get_nat(s))
