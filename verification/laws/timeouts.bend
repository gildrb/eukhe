import Base
import ../bend/ffi_timeouts.bend as FT
import ../bend/supervise.bend as Su
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def tw_spell(t: Su.Tm) -> String:
  match t:
    case Su.Tm{snap, host, kstep, kterm, kverify, harness, wterm, wverify, margin, refresh, boot, relaunch, startup, check, slack, k, bmax, loop, qanswer}:
      Wr.put_nat(snap, Wr.put_nat(host, Wr.put_nat(kstep, Wr.put_nat(kterm, Wr.put_nat(kverify, Wr.put_nat(harness, Wr.put_nat(wterm, Wr.put_nat(wverify, Wr.put_nat(margin, Wr.put_nat(refresh, Wr.put_nat(boot, Wr.put_nat(relaunch, Wr.put_nat(startup, Wr.put_nat(check, Wr.put_nat(slack, Wr.put_nat(k, Wr.put_nat(bmax, Wr.put_nat(loop, Wr.put_nat(qanswer, "")))))))))))))))))))

def tw_fits(t: Su.Tm) -> Bool:
  match t:
    case Su.Tm{snap, host, kstep, kterm, kverify, harness, wterm, wverify, margin, refresh, boot, relaunch, startup, check, slack, k, bmax, loop, qanswer}:
      Bool.and(LawsBase.wire_fits(snap), Bool.and(LawsBase.wire_fits(host), Bool.and(LawsBase.wire_fits(kstep), Bool.and(LawsBase.wire_fits(kterm), Bool.and(LawsBase.wire_fits(kverify), Bool.and(LawsBase.wire_fits(harness), Bool.and(LawsBase.wire_fits(wterm), Bool.and(LawsBase.wire_fits(wverify), Bool.and(LawsBase.wire_fits(margin), Bool.and(LawsBase.wire_fits(refresh), Bool.and(LawsBase.wire_fits(boot), Bool.and(LawsBase.wire_fits(relaunch), Bool.and(LawsBase.wire_fits(startup), Bool.and(LawsBase.wire_fits(check), Bool.and(LawsBase.wire_fits(slack), Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(bmax), Bool.and(LawsBase.wire_fits(loop), LawsBase.wire_fits(qanswer)))))))))))))))))))

def tw_values(t: Su.Tm) -> List<&2, Nat>:
  match t:
    case Su.Tm{snap, host, kstep, kterm, kverify, harness, wterm, wverify, +margin, refresh, boot, relaunch, startup, check, slack, k, bmax, loop, qanswer}:
      +td = Nat.add(Nat.add(Nat.add(Nat.add(snap, host), Nat.mul(3n, kstep)), kterm), kverify)
      +sg = Nat.add(td, harness)
      +dr = Nat.add(Nat.add(sg, wterm), wverify)
      [td, sg, dr, Nat.add(dr, margin), Nat.add(Nat.add(sg, dr), margin), Nat.add(Nat.add(Nat.add(relaunch, startup), check), slack), Nat.add(refresh, boot), Nat.add(qanswer, sg), Nat.mul(1n+k, Nat.add(bmax, loop))]

def tw_below(n: Nat) -> Bool:
  LawsBase.wire_fits(n)

def tw_all_below(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> r:
      Bool.and(tw_below(x), tw_all_below(r))

def tw_spell_values(xs: List<&2, Nat>) -> String:
  match xs:
    case Nil{}:
      ""
    case x <> r:
      Wr.put_nat(x, tw_spell_values(r))

def tw_reply.put(ok: Bool, xs: List<&2, Nat>) -> String:
  match ok:
    case True{}:
      tw_spell_values(xs)
    case False{}:
      Wr.err("timeouts: a value past the wire")

def tw_reply(+t: Su.Tm) -> String:
  +xs = tw_values(t)
  tw_reply.put(tw_all_below(xs), xs)

law timeouts_ffi_answers:
  for +t: Su.Tm
  for fits: {tw_fits(t) == True{} : Bool}
  {FT.ffi(tw_spell(t)) == tw_reply(t) : String}

law timeouts_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FT.ffi(s), Wr.err("timeouts: malformed request")) == False{} : Bool}
  exs t: Su.Tm
  {(s, tw_fits(t)) == (tw_spell(t), True{}) : String & Bool}

law timeouts_ffi_example:
  {FT.ffi("5,5,5,2,1,2,2,1,2,300,1500,60,30,5,205,5,30,120,5,") == "28,30,33,35,65,300,1800,35,900," : String} &
  {FT.ffi("5,5,5,2,1,2,2,1,2,300,1500,60,30,5,205,5,30,120,5,x") == Wr.err("timeouts: malformed request") : String}

def tw_restart_cfg(+k: Nat, +bmax: Nat, +loop: Nat, b: Nat) -> Su.Cfg:
  Su.Cfg{k, Nat.mul(1n+k, Nat.add(bmax, loop)), b, bmax}

def tw_all_le(gs: List<&2, Nat>, +m: Nat) -> Bool:
  match gs:
    case Nil{}:
      True{}
    case g <> rest:
      Bool.and(Nat.is_le(g, m), tw_all_le(rest, m))

law timeouts_crash_loop_given_up:
  for +k: Nat
  for +bmax: Nat
  for +loop: Nat
  for +b: Nat
  for +pre: List<&2, Nat>
  for +g: Nat
  for +gs: List<&2, Nat>
  for live: {Nat.is_lt(0n, Nat.add(bmax, loop)) == True{} : Bool}
  for many: {List.length(&2, Nat, gs) == k : Nat}
  for loops: {tw_all_le(gs, Nat.add(bmax, loop)) == True{} : Bool}
  {Su.gives_up(Su.verdict(tw_restart_cfg(k, bmax, loop, b), Su.failures(tw_restart_cfg(k, bmax, loop, b), List.append(&2, Nat, pre, g <> gs)))) == True{} : Bool}
