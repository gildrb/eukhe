import Base
import ../../../bend/fsmode.bend as Fs
import ../../../bend/replace.bend as Rp
import ../../../bend/run/state.bend as RnState
import ../../../bend/run/step.bend as RnStep
import ../../../bend/semver.bend as Sv
import ../../../laws/command/paths.bend as Command
import ./bool.bend as LLogicBool
import ./logic.bend as LLogicLogic

def eq_of_is_eq(a: Nat, b: Nat, h: {Nat.is_eq(a, b) == True{} : Bool}) -> {a == b : Nat}:
  match a b:
    case 0n 0n:
      {==}
    case 0n 1n+q:
      LLogicLogic.absurd({0n == 1n+q : Nat}, h)
    case 1n+p 0n:
      LLogicLogic.absurd({1n+p == 0n : Nat}, h)
    case 1n+p 1n+q:
      Equal.cong(Nat, Nat, n => 1n+n, p, q, eq_of_is_eq(p, q, h))

def cb_eq(+a: List<&2, Nat>, +b: List<&2, Nat>, +e: {Command.cmd_eq(a, b) == True{} : Bool}) -> {a == b : List<&2, Nat>}:
  match a b:
    case Nil{} Nil{}:
      {==}
    case Nil{} Con{y, ys}:
      LLogicLogic.absurd({Nil{} == y <> ys : List<&2, Nat>}, e)
    case Con{x, xs} Nil{}:
      LLogicLogic.absurd({x <> xs == Nil{} : List<&2, Nat>}, e)
    case Con{+x, +xs} Con{+y, +ys}:
      %eq_of_is_eq(x, y, LLogicBool.and_l(Nat.is_eq(x, y), Command.cmd_eq(xs, ys), e)) : {x <> xs == _ <> ys : List<&2, Nat>}
      %cb_eq(xs, ys, LLogicBool.and_r(Nat.is_eq(x, y), Command.cmd_eq(xs, ys), e)) : {x <> xs == x <> _ : List<&2, Nat>}
      {==}

def cb_path_eq(+a: List<&2, List<&2, Nat>>, +b: List<&2, List<&2, Nat>>, +e: {Command.cmd_path_eq(a, b) == True{} : Bool}) -> {a == b : List<&2, List<&2, Nat>>}:
  match a b:
    case Nil{} Nil{}:
      {==}
    case Nil{} Con{y, ys}:
      LLogicLogic.absurd({Nil{} == y <> ys : List<&2, List<&2, Nat>>}, e)
    case Con{x, xs} Nil{}:
      LLogicLogic.absurd({x <> xs == Nil{} : List<&2, List<&2, Nat>>}, e)
    case Con{+x, +xs} Con{+y, +ys}:
      %cb_eq(x, y, LLogicBool.and_l(Command.cmd_eq(x, y), Command.cmd_path_eq(xs, ys), e)) : {x <> xs == _ <> ys : List<&2, List<&2, Nat>>}
      %cb_path_eq(xs, ys, LLogicBool.and_r(Command.cmd_eq(x, y), Command.cmd_path_eq(xs, ys), e)) : {x <> xs == x <> _ : List<&2, List<&2, Nat>>}
      {==}

def wo_value(ds: List<&2, Nat>) -> Nat:
  match ds:
    case Nil{}:
      0n
    case Con{d, t}:
      Nat.add(d, Nat.mul(10n, wo_value(t)))

def wn_sub(a: Nat, b: Nat) -> Nat:
  match a b:
    case 0n 0n:
      0n
    case 0n 1n+q:
      0n
    case 1n+p 0n:
      1n+p
    case 1n+p 1n+q:
      wn_sub(p, q)

def pa.succ(-a: Nat, -b: Nat, e: {a == b : Nat}) -> {1n+a == 1n+b : Nat}:
  %e : {1n+a == 1n+_ : Nat}
  {==}

def pred(n: Nat) -> Nat:
  match n:
    case 0n:
      0n
    case 1n+p:
      p

