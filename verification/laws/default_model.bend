import Base
import ../bend/default_model.bend as Dm
import ../bend/ffi_default_model.bend as FDm
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def dm_fails_first(r: Dm.Reason, cat: Bool, key: Bool, out: Bool) -> Bool:
  match r:
    case Dm.NotInCatalog{}:
      Bool.not(cat)
    case Dm.NoCredentials{}:
      Bool.and(cat, Bool.not(key))
    case Dm.NotInScope{}:
      Bool.and(cat, Bool.and(key, out))

law default_miss_named_once:
  for m: Nat
  for cat: Bool
  for key: Bool
  for out: Bool
  for next: Dm.Next
  for r: Dm.Reason
  for fails: {dm_fails_first(r, cat, key, out) == True{} : Bool}
  {Dm.Session.notes(Dm.open(Dm.resolve(Dm.In{Dm.Default{m}, cat, key, out, next}))) == [Dm.K{m, r}] : List<&2, Dm.Key>}

law default_quiet_when_honoured:
  for x: Dm.In
  for h: {Dm.Session.run(Dm.open(Dm.resolve(x))) == Dm.On{Dm.Saved{}} : Dm.Run}
  {Dm.Session.notes(Dm.open(Dm.resolve(x))) == Nil{} : List<&2, Dm.Key>}

law default_quiet_when_unset:
  for cat: Bool
  for key: Bool
  for out: Bool
  for next: Dm.Next
  {Dm.Session.notes(Dm.open(Dm.resolve(Dm.In{Dm.NoDefault{}, cat, key, out, next}))) == Nil{} : List<&2, Dm.Key>}

law default_session_runs_answer:
  for p: Dm.Pick
  for s: Dm.Sub
  {Dm.Session.run(Dm.open(Dm.Runs{p, s})) == Dm.On{p} : Dm.Run}

law default_session_idle_without_model:
  for k: Dm.Key
  {Dm.Session.run(Dm.open(Dm.Nothing{})) == Dm.Idle{} : Dm.Run} & {Dm.Session.run(Dm.open(Dm.Refused{k})) == Dm.Idle{} : Dm.Run}

law default_unkeyed_never_moves:
  for m: Nat
  for out: Bool
  for next: Dm.Next
  {Dm.Session.run(Dm.open(Dm.resolve(Dm.In{Dm.Default{m}, True{}, False{}, out, next}))) == Dm.Idle{} : Dm.Run}

law default_unset_runs_pick:
  for cat: Bool
  for key: Bool
  for out: Bool
  for n: Nat
  {Dm.resolve(Dm.In{Dm.NoDefault{}, cat, key, out, Dm.Next{n}}) == Dm.Runs{Dm.Other{n}, Dm.Kept{}} : Dm.Res}

law default_unset_without_pick:
  for cat: Bool
  for key: Bool
  for out: Bool
  {Dm.resolve(Dm.In{Dm.NoDefault{}, cat, key, out, Dm.NoNext{}}) == Dm.Nothing{} : Dm.Res}

law default_usable_runs:
  for m: Nat
  for next: Dm.Next
  {Dm.resolve(Dm.In{Dm.Default{m}, True{}, True{}, False{}, next}) == Dm.Runs{Dm.Saved{}, Dm.Kept{}} : Dm.Res}

law default_uncatalogued_swaps:
  for m: Nat
  for key: Bool
  for out: Bool
  for n: Nat
  {Dm.resolve(Dm.In{Dm.Default{m}, False{}, key, out, Dm.Next{n}}) == Dm.Runs{Dm.Other{n}, Dm.Swapped{Dm.K{m, Dm.NotInCatalog{}}}} : Dm.Res}

law default_uncatalogued_refused:
  for m: Nat
  for key: Bool
  for out: Bool
  {Dm.resolve(Dm.In{Dm.Default{m}, False{}, key, out, Dm.NoNext{}}) == Dm.Refused{Dm.K{m, Dm.NotInCatalog{}}} : Dm.Res}

law default_unkeyed_refused:
  for m: Nat
  for out: Bool
  for next: Dm.Next
  {Dm.resolve(Dm.In{Dm.Default{m}, True{}, False{}, out, next}) == Dm.Refused{Dm.K{m, Dm.NoCredentials{}}} : Dm.Res}

