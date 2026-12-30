import Base
import ../bend/infer.bend as If
import ../bend/infer_guard.bend as M
import ../bend/ffi_infer_guard.bend as FG
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def skip(n: Nat, s: List<&2, Nat>) -> List<&2, Nat>:
  match n:
    case 0n:
      s
    case 1n+j:
      match s:
        case Nil{}:
          Nil{}
        case x <> rest:
          skip(j, rest)

def agree(m: Nat, a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match m:
    case 0n:
      True{}
    case 1n+j:
      match a:
        case Nil{}:
          False{}
        case x <> ra:
          match b:
            case Nil{}:
              False{}
            case y <> rb:
              Bool.and(Nat.is_eq(x, y), agree(j, ra, rb))

law infer_guard_periods:
  for +k: Nat
  for +q: Nat
  for lo: {Nat.is_le(Nat.mul(1n+q, 4n), k) == True{} : Bool}
  for hi: {Nat.is_lt(k, Nat.mul(2n+q, 4n)) == True{} : Bool}
  {If.periods(k) == 1n+q : Nat}

law infer_guard_periods_small:
  for +k: Nat
  for lo: {Nat.is_lt(k, 8n) == True{} : Bool}
  {If.periods(k) == 1n : Nat}

def least.pick(m: Maybe<&2, Nat>, ok: Bool, p: Nat) -> Maybe<&2, Nat>:
  match m:
    case Some{d}:
      Some{d}
    case None{}:
      match ok:
        case True{}:
          Some{p}
        case False{}:
          None{}

def least(+s: List<&2, Nat>, +k: Nat, n: Nat) -> Maybe<&2, Nat>:
  match n:
    case 0n:
      None{}
    case 1n++q:
      least.pick(least(s, k, q), agree(Nat.sub(k, 1n+q), s, skip(1n+q, s)), 1n+q)

def feed_spec.of(m: Maybe<&2, Nat>, k: Nat, s: List<&2, Nat>, n: Nat) -> M.Next:
  match m:
    case None{}:
      M.Goes{M.St{k, s, 1n+n}}
    case Some{p}:
      M.Cuts{1n+n, p}

def feed_spec(st: M.St, x: Nat) -> M.Next:
  match st:
    case M.St{+k, seen, n}:
      +s = {x <> seen : List<&2, Nat>}
      feed_spec.of(least(s, k, If.periods(k)), k, s, n)

law infer_guard_feed_exact:
  for st: M.St
  for x: Nat
  {M.feed(st, x) == feed_spec(st, x) : M.Next}

def drive(xs: List<&2, Nat>, nx: M.Next) -> If.Cut:
  match xs nx:
    case _ M.Cuts{at, p}:
      If.CutAt{at}
    case Nil{} M.Goes{st}:
      If.Whole{}
    case x <> rest M.Goes{st}:
      drive(rest, M.feed(st, x))

law infer_guard_steps:
  for xs: List<&2, Nat>
  for +k: Nat
  {drive(xs, M.Goes{M.start(k)}) == If.guard(xs, k) : If.Cut}

def spell_open(k: Nat) -> String:
  Wr.put_nat(k, "")

def spell_chunk(x: Nat) -> String:
  Wr.put_nat(x, "")

def spell_cut(at: Nat, p: Nat) -> String:
  Wr.put_nat(1n, Wr.put_nat(at, Wr.put_nat(p, "")))

def spell_next(n: M.Next) -> FG.St & String:
  match n:
    case M.Goes{g}:
      (FG.Live{g}, Wr.put_nat(0n, ""))
    case M.Cuts{+at, +p}:
      (FG.Ended{at, p}, spell_cut(at, p))

def read_nat.end(whole: Bool, n: Nat) -> Maybe<&2, Nat>:
  match whole:
    case True{}:
      Some{n}
    case False{}:
      None{}

def read_nat.whole(d: Wr.Dec<Nat>) -> Maybe<&2, Nat>:
  match d:
    case Wr.Got{n, s}:
      read_nat.end(Wr.end(s), n)
    case Wr.Bad{}:
      None{}

def read_nat(s: String) -> Maybe<&2, Nat>:
  read_nat.whole(Wr.get_nat(s))

law infer_guard_ffi_open:
  for +k: Nat
  for fits: {LawsBase.wire_fits(k) == True{} : Bool}
  {FG.open(spell_open(k)) == (FG.Live{M.start(k)}, "") : FG.St & String}

law infer_guard_ffi_open_malformed_exact:
  for +s: String
  for no: {read_nat(s) == None{} : Maybe<&2, Nat>}
  {FG.open(s) == (FG.Shut{}, SCon{'E', SCon{' ', "infer_guard: malformed window"}}) : FG.St & String}

law infer_guard_ffi_step:
  for +g: M.St
  for +x: Nat
  for fits: {LawsBase.wire_fits(x) == True{} : Bool}
  {FG.step(FG.Live{g}, spell_chunk(x)) == spell_next(M.feed(g, x)) : FG.St & String}

law infer_guard_ffi_step_malformed_exact:
  for +g: M.St
  for +s: String
  for no: {read_nat(s) == None{} : Maybe<&2, Nat>}
  {FG.step(FG.Live{g}, s) == (FG.Live{g}, SCon{'E', SCon{' ', "infer_guard: malformed chunk"}}) : FG.St & String}

def feed(ins: List<&2, String>, r: FG.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> feed(t, FG.step(st, i))

law infer_guard_ffi_stays_cut:
  for +g: M.St
  for +x: Nat
  for +at: Nat
  for +p: Nat
  for +ins: List<&2, String>
  for fits: {LawsBase.wire_fits(x) == True{} : Bool}
  for cut: {M.feed(g, x) == M.Cuts{at, p} : M.Next}
  {feed(ins, FG.step(FG.Live{g}, spell_chunk(x))) == List.replicate(String, 1n+List.length(&2, String, ins), spell_cut(at, p)) : List<&2, String>}

law infer_guard_ffi_refused_run:
  for +s: String
  for +ins: List<&2, String>
  for no: {LawsBase.wire_opens_err(Pair.snd(FG.St, String, FG.open(s))) == True{} : Bool}
  {feed(ins, FG.open(s)) == SCon{'E', SCon{' ', "infer_guard: malformed window"}} <> List.replicate(String, List.length(&2, String, ins), SCon{'E', SCon{' ', "infer_guard: the open was refused"}}) : List<&2, String>}

law infer_guard_ffi_example:
  {feed(["7,", "7,", "7,", "8,"], FG.open("3,")) == ["", "0,", "0,", "1,3,1,", "1,3,1,"] : List<&2, String>} &
  {feed(["1,", "2,", "1,", "2,", "1,", "2,", "1,", "2,"], FG.open("8,")) == ["", "0,", "0,", "0,", "0,", "0,", "0,", "0,", "1,8,2,"] : List<&2, String>} &
  {feed(["1,", "2,", "x", "3,", "3,"], FG.open("2,")) == ["", "0,", "0,", SCon{'E', SCon{' ', "infer_guard: malformed chunk"}}, "0,", "1,4,1,"] : List<&2, String>} &
  {feed(["1,"], FG.open("2")) == [SCon{'E', SCon{' ', "infer_guard: malformed window"}}, SCon{'E', SCon{' ', "infer_guard: the open was refused"}}] : List<&2, String>}
