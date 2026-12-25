import Base
import ../../bend/aux_fallback.bend as Af
import ../../bend/ffi_aux_fallback.bend as FAf
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def afw_key_fits(k: Af.Key) -> Bool:
  match k:
    case Af.K{p, s, r}:
      Bool.and(LawsBase.wire_fits(p), Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(r)))

def afw_keys_fit(ks: List<&2, Af.Key>) -> Bool:
  match ks:
    case Nil{}:
      True{}
    case Con{k, t}:
      Bool.and(afw_key_fits(k), afw_keys_fit(t))

def afw_route_fits(r: Af.Route) -> Bool:
  match r:
    case Af.Session{}:
      True{}
    case Af.Routed{}:
      True{}
    case Af.Fallback{k}:
      afw_key_fits(k)

def afw_gate_fits(g: Af.Gate) -> Bool:
  match g:
    case Af.Known{r}:
      afw_route_fits(r)
    case Af.Lookup{p, s}:
      Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(s))

def afw_sel_fits(x: Af.Sel) -> Bool:
  match x:
    case Af.Unset{}:
      True{}
    case Af.Same{}:
      True{}
    case Af.Other{s}:
      LawsBase.wire_fits(s)

def afw_look_fits(x: Af.Look) -> Bool:
  match x:
    case Af.Miss{r}:
      LawsBase.wire_fits(r)
    case Af.Hit{w}:
      LawsBase.wire_fits(w)

def afw_ev_fits(e: Af.Ev) -> Bool:
  match e:
    case Af.Stay{}:
      True{}
    case Af.Went{}:
      True{}
    case Af.Sub{k}:
      afw_key_fits(k)
    case Af.Note{k}:
      afw_key_fits(k)

def afw_evs_fit(es: List<&2, Af.Ev>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Con{e, t}:
      Bool.and(afw_ev_fits(e), afw_evs_fit(t))

def afw_req_fits(x: FAf.Req) -> Bool:
  match x:
    case FAf.GateReq{p, sel, ok}:
      Bool.and(LawsBase.wire_fits(p), afw_sel_fits(sel))
    case FAf.SettleReq{g, look, need}:
      Bool.and(afw_gate_fits(g), Bool.and(afw_look_fits(look), LawsBase.wire_fits(need)))
    case FAf.PassReq{r, +sh}:
      Bool.and(afw_route_fits(r), Bool.and(LawsBase.wire_fits(List.length(&2, Af.Key, sh)), afw_keys_fit(sh)))

def afw_pass_fits(+es: List<&2, Af.Ev>, +ks: List<&2, Af.Key>) -> Bool:
  Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Af.Ev, es)), afw_evs_fit(es)), Bool.and(LawsBase.wire_fits(List.length(&2, Af.Key, ks)), afw_keys_fit(ks)))

law afw_key_round_trip:
  for +k: Af.Key
  for rest: String
  for h: {afw_key_fits(k) == True{} : Bool}
  {FAf.get_key(FAf.put_key(k, rest)) == Wr.Got{k, rest} : Wr.Dec<Af.Key>}

law afw_keys_round_trip:
  for +ks: List<&2, Af.Key>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Af.Key, ks)), afw_keys_fit(ks)) == True{} : Bool}
  {Wr.get_list(~Af.Key, ~FAf.get_key, Wr.put_list(~Af.Key, ~FAf.put_key, ks, rest)) == Wr.Got{ks, rest} : Wr.Dec<List<&2, Af.Key>>}

law afw_route_round_trip:
  for +r: Af.Route
  for rest: String
  for h: {afw_route_fits(r) == True{} : Bool}
  {FAf.get_route(FAf.put_route(r, rest)) == Wr.Got{r, rest} : Wr.Dec<Af.Route>}

law afw_gate_round_trip:
  for +g: Af.Gate
  for rest: String
  for h: {afw_gate_fits(g) == True{} : Bool}
  {FAf.get_gate(FAf.put_gate(g, rest)) == Wr.Got{g, rest} : Wr.Dec<Af.Gate>}

