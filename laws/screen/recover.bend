import Base
import ../../bend/run/recovery.bend as RnRecovery

def rec_row(+rc: RnRecovery.RCfg, +o: RnRecovery.Out, n: Nat, r: RnRecovery.Rec) -> List<&2, RnRecovery.Dec>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      +d = RnRecovery.Rec.step(rc, o, r)
      d <> rec_row(rc, o, m, RnRecovery.Dec.r(d))

def rec_notes_then_quit(m: Nat, +k: RnRecovery.Rk, +j: Nat, +same: Nat, +last: Nat) -> List<&2, RnRecovery.Dec>:
  match m:
    case 0n:
      [RnRecovery.Dec{RnRecovery.Quit{}, RnRecovery.Rec{k, j, same, last}}]
    case 1n+p:
      RnRecovery.Dec{RnRecovery.Redo{}, RnRecovery.Rec{k, 1n+j, same, last}} <> rec_notes_then_quit(p, k, 1n+j, same, last)

law rec_length_notes_then_quit:
  for +lk: Nat
  for +rd: Nat
  for +rp: Nat
  for +j: Nat
  for +m: Nat
  for +same: Nat
  for +last: Nat
  {rec_row(RnRecovery.RCfg{Nat.add(m, j), lk, rd, rp}, RnRecovery.Think{False{}, False{}}, 1n+m, RnRecovery.Rec{RnRecovery.Longs{}, j, same, last}) == rec_notes_then_quit(m, RnRecovery.Longs{}, j, same, last) : List<&2, RnRecovery.Dec>}

law rec_leak_notes_then_quit:
  for +lg: Nat
  for +rd: Nat
  for +rp: Nat
  for +h: Nat
  for +kept: Bool
  for +j: Nat
  for +m: Nat
  for +same: Nat
  for +last: Nat
  {rec_row(RnRecovery.RCfg{lg, Nat.add(m, j), rd, rp}, RnRecovery.Leak{False{}, h, kept}, 1n+m, RnRecovery.Rec{RnRecovery.Leaks{}, j, same, last}) == rec_notes_then_quit(m, RnRecovery.Leaks{}, j, same, last) : List<&2, RnRecovery.Dec>}
