import Base
import ../bend/fallback.bend as Fb
import ../bend/ffi_fallback.bend as FFb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def fb_in(+m: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(Nat.is_eq(m, x), fb_in(m, t))

def fb_all_in(xs: List<&2, Nat>, +tried: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(fb_in(x, tried), fb_all_in(t, tried))

def fb_keeps(k: Fb.Why) -> Bool:
  match k:
    case Fb.Failed{n, retries}:
      Nat.is_le(n, retries)
    case Fb.Login{}:
      False{}
    case Fb.Quota{until}:
      False{}
    case Fb.Unset{}:
      False{}

def fb_quota(k: Fb.Why) -> Bool:
  match k:
    case Fb.Failed{n, retries}:
      False{}
    case Fb.Login{}:
      False{}
    case Fb.Quota{until}:
      True{}
    case Fb.Unset{}:
      False{}

def fb_why_nats(k: Fb.Why, rest: List<&2, Nat>) -> List<&2, Nat>:
  match k:
    case Fb.Failed{n, retries}:
      0n <> n <> retries <> rest
    case Fb.Login{}:
      1n <> rest
    case Fb.Quota{until}:
      2n <> until <> rest
    case Fb.Unset{}:
      3n <> rest

def fb_nats(x: Fb.In) -> List<&2, Nat>:
  match x:
    case Fb.In{k, +cands, +defaults, tried}:
      fb_why_nats(k, List.length(&2, Nat, cands) <> List.append(&2, Nat, cands, List.length(&2, Nat, defaults) <> List.append(&2, Nat, defaults, tried)))

def fb_req(x: Fb.In, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, fb_nats(x), rest)

def fb_fits(+x: Fb.In) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, fb_nats(x))), LawsBase.wire_nats_fit(fb_nats(x)))

