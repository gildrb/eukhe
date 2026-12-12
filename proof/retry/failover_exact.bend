# eukhe: the proof of LAW failover_exact

import Base
import ./base/walk.bend as Walk
import ../../bend/retry.bend as R
import ../../laws/retry.bend as Retry
import ../base/nat.bend as LNat
import ../base/retry.bend as LRetry
import ./base.bend as LA

# (R3) The failover walk, exactly
# -------------------------------

def rx.after(+l: Nat, +n: Nat) -> {R.order(l, n) == Retry.rs.after(l, n) : List<&2, Nat>}:
  %Walk.fw.ints(Nat.sub(n, 1n+l), 1n+l) : {R.order(l, n) == List.append(&2, Nat, _, Retry.rs.ints(Nat.min(l, n), 0n)) : List<&2, Nat>}
  %Walk.fw.ints(Nat.min(l, n), 0n) : {R.order(l, n) == List.append(&2, Nat, R.upto(Nat.sub(n, 1n+l), 1n+l), _) : List<&2, Nat>}
  {==}

def rx.sel(ok: Bool, +s: R.Switch, r: Maybe<&2, R.Switch>) -> {R.pick.sel(ok, s, r) == Retry.rs.first(ok, s, r) : Maybe<&2, R.Switch>}:
  match ok:
    case True{}:
      {==}
    case False{}:
      {==}

def rx.fresh(xs: List<&2, Nat>, +ts: List<&2, R.Tried>) -> {R.pick.fresh(xs, ts) == Retry.rs.fresh(xs, ts) : Maybe<&2, R.Switch>}:
  match xs:
    case Nil{}:
      {==}
    case +x <> +rest:
      %Walk.fw.tried(x, ts) : {R.pick.fresh(x <> rest, ts) == Retry.rs.first(Bool.not(_), R.Switch{x, 0n}, Retry.rs.fresh(rest, ts)) : Maybe<&2, R.Switch>}
      %rx.fresh(rest, ts) : {R.pick.fresh(x <> rest, ts) == Retry.rs.first(Bool.not(R.seen(x, ts)), R.Switch{x, 0n}, _) : Maybe<&2, R.Switch>}
      rx.sel(Bool.not(R.seen(x, ts)), R.Switch{x, 0n}, R.pick.fresh(rest, ts))

def rx.back(xs: List<&2, Nat>, +ts: List<&2, R.Tried>, +b: Nat, +m: Nat) -> {R.pick.back(xs, ts, b, m) == Retry.rs.back(xs, ts, b, m) : Maybe<&2, R.Switch>}:
  match xs:
    case Nil{}:
      {==}
    case +x <> +rest:
      +d = Nat.max(b, R.server(x, ts))
      %Walk.fw.wait(x, ts, 0n) : {R.pick.back(x <> rest, ts, b, m) == Retry.rs.first(Bool.and(Nat.is_gt(Nat.max(b, _), 0n), Nat.is_le(Nat.max(b, _), m)), R.Switch{x, Nat.max(b, _)}, Retry.rs.back(rest, ts, b, m)) : Maybe<&2, R.Switch>}
      %rx.back(rest, ts, b, m) : {R.pick.back(x <> rest, ts, b, m) == Retry.rs.first(Bool.and(Nat.is_gt(d, 0n), Nat.is_le(d, m)), R.Switch{x, d}, _) : Maybe<&2, R.Switch>}
      rx.sel(Bool.and(Nat.is_gt(d, 0n), Nat.is_le(d, m)), R.Switch{x, d}, R.pick.back(rest, ts, b, m))

def rx.returns(all: Bool, +last: Nat, +len: Nat, +ts: List<&2, R.Tried>, +p: R.Policy) -> {R.next.mode(all, last, len, ts, p) == Retry.rs.returns(all, last, len, ts, p) : Maybe<&2, R.Switch>}:
  match all:
    case True{}:
      +B = R.Policy.base(p)
      +M = R.Policy.max(p)
      %rx.after(last, len) : {R.next.mode(True{}, last, len, ts, p) == Retry.rs.back(_, ts, Nat.min(Retry.rs.twice(Nat.sub(Retry.rs.count(ts), len), B), M), M) : Maybe<&2, R.Switch>}
      %Walk.fw.count(ts) : {R.next.mode(True{}, last, len, ts, p) == Retry.rs.back(R.order(last, len), ts, Nat.min(Retry.rs.twice(Nat.sub(_, len), B), M), M) : Maybe<&2, R.Switch>}
      %LA.rx.double(Nat.sub(R.length(ts), len), B, M) : {R.next.mode(True{}, last, len, ts, p) == Retry.rs.back(R.order(last, len), ts, _, M) : Maybe<&2, R.Switch>}
      rx.back(R.order(last, len), ts, R.backoff(p, len, ts), M)
    case False{}:
      %LRetry.rp.fresh_order(last, len, ts) : {_ == Retry.rs.fresh(Retry.rs.after(last, len), ts) : Maybe<&2, R.Switch>}
      %rx.after(last, len) : {R.pick.fresh(R.order(last, len), ts) == Retry.rs.fresh(_, ts) : Maybe<&2, R.Switch>}
      rx.fresh(R.order(last, len), ts)

def rx.budget(ok: Bool, +last: Nat, +len: Nat, +ts: List<&2, R.Tried>, +p: R.Policy) -> {R.next.budget(ok, last, len, ts, p) == Retry.rs.budget(ok, last, len, ts, p) : Maybe<&2, R.Switch>}:
  match ok:
    case True{}:
      %Walk.fw.all(len, R.seen(0n, ts), 0n, ts, {==}) : {R.next.budget(True{}, last, len, ts, p) == Retry.rs.returns(_, last, len, ts, p) : Maybe<&2, R.Switch>}
      rx.returns(R.all_seen(len, ts), last, len, ts, p)
    case False{}:
      {==}

def failover_exact(+len: Nat, ts: List<&2, R.Tried>, +p: R.Policy) -> {R.next(len, ts, p) == Retry.rs.next(len, ts, p) : Maybe<&2, R.Switch>}:
  match ts:
    case Nil{}:
      {==}
    case +t <> +rest:
      +S = R.Policy.switches(p)
      %Walk.fw.newest(rest, t) : {R.next(len, t <> rest, p) == Retry.rs.budget(Nat.is_lt(Retry.rs.count(rest), S), _, len, t <> rest, p) : Maybe<&2, R.Switch>}
      %Walk.fw.count(rest) : {R.next(len, t <> rest, p) == Retry.rs.budget(Nat.is_lt(_, S), R.Tried.at(R.last.go(rest, t)), len, t <> rest, p) : Maybe<&2, R.Switch>}
      %Walk.fw.le_succ(R.length(rest), S) : {R.next(len, t <> rest, p) == Retry.rs.budget(_, R.Tried.at(R.last.go(rest, t)), len, t <> rest, p) : Maybe<&2, R.Switch>}
      rx.budget(Nat.is_le(R.length(t <> rest), S), R.Tried.at(R.last.go(rest, t)), len, t <> rest, p)

def Retry.failover_exact(len, ts, p):
  failover_exact(len, ts, p)