def succ_inj(-a: Nat, -b: Nat, e: {1n+a == 1n+b : Nat}) -> {a == b : Nat}:
  Equal.cong(Nat, Nat, pred, 1n+a, 1n+b, e)

def Q(+P: Nat) -> Nat:
  2n+P

def B(+P: Nat, c: Nat, u: Nat) -> Nat:
  Nat.add(Nat.mul(c, 1n+Q(P)), Nat.mul(u, Q(P)))

def gen(+P: Nat, ph: RnState.Ph, c: Nat, u: Nat, p: Nat) -> Nat:
  match ph:
    case RnState.Prepare{}:
      Nat.add(Q(P), B(P, c, u))
    case RnState.Call{}:
      1n+Nat.add(p, B(P, c, u))
    case RnState.Compact{over}:
      1n+Nat.add(Q(P), B(P, c, u))
    case RnState.Tools{}:
      0n
    case RnState.Answered{}:
      0n
    case RnState.Aborted{}:
      0n
    case RnState.Failed{why}:
      0n

def G(+P: Nat, +U: Nat) -> Nat:
  1n+gen(P, RnState.Prepare{}, 1n, U, 0n)

def M.ph(+P: Nat, +U: Nat, ph: RnState.Ph, +r: Nat, +c: Nat, +u: Nat, +p: Nat) -> Nat:
  match ph:
    case RnState.Prepare{}:
      Nat.add(gen(P, RnState.Prepare{}, c, u, p), 1n+Nat.mul(r, G(P, U)))
    case RnState.Call{}:
      Nat.add(gen(P, RnState.Call{}, c, u, p), 1n+Nat.mul(r, G(P, U)))
    case RnState.Compact{over}:
      Nat.add(gen(P, RnState.Compact{over}, c, u, p), 1n+Nat.mul(r, G(P, U)))
    case RnState.Tools{}:
      Nat.add(gen(P, RnState.Tools{}, c, u, p), 1n+Nat.mul(r, G(P, U)))
    case RnState.Answered{}:
      0n
    case RnState.Aborted{}:
      0n
    case RnState.Failed{why}:
      0n

def M(+cfg: RnState.Cfg, s: RnState.St) -> Nat:
  match cfg s:
    case RnState.Cfg{cap, pp, aa, nn} RnState.St{ph, r, c, a, n, p}:
      M.ph(pp, Nat.add(aa, nn), ph, r, c, Nat.add(a, n), p)

def X(+P: Nat, +U: Nat, r: Nat) -> Nat:
  Nat.mul(r, G(P, U))

def K.prepare_cut(+P: Nat, cut: Bool, c: Nat) -> Nat:
  match cut c:
    case True{} 1n+d:
      1n+P
    case True{} 0n:
      0n
    case False{} c:
      0n

def K.prepare(+P: Nat, reply: RnState.Reply, c: Nat) -> Nat:
  match reply:
    case RnState.Overflow{cut}:
      K.prepare_cut(P, cut, c)
    case RnState.Plain{}:
      0n
    case RnState.Calls{}:
      0n
    case RnState.Deferred{}:
      0n
    case RnState.Error{retryable, noted}:
      0n

def K.call_end(+P: Nat, +U: Nat, +r: Nat, +c: Nat, +u: Nat, +p: Nat) -> Nat:
  Nat.add(gen(P, RnState.Call{}, c, u, p), X(P, U, r))

def K.retry(+P: Nat, +U: Nat, retryable: Bool, +r: Nat, +c: Nat, a: Nat, +n: Nat, +p: Nat) -> Nat:
  match retryable a:
    case True{} 1n+b:
      p
    case True{} 0n:
      K.call_end(P, U, r, c, Nat.add(0n, n), p)
    case False{} +a:
      K.call_end(P, U, r, c, Nat.add(a, n), p)

def K.note(+P: Nat, +U: Nat, +r: Nat, +c: Nat, +a: Nat, n: Nat, +p: Nat) -> Nat:
  match n:
    case 1n+m:
      p
    case 0n:
      K.call_end(P, U, r, c, Nat.add(a, 0n), p)

