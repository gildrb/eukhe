import Base
import ../bend/server_peer.bend as Sp
import ../bend/ffi_server_peer.bend as FSp
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_tag(v: Sp.Served) -> Nat:
  match v:
    case Sp.Served{}:
      0n
    case Sp.OtherUid{}:
      1n
    case Sp.NoRecord{}:
      2n
    case Sp.OtherPid{}:
      3n

def sp_spell(q: FSp.Req, rest: String) -> String:
  match q:
    case FSp.Req{p, o, i, c}:
      Wr.put_nat(p, Wr.put_nat(o, Wr.put_nat(i, Wr.put_nat(c, rest))))

def sp_fits(q: FSp.Req) -> Bool:
  match q:
    case FSp.Req{p, o, i, c}:
      Bool.and(LawsBase.wire_fits(p), Bool.and(LawsBase.wire_fits(o), Bool.and(LawsBase.wire_fits(i), LawsBase.wire_fits(c))))

def sp_verdict(q: FSp.Req) -> Sp.Served:
  match q:
    case FSp.Req{p, o, i, c}:
      Sp.served(p, o, i, c)

law server_peer_served_only_recorded_own:
  for +p: Nat
  for +own: Nat
  for +pid: Nat
  for +rec: Nat
  for ok: {Sp.served(p, own, pid, rec) == Sp.Served{} : Sp.Served}
  {p == own : Nat} & ({pid == rec : Nat} & {Nat.is_eq(rec, 0n) == False{} : Bool})

law server_peer_recorded_own_served:
  for +own: Nat
  for +q: Nat
  {Sp.served(own, own, 1n+q, 1n+q) == Sp.Served{} : Sp.Served}

law server_peer_other_uid:
  for +p: Nat
  for +own: Nat
  for +pid: Nat
  for +rec: Nat
  for ne: {Nat.is_eq(p, own) == False{} : Bool}
  {Sp.served(p, own, pid, rec) == Sp.OtherUid{} : Sp.Served}

law server_peer_no_record:
  for +own: Nat
  for +pid: Nat
  {Sp.served(own, own, pid, 0n) == Sp.NoRecord{} : Sp.Served}

law server_peer_other_pid:
  for +own: Nat
  for +pid: Nat
  for +q: Nat
  for ne: {Nat.is_eq(pid, 1n+q) == False{} : Bool}
  {Sp.served(own, own, pid, 1n+q) == Sp.OtherPid{} : Sp.Served}

law server_peer_example:
  {[Sp.served(1000n, 1000n, 4242n, 4242n), Sp.served(1001n, 1000n, 4242n, 4242n), Sp.served(1000n, 1000n, 4242n, 0n), Sp.served(1000n, 1000n, 4243n, 4242n), Sp.served(1000n, 1000n, 0n, 0n)] == [Sp.Served{}, Sp.OtherUid{}, Sp.NoRecord{}, Sp.OtherPid{}, Sp.NoRecord{}] : List<&2, Sp.Served>}

law server_peer_entry_reads:
  for +q: FSp.Req
  for +rest: String
  for h: {sp_fits(q) == True{} : Bool}
  {FSp.get_req(sp_spell(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FSp.Req>}

law server_peer_entry_answers:
  for +q: FSp.Req
  for h: {sp_fits(q) == True{} : Bool}
  {FSp.ffi(sp_spell(q, "")) == Wr.put_nat(sp_tag(sp_verdict(q)), "") : String}

law server_peer_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSp.ffi(s)) == False{} : Bool}
  exs q: FSp.Req
  {s == sp_spell(q, "") : String} & {sp_fits(q) == True{} : Bool}

law server_peer_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FSp.ffi(s)) == True{} : Bool}
  {FSp.ffi(s) == Wr.err("server_peer: malformed request") : String}

law server_peer_entry_example:
  {[FSp.ffi("1000,1000,42,42,"), FSp.ffi("1001,1000,42,42,"), FSp.ffi("1000,1000,42,0,"), FSp.ffi("1000,1000,43,42,"), FSp.ffi("1000,1000,42,"), FSp.ffi("1000,1000,42,42,7,")] == ["0,", "1,", "2,", "3,", Wr.err("server_peer: malformed request"), Wr.err("server_peer: malformed request")] : List<&2, String>}