law default_unscoped_swaps:
  for m: Nat
  for n: Nat
  {Dm.resolve(Dm.In{Dm.Default{m}, True{}, True{}, True{}, Dm.Next{n}}) == Dm.Runs{Dm.Other{n}, Dm.Swapped{Dm.K{m, Dm.NotInScope{}}}} : Dm.Res}

law default_unscoped_refused:
  for m: Nat
  {Dm.resolve(Dm.In{Dm.Default{m}, True{}, True{}, True{}, Dm.NoNext{}}) == Dm.Refused{Dm.K{m, Dm.NotInScope{}}} : Dm.Res}

law default_catalog_change_keeps_choice:
  for m: Nat
  for n1: Nat
  for n2: Nat
  {Dm.resolve(Dm.In{Dm.Default{m}, True{}, True{}, False{}, Dm.Next{n1}}) == Dm.resolve(Dm.In{Dm.Default{m}, True{}, True{}, False{}, Dm.Next{n2}}) : Dm.Res}

def dmw_saved_fits(x: Dm.Saved) -> Bool:
  match x:
    case Dm.NoDefault{}:
      True{}
    case Dm.Default{m}:
      LawsBase.wire_fits(m)

def dmw_next_fits(x: Dm.Next) -> Bool:
  match x:
    case Dm.NoNext{}:
      True{}
    case Dm.Next{n}:
      LawsBase.wire_fits(n)

def dmw_in_fits(x: Dm.In) -> Bool:
  match x:
    case Dm.In{saved, cat, key, out, next}:
      Bool.and(dmw_saved_fits(saved), dmw_next_fits(next))

def dmw_key_fits(k: Dm.Key) -> Bool:
  match k:
    case Dm.K{m, r}:
      LawsBase.wire_fits(m)

def dmw_pick_fits(p: Dm.Pick) -> Bool:
  match p:
    case Dm.Saved{}:
      True{}
    case Dm.Other{n}:
      LawsBase.wire_fits(n)

def dmw_sub_fits(s: Dm.Sub) -> Bool:
  match s:
    case Dm.Kept{}:
      True{}
    case Dm.Swapped{k}:
      dmw_key_fits(k)

def dmw_res_fits(r: Dm.Res) -> Bool:
  match r:
    case Dm.Runs{p, s}:
      Bool.and(dmw_pick_fits(p), dmw_sub_fits(s))
    case Dm.Nothing{}:
      True{}
    case Dm.Refused{k}:
      dmw_key_fits(k)

law dmw_reason_round_trip:
  for r: Dm.Reason
  for rest: String
  {FDm.get_reason(FDm.put_reason(r, rest)) == Wr.Got{r, rest} : Wr.Dec<Dm.Reason>}