def K.error(+P: Nat, +U: Nat, retryable: Bool, noted: Bool, +r: Nat, +c: Nat, +a: Nat, +n: Nat, +p: Nat) -> Nat:
  match noted:
    case True{}:
      K.note(P, U, r, c, a, n, p)
    case False{}:
      K.retry(P, U, retryable, r, c, a, n, p)

def K.overflow(+P: Nat, +U: Nat, cut: Bool, +r: Nat, c: Nat, +u: Nat, +p: Nat) -> Nat:
  match cut c:
    case True{} 1n+d:
      p
    case True{} 0n:
      K.call_end(P, U, r, 0n, u, p)
    case False{} +c:
      K.call_end(P, U, r, c, u, p)

def K.deferred(+P: Nat, +U: Nat, +r: Nat, +c: Nat, +u: Nat, p: Nat) -> Nat:
  match p:
    case 0n:
      K.call_end(P, U, r, c, u, 0n)
    case 1n+q:
      0n

def K.call(+P: Nat, +U: Nat, reply: RnState.Reply, +r: Nat, +c: Nat, +a: Nat, +n: Nat, +p: Nat) -> Nat:
  match reply:
    case RnState.Plain{}:
      K.call_end(P, U, r, c, Nat.add(a, n), p)
    case RnState.Calls{}:
      Nat.add(p, B(P, c, Nat.add(a, n)))
    case RnState.Deferred{}:
      K.deferred(P, U, r, c, Nat.add(a, n), p)
    case RnState.Error{retryable, noted}:
      K.error(P, U, retryable, noted, r, c, a, n, p)
    case RnState.Overflow{cut}:
      K.overflow(P, U, cut, r, c, Nat.add(a, n), p)

def K.compact(+P: Nat, +U: Nat, over: Bool, got: RnState.Got, +r: Nat, +c: Nat, +u: Nat, +p: Nat) -> Nat:
  match over got:
    case over RnState.Built{}:
      0n
    case True{} RnState.Kept{}:
      Nat.add(gen(P, RnState.Compact{True{}}, c, u, p), X(P, U, r))
    case False{} RnState.Kept{}:
      0n
    case over RnState.Broke{}:
      Nat.add(gen(P, RnState.Compact{over}, c, u, p), X(P, U, r))

def K.round(+P: Nat, +U: Nat, reset: Bool, r: Nat) -> Nat:
  match reset r:
    case reset 0n:
      Nat.add(0n, X(P, U, 0n))
    case True{} 1n+s:
      Nat.add(0n, X(P, U, 1n+s))
    case False{} 1n+s:
      0n

def K.tools(+P: Nat, +U: Nat, fin: RnState.Fin, +r: Nat) -> Nat:
  match fin:
    case RnState.Stops{}:
      Nat.add(0n, X(P, U, r))
    case RnState.Goes{}:
      K.round(P, U, False{}, r)
    case RnState.Resets{}:
      K.round(P, U, True{}, r)

def K(+cfg: RnState.Cfg, s: RnState.St, e: RnState.Ev) -> Nat:
  match cfg s:
    case RnState.Cfg{cap, pp, aa, nn} RnState.St{ph, r, c, a, n, p}:
      match ph e:
        case RnState.Answered{} e:
          0n
        case RnState.Aborted{} e:
          0n
        case RnState.Failed{why} e:
          0n
        case RnState.Prepare{} RnState.Abort{}:
          Nat.add(gen(pp, RnState.Prepare{}, c, Nat.add(a, n), p), X(pp, Nat.add(aa, nn), r))
        case RnState.Call{} RnState.Abort{}:
          K.call_end(pp, Nat.add(aa, nn), r, c, Nat.add(a, n), p)
        case RnState.Compact{over} RnState.Abort{}:
          Nat.add(gen(pp, RnState.Compact{over}, c, Nat.add(a, n), p), X(pp, Nat.add(aa, nn), r))
        case RnState.Tools{} RnState.Abort{}:
          Nat.add(0n, X(pp, Nat.add(aa, nn), r))
        case RnState.Prepare{} RnState.Go{reply, fin, got}:
          K.prepare(pp, reply, c)
        case RnState.Call{} RnState.Go{reply, fin, got}:
          K.call(pp, Nat.add(aa, nn), reply, r, c, a, n, p)
        case RnState.Compact{over} RnState.Go{reply, fin, got}:
          K.compact(pp, Nat.add(aa, nn), over, got, r, c, Nat.add(a, n), p)
        case RnState.Tools{} RnState.Go{reply, fin, got}:
          K.tools(pp, Nat.add(aa, nn), fin, r)

