import Base
import ../../bend/run/recovery.bend as RnRecovery
import ../../laws/run/recover.bend as RunRecover
import ../stop/base/recover.bend as LR
import ./base/recover.bend as LRR

def rq.tail(b: Bool, +kept: Bool, +m: Nat, +h: Nat, +n: Nat, +k: RnRecovery.Rk, +row: Nat, +s: Nat, +l: Nat) -> {RnRecovery.rec.ran(False{}, b, kept, m, h, n, s, l, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help.go(b, n, k, row, s, l) : RnRecovery.Dec}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def rq.k(k: RnRecovery.Rk, +row: Nat, +rd: Nat, +h: Nat, +kept: Bool, +s: Nat, +l: Nat) -> {RnRecovery.rec.ran(False{}, RnRecovery.below(RnRecovery.Rk.loops(k, row), rd), kept, RnRecovery.again(s, l, h), h, RnRecovery.Rk.loops(k, row), s, l, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help(rd, k, row, s, l) : RnRecovery.Dec}:
  match k:
    case RnRecovery.Free{}:
      %LR.str.below(0n, rd) : {RnRecovery.rec.ran(False{}, _, kept, RnRecovery.again(s, l, h), h, 0n, s, l, RnRecovery.Rec{RnRecovery.Free{}, row, s, l}) == RunRecover.repeat_help.go(Nat.is_lt(0n, rd), 0n, RnRecovery.Free{}, row, s, l) : RnRecovery.Dec}
      rq.tail(Nat.is_lt(0n, rd), kept, RnRecovery.again(s, l, h), h, 0n, RnRecovery.Free{}, row, s, l)
    case RnRecovery.Longs{}:
      %LR.str.below(0n, rd) : {RnRecovery.rec.ran(False{}, _, kept, RnRecovery.again(s, l, h), h, 0n, s, l, RnRecovery.Rec{RnRecovery.Longs{}, row, s, l}) == RunRecover.repeat_help.go(Nat.is_lt(0n, rd), 0n, RnRecovery.Longs{}, row, s, l) : RnRecovery.Dec}
      rq.tail(Nat.is_lt(0n, rd), kept, RnRecovery.again(s, l, h), h, 0n, RnRecovery.Longs{}, row, s, l)
    case RnRecovery.Leaks{}:
      %LR.str.below(0n, rd) : {RnRecovery.rec.ran(False{}, _, kept, RnRecovery.again(s, l, h), h, 0n, s, l, RnRecovery.Rec{RnRecovery.Leaks{}, row, s, l}) == RunRecover.repeat_help.go(Nat.is_lt(0n, rd), 0n, RnRecovery.Leaks{}, row, s, l) : RnRecovery.Dec}
      rq.tail(Nat.is_lt(0n, rd), kept, RnRecovery.again(s, l, h), h, 0n, RnRecovery.Leaks{}, row, s, l)
    case RnRecovery.Loops{}:
      %LR.str.below(row, rd) : {RnRecovery.rec.ran(False{}, _, kept, RnRecovery.again(s, l, h), h, row, s, l, RnRecovery.Rec{RnRecovery.Loops{}, row, s, l}) == RunRecover.repeat_help.go(Nat.is_lt(row, rd), row, RnRecovery.Loops{}, row, s, l) : RnRecovery.Dec}
      rq.tail(Nat.is_lt(row, rd), kept, RnRecovery.again(s, l, h), h, row, RnRecovery.Loops{}, row, s, l)
    case RnRecovery.Empties{}:
      %LR.str.below(0n, rd) : {RnRecovery.rec.ran(False{}, _, kept, RnRecovery.again(s, l, h), h, 0n, s, l, RnRecovery.Rec{RnRecovery.Empties{}, row, s, l}) == RunRecover.repeat_help.go(Nat.is_lt(0n, rd), 0n, RnRecovery.Empties{}, row, s, l) : RnRecovery.Dec}
      rq.tail(Nat.is_lt(0n, rd), kept, RnRecovery.again(s, l, h), h, 0n, RnRecovery.Empties{}, row, s, l)

def rq.ran(+lg: Nat, +lk: Nat, +rd: Nat, +rp: Nat, +h: Nat, +kept: Bool, +k: RnRecovery.Rk, +row: Nat, +s: Nat, +l: Nat, off: {RnRecovery.below(RnRecovery.again(s, l, h), rp) == False{} : Bool}) -> {RnRecovery.Rec.step(RnRecovery.RCfg{lg, lk, rd, rp}, RnRecovery.Ran{h, kept}, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help(rd, k, row, s, l) : RnRecovery.Dec}:
  %Equal.sym(Bool, RnRecovery.below(RnRecovery.again(s, l, h), rp), False{}, off) : {RnRecovery.rec.ran(_, RnRecovery.below(RnRecovery.Rk.loops(k, row), rd), kept, RnRecovery.again(s, l, h), h, RnRecovery.Rk.loops(k, row), s, l, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help(rd, k, row, s, l) : RnRecovery.Dec}
  rq.k(k, row, rd, h, kept, s, l)

def rq.leak(+lg: Nat, +lk: Nat, +rd: Nat, +rp: Nat, +h: Nat, +kept: Bool, +k: RnRecovery.Rk, +row: Nat, +s: Nat, +l: Nat, off: {RnRecovery.below(RnRecovery.again(s, l, h), rp) == False{} : Bool}) -> {RnRecovery.Rec.step(RnRecovery.RCfg{lg, lk, rd, rp}, RnRecovery.Leak{True{}, h, kept}, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help(rd, k, row, s, l) : RnRecovery.Dec}:
  %Equal.sym(Bool, RnRecovery.below(RnRecovery.again(s, l, h), rp), False{}, off) : {RnRecovery.rec.ran(_, RnRecovery.below(RnRecovery.Rk.loops(k, row), rd), kept, RnRecovery.again(s, l, h), h, RnRecovery.Rk.loops(k, row), s, l, RnRecovery.Rec{k, row, s, l}) == RunRecover.repeat_help(rd, k, row, s, l) : RnRecovery.Dec}
  rq.k(k, row, rd, h, kept, s, l)

def RunRecover.rec_repeat_never_runs(rc, h, kept, k, row, same, last, rep):
  match rc:
    case RnRecovery.RCfg{+long, +le, +re, +rp}:
      (rq.ran(long, le, re, rp, h, kept, k, row, same, last, LRR.rr.rounds_off(same, last, h, rp, rep)), rq.leak(long, le, re, rp, h, kept, k, row, same, last, LRR.rr.rounds_off(same, last, h, rp, rep)))