law afw_sel_round_trip:
  for +x: Af.Sel
  for rest: String
  for h: {afw_sel_fits(x) == True{} : Bool}
  {FAf.get_sel(FAf.put_sel(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Af.Sel>}

law afw_look_round_trip:
  for +x: Af.Look
  for rest: String
  for h: {afw_look_fits(x) == True{} : Bool}
  {FAf.get_look(FAf.put_look(x, rest)) == Wr.Got{x, rest} : Wr.Dec<Af.Look>}

law afw_ev_round_trip:
  for +e: Af.Ev
  for rest: String
  for h: {afw_ev_fits(e) == True{} : Bool}
  {FAf.get_ev(FAf.put_ev(e, rest)) == Wr.Got{e, rest} : Wr.Dec<Af.Ev>}

law afw_evs_round_trip:
  for +es: List<&2, Af.Ev>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Af.Ev, es)), afw_evs_fit(es)) == True{} : Bool}
  {Wr.get_list(~Af.Ev, ~FAf.get_ev, Wr.put_list(~Af.Ev, ~FAf.put_ev, es, rest)) == Wr.Got{es, rest} : Wr.Dec<List<&2, Af.Ev>>}

law afw_req_round_trip:
  for +x: FAf.Req
  for rest: String
  for h: {afw_req_fits(x) == True{} : Bool}
  {FAf.get_req(FAf.put_req(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FAf.Req>}

law afw_pass_round_trip:
  for +es: List<&2, Af.Ev>
  for +ks: List<&2, Af.Key>
  for rest: String
  for h: {afw_pass_fits(es, ks) == True{} : Bool}
  {FAf.get_pass(FAf.put_pass((es, ks), rest)) == Wr.Got{(es, ks), rest} : Wr.Dec<+Sigma<List<&2, Af.Ev>, x => List<&2, Af.Key>>>}

law afw_answers_gate:
  for +p: Nat
  for +sel: Af.Sel
  for +ok: Bool
  for h: {afw_req_fits(FAf.GateReq{p, sel, ok}) == True{} : Bool}
  {FAf.ffi(FAf.put_req(FAf.GateReq{p, sel, ok}, "")) == FAf.put_gate(Af.gate(p, sel, ok), "") : String}

law afw_answers_settle:
  for +g: Af.Gate
  for +look: Af.Look
  for +need: Nat
  for h: {afw_req_fits(FAf.SettleReq{g, look, need}) == True{} : Bool}
  {FAf.ffi(FAf.put_req(FAf.SettleReq{g, look, need}, "")) == FAf.put_route(Af.settle(g, look, need), "") : String}

law afw_answers_pass:
  for +r: Af.Route
  for +sh: List<&2, Af.Key>
  for h: {afw_req_fits(FAf.PassReq{r, sh}) == True{} : Bool}
  {FAf.ffi(FAf.put_req(FAf.PassReq{r, sh}, "")) == FAf.put_pass((Af.put(r, sh, Nil{}), Af.after(r, sh)), "") : String}

law afw_left_over:
  for +x: FAf.Req
  for c: Char
  for rest: String
  for h: {afw_req_fits(x) == True{} : Bool}
  {FAf.ffi(FAf.put_req(x, SCon{c, rest})) == Wr.err("aux_fallback: input left over") : String}

law afw_key_example:
  {afw_key_fits(Af.K{1n, 2n, 3n}) == True{} : Bool} & {FAf.put_key(Af.K{1n, 2n, 3n}, "") == "1,2,3," : String}

law afw_keys_example:
  {Bool.and(LawsBase.wire_fits(List.length(&2, Af.Key, [Af.K{1n, 2n, 3n}])), afw_keys_fit([Af.K{1n, 2n, 3n}])) == True{} : Bool} & {Wr.put_list(~Af.Key, ~FAf.put_key, [Af.K{1n, 2n, 3n}], "") == "1,1,2,3," : String}

law afw_route_example:
  {afw_route_fits(Af.Fallback{Af.K{1n, 2n, 3n}}) == True{} : Bool} & {FAf.put_route(Af.Session{}, FAf.put_route(Af.Routed{}, FAf.put_route(Af.Fallback{Af.K{1n, 2n, 3n}}, ""))) == "0,1,2,1,2,3," : String}

law afw_gate_example:
  {afw_gate_fits(Af.Lookup{3n, 8n}) == True{} : Bool} & {FAf.put_gate(Af.Known{Af.Routed{}}, FAf.put_gate(Af.Lookup{3n, 8n}, "")) == "0,1,1,3,8," : String}

law afw_sel_example:
  {afw_sel_fits(Af.Other{8n}) == True{} : Bool} & {FAf.put_sel(Af.Unset{}, FAf.put_sel(Af.Same{}, FAf.put_sel(Af.Other{8n}, ""))) == "0,1,2,8," : String}

law afw_look_example:
  {afw_look_fits(Af.Hit{10n}) == True{} : Bool} & {FAf.put_look(Af.Miss{4n}, FAf.put_look(Af.Hit{10n}, "")) == "0,4,1,10," : String}

law afw_ev_example:
  {afw_ev_fits(Af.Note{Af.K{1n, 2n, 3n}}) == True{} : Bool} & {FAf.put_ev(Af.Stay{}, FAf.put_ev(Af.Went{}, FAf.put_ev(Af.Sub{Af.K{1n, 2n, 3n}}, FAf.put_ev(Af.Note{Af.K{4n, 5n, 6n}}, "")))) == "0,1,2,1,2,3,3,4,5,6," : String}

law afw_evs_example:
  {Bool.and(LawsBase.wire_fits(List.length(&2, Af.Ev, [Af.Stay{}, Af.Sub{Af.K{1n, 2n, 3n}}])), afw_evs_fit([Af.Stay{}, Af.Sub{Af.K{1n, 2n, 3n}}])) == True{} : Bool} & {Wr.put_list(~Af.Ev, ~FAf.put_ev, [Af.Stay{}, Af.Sub{Af.K{1n, 2n, 3n}}], "") == "2,0,2,1,2,3," : String}

law afw_gate_req_example:
  {afw_req_fits(FAf.GateReq{3n, Af.Other{8n}, True{}}) == True{} : Bool} & {FAf.put_req(FAf.GateReq{3n, Af.Other{8n}, True{}}, "") == "0,3,2,8,T" : String}

law afw_settle_req_example:
  {afw_req_fits(FAf.SettleReq{Af.Lookup{3n, 8n}, Af.Hit{10n}, 5n}) == True{} : Bool} & {FAf.put_req(FAf.SettleReq{Af.Lookup{3n, 8n}, Af.Hit{10n}, 5n}, "") == "1,1,3,8,1,10,5," : String}

law afw_pass_req_example:
  {afw_req_fits(FAf.PassReq{Af.Fallback{Af.K{1n, 2n, 3n}}, [Af.K{1n, 2n, 3n}]}) == True{} : Bool} & {FAf.put_req(FAf.PassReq{Af.Fallback{Af.K{1n, 2n, 3n}}, [Af.K{1n, 2n, 3n}]}, "") == "2,2,1,2,3,1,1,2,3," : String}

law afw_pass_example:
  {afw_pass_fits([Af.Stay{}], [Af.K{1n, 2n, 3n}]) == True{} : Bool} & {FAf.put_pass(([Af.Stay{}], [Af.K{1n, 2n, 3n}]), "") == "1,0,1,1,2,3," : String}

law afw_ffi_example:
  {FAf.ffi("2,2,1,2,3,0,") == "2,2,1,2,3,3,1,2,3,1,1,2,3," : String}

law afw_malformed_example:
  {FAf.get_req("3,") == Wr.Bad{} : Wr.Dec<FAf.Req>} & {FAf.ffi("3,") == Wr.err("aux_fallback: malformed request") : String}

def afw_spell_key(k: Af.Key, rest: String) -> String:
  match k:
    case Af.K{p, s, r}:
      Wr.put_nat(p, Wr.put_nat(s, Wr.put_nat(r, rest)))

def afw_spell_key_items(ks: List<&2, Af.Key>, rest: String) -> String:
  match ks:
    case Nil{}:
      rest
    case Con{k, t}:
      afw_spell_key(k, afw_spell_key_items(t, rest))

def afw_spell_keys(+ks: List<&2, Af.Key>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Af.Key, ks), afw_spell_key_items(ks, rest))

def afw_spell_route(r: Af.Route, rest: String) -> String:
  match r:
    case Af.Session{}:
      Wr.put_nat(0n, rest)
    case Af.Routed{}:
      Wr.put_nat(1n, rest)
    case Af.Fallback{k}:
      Wr.put_nat(2n, afw_spell_key(k, rest))

def afw_spell_gate(g: Af.Gate, rest: String) -> String:
  match g:
    case Af.Known{r}:
      Wr.put_nat(0n, afw_spell_route(r, rest))
    case Af.Lookup{p, s}:
      Wr.put_nat(1n, Wr.put_nat(p, Wr.put_nat(s, rest)))

def afw_spell_sel(x: Af.Sel, rest: String) -> String:
  match x:
    case Af.Unset{}:
      Wr.put_nat(0n, rest)
    case Af.Same{}:
      Wr.put_nat(1n, rest)
    case Af.Other{s}:
      Wr.put_nat(2n, Wr.put_nat(s, rest))

def afw_spell_look(x: Af.Look, rest: String) -> String:
  match x:
    case Af.Miss{r}:
      Wr.put_nat(0n, Wr.put_nat(r, rest))
    case Af.Hit{w}:
      Wr.put_nat(1n, Wr.put_nat(w, rest))

def afw_spell_req(x: FAf.Req, rest: String) -> String:
  match x:
    case FAf.GateReq{p, sel, ok}:
      Wr.put_nat(0n, Wr.put_nat(p, afw_spell_sel(sel, Wr.put_bool(ok, rest))))
    case FAf.SettleReq{g, look, need}:
      Wr.put_nat(1n, afw_spell_gate(g, afw_spell_look(look, Wr.put_nat(need, rest))))
    case FAf.PassReq{r, sh}:
      Wr.put_nat(2n, afw_spell_route(r, afw_spell_keys(sh, rest)))

def afw_spell_ev(e: Af.Ev, rest: String) -> String:
  match e:
    case Af.Stay{}:
      Wr.put_nat(0n, rest)
    case Af.Went{}:
      Wr.put_nat(1n, rest)
    case Af.Sub{k}:
      Wr.put_nat(2n, afw_spell_key(k, rest))
    case Af.Note{k}:
      Wr.put_nat(3n, afw_spell_key(k, rest))

def afw_spell_ev_items(es: List<&2, Af.Ev>, rest: String) -> String:
  match es:
    case Nil{}:
      rest
    case Con{e, t}:
      afw_spell_ev(e, afw_spell_ev_items(t, rest))

def afw_spell_evs(+es: List<&2, Af.Ev>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Af.Ev, es), afw_spell_ev_items(es, rest))