def pf.opened_p(o: Fs.Open) -> Nat:
  match o:
    case Fs.Opened{p}:
      p
    case Fs.NeedsCwd{}:
      0n
    case Fs.Gone{p}:
      0n
    case Fs.NotDir{p}:
      0n

def auth_flight.pf.add_zero(a: Nat, -b: Nat, e: {Nat.add(a, b) == 0n : Nat}) -> ({a == 0n : Nat} & {b == 0n : Nat}):
  match a:
    case 0n:
      ({==}, e)
    case 1n+p:
      LLogicLogic.pf.succ_ne_zero(({1n+p == 0n : Nat} & {b == 0n : Nat}), Nat.add(p, b), e)

def rk.ten_zero(v: Nat, e: {Sv.Num.ten(v) == 0n : Nat}) -> {v == 0n : Nat}:
  match v:
    case 0n:
      {==}
    case 1n+p:
      LLogicLogic.pf.succ_ne_zero({1n+p == 0n : Nat}, Nat.add(9n, Sv.Num.ten(p)), e)

def rk.pos(rr: List<&2, Sv.Dig>, +r: Sv.Dig, h: {Bool.not(Rp.zero(Rp.top(rr, r))) == True{} : Bool}, e: {Sv.Num.val(r <> rr) == 0n : Nat}) -> Empty:
  match rr:
    case Nil{}:
      match r:
        case Sv.D0{}:
          LLogicLogic.absurd(Empty, h)
        case Sv.D1{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 0n, e)
        case Sv.D2{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 1n, e)
        case Sv.D3{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 2n, e)
        case Sv.D4{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 3n, e)
        case Sv.D5{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 4n, e)
        case Sv.D6{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 5n, e)
        case Sv.D7{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 6n, e)
        case Sv.D8{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 7n, e)
        case Sv.D9{}:
          LLogicLogic.pf.succ_ne_zero(Empty, 8n, e)
    case +r2 <> +rr2:
      rk.pos(rr2, r2, h, rk.ten_zero(Sv.Num.val(r2 <> rr2), LLogicLogic.pf.snd({Sv.Dig.val(r) == 0n : Nat}, {Sv.Num.ten(Sv.Num.val(r2 <> rr2)) == 0n : Nat}, auth_flight.pf.add_zero(Sv.Dig.val(r), Sv.Num.ten(Sv.Num.val(r2 <> rr2)), e))))

def Fall(+cfg: RnState.Cfg, s: RnState.St, k: Nat, t: RnState.St) -> Type:
  {M(cfg, s) == Nat.add(k, 1n+M(cfg, t)) : Nat}

def FallAt(+cap: Nat, +P: Nat, +A: Nat, +N: Nat, +ph: RnState.Ph, +r: Nat, +c: Nat, +a: Nat, +n: Nat, +p: Nat, +e: RnState.Ev) -> Type:
  Fall(RnState.Cfg{cap, P, A, N}, RnState.St{ph, r, c, a, n, p}, K(RnState.Cfg{cap, P, A, N}, RnState.St{ph, r, c, a, n, p}, e), RnStep.step(RnState.Cfg{cap, P, A, N}, RnState.St{ph, r, c, a, n, p}, e))