def fb_spell(xs: List<&2, Nat>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      Wr.put_nat(x, fb_spell(t, rest))

def fb_reply(c: Fb.Choice) -> String:
  match c:
    case Fb.Keep{}:
      Wr.put_nat(0n, "")
    case Fb.Switch{m}:
      Wr.put_nat(1n, Wr.put_nat(m, ""))
    case Fb.Hold{until}:
      Wr.put_nat(2n, Wr.put_nat(until, ""))
    case Fb.End{k}:
      Wr.put_nat(3n, fb_spell(fb_why_nats(k, []), ""))

law fallback_keeps_within_retries:
  for +n: Nat
  for +retries: Nat
  for +cands: List<&2, Nat>
  for +defaults: List<&2, Nat>
  for +tried: List<&2, Nat>
  for h: {Nat.is_le(n, retries) == True{} : Bool}
  {Fb.choose(Fb.In{Fb.Failed{n, retries}, cands, defaults, tried}) == Fb.Keep{} : Fb.Choice}

law fallback_switches_first_untried:
  for +k: Fb.Why
  for hk: {fb_keeps(k) == False{} : Bool}
  for +p: List<&2, Nat>
  for +c: Nat
  for +rest: List<&2, Nat>
  for +defaults: List<&2, Nat>
  for +tried: List<&2, Nat>
  for hp: {fb_all_in(p, tried) == True{} : Bool}
  for hc: {fb_in(c, tried) == False{} : Bool}
  {Fb.choose(Fb.In{k, List.append(&2, Nat, p, c <> rest), defaults, tried}) == Fb.Switch{c} : Fb.Choice}

law fallback_switches_first_untried_default:
  for +k: Fb.Why
  for hk: {fb_keeps(k) == False{} : Bool}
  for +cands: List<&2, Nat>
  for +p: List<&2, Nat>
  for +d: Nat
  for +rest: List<&2, Nat>
  for +tried: List<&2, Nat>
  for hcs: {fb_all_in(cands, tried) == True{} : Bool}
  for hp: {fb_all_in(p, tried) == True{} : Bool}
  for hd: {fb_in(d, tried) == False{} : Bool}
  {Fb.choose(Fb.In{k, cands, List.append(&2, Nat, p, d <> rest), tried}) == Fb.Switch{d} : Fb.Choice}

law fallback_quota_holds_when_none_left:
  for +until: Nat
  for +cands: List<&2, Nat>
  for +defaults: List<&2, Nat>
  for +tried: List<&2, Nat>
  for h: {fb_all_in(cands, tried) == True{} : Bool}
  for hd: {fb_all_in(defaults, tried) == True{} : Bool}
  {Fb.choose(Fb.In{Fb.Quota{until}, cands, defaults, tried}) == Fb.Hold{until} : Fb.Choice}

law fallback_ends_when_none_left:
  for +k: Fb.Why
  for hk: {fb_keeps(k) == False{} : Bool}
  for hq: {fb_quota(k) == False{} : Bool}
  for +cands: List<&2, Nat>
  for +defaults: List<&2, Nat>
  for +tried: List<&2, Nat>
  for h: {fb_all_in(cands, tried) == True{} : Bool}
  for hd: {fb_all_in(defaults, tried) == True{} : Bool}
  {Fb.choose(Fb.In{k, cands, defaults, tried}) == Fb.End{k} : Fb.Choice}

law fallback_example:
  {[Fb.choose(Fb.In{Fb.Failed{2n, 2n}, [4n, 7n], [], [0n]}), Fb.choose(Fb.In{Fb.Failed{3n, 2n}, [4n, 7n], [9n], [0n, 4n]}), Fb.choose(Fb.In{Fb.Login{}, [], [], [0n]}), Fb.choose(Fb.In{Fb.Quota{99n}, [5n], [], [0n, 5n]}), Fb.choose(Fb.In{Fb.Unset{}, [3n, 1n], [], []}), Fb.choose(Fb.In{Fb.Login{}, [4n], [4n, 6n], [0n, 4n]}), Fb.choose(Fb.In{Fb.Failed{3n, 2n}, [], [], [0n]})] == [Fb.Keep{}, Fb.Switch{7n}, Fb.End{Fb.Login{}}, Fb.Hold{99n}, Fb.Switch{3n}, Fb.Switch{6n}, Fb.End{Fb.Failed{3n, 2n}}] : List<&2, Fb.Choice>}

law fallback_entry_parses:
  for +x: Fb.In
  {FFb.parse(fb_nats(x)) == Some{x} : Maybe<&2, Fb.In>}

law fallback_entry_is_model:
  for +x: Fb.In
  for h: {fb_fits(x) == True{} : Bool}
  {FFb.ffi(fb_req(x, "")) == fb_reply(Fb.choose(x)) : String}

law fallback_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FFb.ffi(s)) == False{} : Bool}
  exs x: Fb.In
  {s == fb_req(x, "") : String} & {fb_fits(x) == True{} : Bool}

law fallback_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FFb.ffi(s)) == True{} : Bool}
  {FFb.ffi(s) == Wr.err("fallback: malformed request") : String}

law fallback_entry_example:
  {[FFb.ffi("6,0,1,1,1,0,0,"), FFb.ffi("7,0,3,1,2,7,0,0,"), FFb.ffi("6,2,99,1,5,0,5,"), FFb.ffi("4,1,0,0,0,"), FFb.ffi("4,3,1,7,0,"), FFb.ffi("5,1,0,1,4,0,"), FFb.ffi("6,0,2,1,0,0,0,"), FFb.ffi("2,4,0,"), FFb.ffi("3,1,5,0,"), FFb.ffi("4,1,0,5,0,"), FFb.ffi("4,1,0,0,0,x")] == ["0,", "1,7,", "2,99,", "3,1,", "1,7,", "1,4,", "3,0,2,1,", Wr.err("fallback: malformed request"), Wr.err("fallback: malformed request"), Wr.err("fallback: malformed request"), Wr.err("fallback: malformed request")] : List<&2, String>}