def afw_spell_answer(x: FAf.Req) -> String:
  match x:
    case FAf.GateReq{p, sel, ok}:
      afw_spell_gate(Af.gate(p, sel, ok), "")
    case FAf.SettleReq{g, look, need}:
      afw_spell_route(Af.settle(g, look, need), "")
    case FAf.PassReq{+r, +sh}:
      afw_spell_evs(Af.put(r, sh, Nil{}), afw_spell_keys(Af.after(r, sh), ""))

law afw_answers_spelled:
  for +x: FAf.Req
  for fits: {afw_req_fits(x) == True{} : Bool}
  {FAf.ffi(afw_spell_req(x, "")) == afw_spell_answer(x) : String}

law afw_left_over_spelled:
  for +x: FAf.Req
  for fits: {afw_req_fits(x) == True{} : Bool}
  for +c: Char
  for +t: String
  {FAf.ffi(afw_spell_req(x, SCon{c, t})) == Wr.err("aux_fallback: input left over") : String}

law afw_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FAf.ffi(s)) == False{} : Bool}
  exs x: FAf.Req
  {(s, (afw_req_fits(x), FAf.ffi(s))) == (afw_spell_req(x, ""), (True{}, afw_spell_answer(x))) : String & (Bool & String)}

law afw_malformed_unless_request:
  for +s: String
  for other: {String.eq(FAf.ffi(s), Wr.err("aux_fallback: malformed request")) == False{} : Bool}
  exs x: FAf.Req
  exs rest: String
  {(s, afw_req_fits(x)) == (afw_spell_req(x, rest), True{}) : String & Bool}

