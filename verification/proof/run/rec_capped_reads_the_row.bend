import Base
import ../../bend/run/recovery.bend as RnRecovery
import ../../laws/run/recover.bend as RunRecover

def rcr.ws(a: Nat) -> {RnRecovery.below(a, 1n+a) == True{} : Bool}:
  match a:
    case 0n:
      {==}
    case 1n+b:
      rcr.ws(b)

def rcr.wb1(x: Nat, -y: Nat) -> {RnRecovery.below(x, 1n+Nat.add(x, y)) == True{} : Bool}:
  match x:
    case 0n:
      {==}
    case 1n+z:
      rcr.wb1(z, y)

def rcr.wb2(x: Nat, -y: Nat) -> {RnRecovery.below(x, 2n+Nat.add(x, y)) == True{} : Bool}:
  match x:
    case 0n:
      {==}
    case 1n+z:
      rcr.wb2(z, y)

def RunRecover.rec_capped_reads_the_row(rc, k, row, same, last, lo, le, rd, rp, x, y):
  ({==}, ({==}, (rcr.wb2(x, y), (rcr.ws(lo), (rcr.wb1(x, y), (rcr.wb1(x, y), ({==}, ({==}, ({==}, {==})))))))))
