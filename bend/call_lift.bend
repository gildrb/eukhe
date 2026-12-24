import Base

type Op is Data:
  Rename{from: String, to: String}
  Fill{key: String, json: String}

type Step is Data:
  Step{from: String, to: String, ops: List<&2, Op>}

type Fam is Data:
  Fam{name: String, current: String, steps: List<&2, Step>}

type Call is Data:
  Call{family: String, rev: String, keys: List<&2, String>}

type Arg is Data:
  Kept{index: Nat, key: String}
  Added{key: String, json: String}

type Receipt is Data:
  Renamed{from: String, to: String}
  Clashed{from: String, to: String}
  Filled{key: String}

type Lift is Data:
  Unknown{}
  Current{}
  Stranded{}
  Lifted{rev: String, args: List<&2, Arg>, receipts: List<&2, Receipt>}

type St is Data:
  St{args: List<&2, Arg>, receipts: List<&2, Receipt>}

def table() -> List<&2, Fam>:
  [Fam{"bash", "1", []}, Fam{"read", "1", []}, Fam{"write", "1", []}, Fam{"edit", "hl.1", []}, Fam{"grep", "1", []}, Fam{"glob", "1", []}, Fam{"python", "1", []}, Fam{"dyn", "1", []}, Fam{"zoom", "2", [Step{"1", "2", []}]}, Fam{"date", "1", []}, Fam{"remote", "1", []}]

def fam_of.pick(hit: Bool, x: Fam, rest: Maybe<&2, Fam>) -> Maybe<&2, Fam>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      rest

def fam_of(t: List<&2, Fam>, +f: String) -> Maybe<&2, Fam>:
  match t:
    case Nil{}:
      None{}
    case Con{x, rest}:
      match x:
        case Fam{+n, c, s}:
          fam_of.pick(String.eq(n, f), Fam{n, c, s}, fam_of(rest, f))

def step_of.pick(hit: Bool, x: Step, rest: Maybe<&2, Step>) -> Maybe<&2, Step>:
  match hit:
    case True{}:
      Some{x}
    case False{}:
      rest

def step_of(ss: List<&2, Step>, +r: String) -> Maybe<&2, Step>:
  match ss:
    case Nil{}:
      None{}
    case Con{x, rest}:
      match x:
        case Step{+a, b, o}:
          step_of.pick(String.eq(a, r), Step{a, b, o}, step_of(rest, r))

def walk.join(ops: List<&2, Op>, arrived: Bool, rest: Maybe<&2, List<&2, Op>>) -> Maybe<&2, List<&2, Op>>:
  match arrived:
    case True{}:
      Some{ops}
    case False{}:
      match rest:
        case None{}:
          None{}
        case Some{more}:
          Some{List.append(&2, Op, ops, more)}

def walk(fuel: Nat, +ss: List<&2, Step>, +cur: String, found: Maybe<&2, Step>) -> Maybe<&2, List<&2, Op>>:
  match fuel:
    case 0n:
      None{}
    case 1n+f:
      match found:
        case None{}:
          None{}
        case Some{st}:
          match st:
            case Step{a, +b, o}:
              walk.join(o, String.eq(b, cur), walk(f, ss, cur, step_of(ss, b)))

def arg_key(a: Arg) -> String:
  match a:
    case Kept{i, k}:
      k
    case Added{k, j}:
      k

def arg_named(a: Arg, k: String) -> Arg:
  match a:
    case Kept{i, o}:
      Kept{i, k}
    case Added{o, j}:
      Added{k, j}

def has(args: List<&2, Arg>, +k: String) -> Bool:
  match args:
    case Nil{}:
      False{}
    case Con{+a, rest}:
      Bool.or(String.eq(arg_key(a), k), has(rest, k))

def rename.at(hit: Bool, a: Arg, rest: List<&2, Arg>, renamed: List<&2, Arg>, to: String) -> List<&2, Arg>:
  match hit:
    case True{}:
      Con{arg_named(a, to), rest}
    case False{}:
      Con{a, renamed}

def rename(args: List<&2, Arg>, +from: String, +to: String) -> List<&2, Arg>:
  match args:
    case Nil{}:
      Nil{}
    case Con{+a, +rest}:
      rename.at(String.eq(arg_key(a), from), a, rest, rename(rest, from, to), to)

def apply_op.rename(present: Bool, taken: Bool, +from: String, +to: String, +args: List<&2, Arg>, rs: List<&2, Receipt>) -> St:
  match present:
    case False{}:
      St{args, rs}
    case True{}:
      match taken:
        case True{}:
          St{args, List.append(&2, Receipt, rs, [Clashed{from, to}])}
        case False{}:
          St{rename(args, from, to), List.append(&2, Receipt, rs, [Renamed{from, to}])}

def apply_op.fill(present: Bool, +key: String, json: String, args: List<&2, Arg>, rs: List<&2, Receipt>) -> St:
  match present:
    case True{}:
      St{args, rs}
    case False{}:
      St{List.append(&2, Arg, args, [Added{key, json}]), List.append(&2, Receipt, rs, [Filled{key}])}

def apply_op(op: Op, st: St) -> St:
  match op:
    case Rename{+from, +to}:
      match st:
        case St{+args, rs}:
          apply_op.rename(has(args, from), has(args, to), from, to, args, rs)
    case Fill{+key, json}:
      match st:
        case St{+args, rs}:
          apply_op.fill(has(args, key), key, json, args, rs)

def apply_ops(ops: List<&2, Op>, st: St) -> St:
  match ops:
    case Nil{}:
      st
    case Con{op, rest}:
      apply_ops(rest, apply_op(op, st))

def kept(ks: List<&2, String>, +i: Nat) -> List<&2, Arg>:
  match ks:
    case Nil{}:
      Nil{}
    case Con{k, rest}:
      Con{Kept{i, k}, kept(rest, 1n+i)}

def lift.done(cur: String, st: St) -> Lift:
  match st:
    case St{a, rs}:
      Lifted{cur, a, rs}

def lift.path(cur: String, ks: List<&2, String>, path: Maybe<&2, List<&2, Op>>) -> Lift:
  match path:
    case None{}:
      Stranded{}
    case Some{ops}:
      lift.done(cur, apply_ops(ops, St{kept(ks, 0n), []}))

def lift.at(at: Bool, cur: String, ks: List<&2, String>, path: Maybe<&2, List<&2, Op>>) -> Lift:
  match at:
    case True{}:
      Current{}
    case False{}:
      lift.path(cur, ks, path)

def lift.fam(+r: String, ks: List<&2, String>, m: Maybe<&2, Fam>) -> Lift:
  match m:
    case None{}:
      Unknown{}
    case Some{x}:
      match x:
        case Fam{n, +cur, +ss}:
          lift.at(String.eq(r, cur), cur, ks, walk(List.length(&2, Step, ss), ss, cur, step_of(ss, r)))

def lift(t: List<&2, Fam>, c: Call) -> Lift:
  match c:
    case Call{f, r, ks}:
      lift.fam(r, ks, fam_of(t, f))