law dmw_saved_round_trip:
  for +x: Dm.Saved
  for rest: String
  for h: {dmw_saved_fits(x) == True{} : Bool}
  {FDm.get_saved(FDm.put_saved(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Dm.Saved>}

law dmw_next_round_trip:
  for +x: Dm.Next
  for rest: String
  for h: {dmw_next_fits(x) == True{} : Bool}
  {FDm.get_next(FDm.put_next(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Dm.Next>}

law dmw_in_round_trip:
  for +x: Dm.In
  for rest: String
  for h: {dmw_in_fits(x) == True{} : Bool}
  {FDm.get_in(FDm.put_in(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Dm.In>}

law dmw_key_round_trip:
  for +k: Dm.Key
  for rest: String
  for h: {dmw_key_fits(k) == True{} : Bool}
  {FDm.get_key(FDm.put_key(k, rest)) == Wr.Got{k, rest} : Wr.Dec<Dm.Key>}

law dmw_pick_round_trip:
  for +p: Dm.Pick
  for rest: String
  for h: {dmw_pick_fits(p) == True{} : Bool}
  {FDm.get_pick(FDm.put_pick(p, rest)) == Wr.Got{p, rest} : Wr.Dec<Dm.Pick>}

law dmw_sub_round_trip:
  for +s: Dm.Sub
  for rest: String
  for h: {dmw_sub_fits(s) == True{} : Bool}
  {FDm.get_sub(FDm.put_sub(s, rest)) == Wr.Got{s, rest} : Wr.Dec<Dm.Sub>}

law dmw_res_round_trip:
  for +r: Dm.Res
  for rest: String
  for h: {dmw_res_fits(r) == True{} : Bool}
  {FDm.get_res(FDm.put_res(r, rest)) == Wr.Got{r, rest} : Wr.Dec<Dm.Res>}

law dmw_answers:
  for +x: Dm.In
  for h: {dmw_in_fits(x) == True{} : Bool}
  {FDm.ffi(FDm.put_in(x, "")) == FDm.put_res(Dm.resolve(x), "") : String}

law dmw_left_over:
  for +x: Dm.In
  for c: Char
  for rest: String
  for h: {dmw_in_fits(x) == True{} : Bool}
  {FDm.ffi(FDm.put_in(x, SCon{c, rest})) == Wr.err("default_model: input left over") : String}

law dmw_reason_example:
  {FDm.put_reason(Dm.NotInCatalog{}, FDm.put_reason(Dm.NoCredentials{}, FDm.put_reason(Dm.NotInScope{}, ""))) == "0,1,2," : String}

law dmw_saved_example:
  {dmw_saved_fits(Dm.Default{5n}) == True{} : Bool} & {FDm.put_saved(Dm.NoDefault{}, FDm.put_saved(Dm.Default{5n}, "")) == "0,1,5," : String}

law dmw_next_example:
  {dmw_next_fits(Dm.Next{9n}) == True{} : Bool} & {FDm.put_next(Dm.NoNext{}, FDm.put_next(Dm.Next{9n}, "")) == "0,1,9," : String}

law dmw_in_example:
  {dmw_in_fits(Dm.In{Dm.Default{5n}, True{}, True{}, False{}, Dm.Next{9n}}) == True{} : Bool} & {FDm.put_in(Dm.In{Dm.Default{5n}, True{}, True{}, False{}, Dm.Next{9n}}, "") == "1,5,TTF1,9," : String}

law dmw_key_example:
  {dmw_key_fits(Dm.K{5n, Dm.NoCredentials{}}) == True{} : Bool} & {FDm.put_key(Dm.K{5n, Dm.NoCredentials{}}, "") == "5,1," : String}

law dmw_pick_example:
  {dmw_pick_fits(Dm.Other{3n}) == True{} : Bool} & {FDm.put_pick(Dm.Saved{}, FDm.put_pick(Dm.Other{3n}, "")) == "0,1,3," : String}

law dmw_sub_example:
  {dmw_sub_fits(Dm.Swapped{Dm.K{5n, Dm.NotInCatalog{}}}) == True{} : Bool} & {FDm.put_sub(Dm.Kept{}, FDm.put_sub(Dm.Swapped{Dm.K{5n, Dm.NotInCatalog{}}}, "")) == "0,1,5,0," : String}

law dmw_res_example:
  {dmw_res_fits(Dm.Runs{Dm.Other{3n}, Dm.Swapped{Dm.K{5n, Dm.NotInScope{}}}}) == True{} : Bool} & {FDm.put_res(Dm.Runs{Dm.Other{3n}, Dm.Swapped{Dm.K{5n, Dm.NotInScope{}}}}, FDm.put_res(Dm.Nothing{}, FDm.put_res(Dm.Refused{Dm.K{5n, Dm.NoCredentials{}}}, ""))) == "0,1,3,1,5,2,1,2,5,1," : String}

law dmw_ffi_example:
  {FDm.ffi("1,5,TTF1,9,") == "0,0,0," : String}

law dmw_malformed_example:
  {FDm.ffi("2,") == Wr.err("default_model: malformed request") : String}

def dmw_spell_saved(x: Dm.Saved, rest: String) -> String:
  match x:
    case Dm.NoDefault{}:
      Wr.put_nat(0n, rest)
    case Dm.Default{m}:
      Wr.put_nat(1n, Wr.put_nat(m, rest))

def dmw_spell_next(x: Dm.Next, rest: String) -> String:
  match x:
    case Dm.NoNext{}:
      Wr.put_nat(0n, rest)
    case Dm.Next{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def dmw_spell_req(x: Dm.In, rest: String) -> String:
  match x:
    case Dm.In{saved, cat, key, out, next}:
      dmw_spell_saved(saved, Wr.put_bool(cat, Wr.put_bool(key, Wr.put_bool(out, dmw_spell_next(next, rest)))))

def dmw_spell_reason(r: Dm.Reason, rest: String) -> String:
  match r:
    case Dm.NotInCatalog{}:
      Wr.put_nat(0n, rest)
    case Dm.NoCredentials{}:
      Wr.put_nat(1n, rest)
    case Dm.NotInScope{}:
      Wr.put_nat(2n, rest)

def dmw_spell_key(k: Dm.Key, rest: String) -> String:
  match k:
    case Dm.K{m, r}:
      Wr.put_nat(m, dmw_spell_reason(r, rest))

def dmw_spell_pick(p: Dm.Pick, rest: String) -> String:
  match p:
    case Dm.Saved{}:
      Wr.put_nat(0n, rest)
    case Dm.Other{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))

def dmw_spell_sub(s: Dm.Sub, rest: String) -> String:
  match s:
    case Dm.Kept{}:
      Wr.put_nat(0n, rest)
    case Dm.Swapped{k}:
      Wr.put_nat(1n, dmw_spell_key(k, rest))

def dmw_spell_res(r: Dm.Res, rest: String) -> String:
  match r:
    case Dm.Runs{p, s}:
      Wr.put_nat(0n, dmw_spell_pick(p, dmw_spell_sub(s, rest)))
    case Dm.Nothing{}:
      Wr.put_nat(1n, rest)
    case Dm.Refused{k}:
      Wr.put_nat(2n, dmw_spell_key(k, rest))

def dmw_spell_answer(x: Dm.In) -> String:
  dmw_spell_res(Dm.resolve(x), "")

law dmw_ffi_answers_spelled:
  for +x: Dm.In
  for fits: {dmw_in_fits(x) == True{} : Bool}
  {FDm.ffi(dmw_spell_req(x, "")) == dmw_spell_answer(x) : String}

law dmw_ffi_left_over_spelled:
  for +x: Dm.In
  for fits: {dmw_in_fits(x) == True{} : Bool}
  for +c: Char
  for +t: String
  {FDm.ffi(dmw_spell_req(x, SCon{c, t})) == Wr.err("default_model: input left over") : String}

law dmw_ffi_unknown_saved:
  for +n: Nat
  for +rest: String
  {FDm.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("default_model: malformed request") : String}

law dmw_ffi_unknown_next:
  for +sv: Dm.Saved
  for fits: {dmw_saved_fits(sv) == True{} : Bool}
  for +cat: Bool
  for +key: Bool
  for +out: Bool
  for +n: Nat
  for +rest: String
  {FDm.ffi(dmw_spell_saved(sv, Wr.put_bool(cat, Wr.put_bool(key, Wr.put_bool(out, Wr.put_nat(2n+n, rest)))))) == Wr.err("default_model: malformed request") : String}

law dmw_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FDm.ffi(s)) == False{} : Bool}
  exs x: Dm.In
  {(s, (dmw_in_fits(x), FDm.ffi(s))) == (dmw_spell_req(x, ""), (True{}, dmw_spell_answer(x))) : String & (Bool & String)}

law dmw_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FDm.ffi(s), Wr.err("default_model: malformed request")) == False{} : Bool}
  exs x: Dm.In
  exs rest: String
  {(s, dmw_in_fits(x)) == (dmw_spell_req(x, rest), True{}) : String & Bool}

law dmw_ffi_tags_example:
  {[FDm.ffi("1,0,TTF1,1,"), FDm.ffi("1,0,TTF0,"), FDm.ffi("0,FFF1,1,"), FDm.ffi("0,FFF0,"), FDm.ffi("1,0,FTF1,1,"), FDm.ffi("1,0,FFF0,"), FDm.ffi("1,0,TFF1,1,"), FDm.ffi("1,0,TTT1,1,"), FDm.ffi("1,0,TTT0,"), FDm.ffi("2,"), FDm.ffi("1,0,TTF2,"), FDm.ffi("1,0,TXF1,1,"), FDm.ffi(""), FDm.ffi("1,0,TTF1,1,x")] == ["0,0,0,", "0,0,0,", "0,1,1,0,", "1,", "0,1,1,1,0,0,", "2,0,0,", "2,0,1,", "0,1,1,1,0,2,", "2,0,2,", Wr.err("default_model: malformed request"), Wr.err("default_model: malformed request"), Wr.err("default_model: malformed request"), Wr.err("default_model: malformed request"), Wr.err("default_model: input left over")] : List<&2, String>}