law afw_tags_example:
  {[FAf.ffi("0,0,0,T"), FAf.ffi("0,0,1,F"), FAf.ffi("0,0,2,0,T"), FAf.ffi("0,0,2,0,F"), FAf.ffi("1,1,0,0,0,3,7,"), FAf.ffi("1,1,0,0,1,10,5,"), FAf.ffi("1,1,0,0,1,0,5,"), FAf.ffi("1,1,0,0,1,4,5,"), FAf.ffi("2,2,1,2,3,1,1,2,3,"), FAf.ffi("2,0,0,"), FAf.ffi("3,"), FAf.ffi("0,0,3,T"), FAf.ffi("1,2,0,"), FAf.ffi("1,1,0,0,2,5,5,"), FAf.ffi("2,3,0,"), FAf.ffi("0,0,0,X"), FAf.ffi("0,0,0,Tx"), FAf.ffi("1,1,0,0,1,10,5,,")] == ["0,0,", "0,0,", "1,0,0,", "0,2,0,0,0,", "2,0,0,3,", "1,", "1,", "2,0,0,5,", "1,2,1,2,3,1,1,2,3,", "1,0,0,", Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: malformed request"), Wr.err("aux_fallback: input left over"), Wr.err("aux_fallback: input left over")] : List<&2, String>}
