import Base
import ../../bend/command.bend as Cmd
import ../../bend/ffi_command.bend as FCmd
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def cmd_strs_all(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, rest}:
      Bool.and(LawsBase.wire_fits(String.length(x)), cmd_strs_all(rest))

def cmd_strs_fit(+xs: List<&2, String>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, String, xs)), cmd_strs_all(xs))

def cmd_ent_fits(e: FCmd.EntW) -> Bool:
  match e:
    case FCmd.EntW{p, a, r, f, g}:
      Bool.and(cmd_strs_fit(p), cmd_strs_fit(a))

def cmd_ents_all(t: List<&2, FCmd.EntW>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case Con{e, rest}:
      Bool.and(cmd_ent_fits(e), cmd_ents_all(rest))

def cmd_sel_fits(x: Cmd.Sel) -> Bool:
  match x:
    case Cmd.NoRow{}:
      True{}
    case Cmd.Row{i}:
      LawsBase.wire_fits(i)

def cmd_query_fits(q: FCmd.Query) -> Bool:
  match q:
    case FCmd.QResolve{l}:
      LawsBase.wire_fits(String.length(l))
    case FCmd.QMenu{l}:
      LawsBase.wire_fits(String.length(l))
    case FCmd.QKey{l, x, k}:
      Bool.and(LawsBase.wire_fits(String.length(l)), cmd_sel_fits(x))

def cmd_req_fits(r: FCmd.Req) -> Bool:
  match r:
    case FCmd.Req{+t, q}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, FCmd.EntW, t)), cmd_ents_all(t)), cmd_query_fits(q))

def cmd_res_fits(r: FCmd.ResW) -> Bool:
  match r:
    case FCmd.RunsW{p, a}:
      Bool.and(cmd_strs_fit(p), LawsBase.wire_fits(String.length(a)))
    case FCmd.OpensW{p}:
      cmd_strs_fit(p)
    case FCmd.UnknownW{p, w}:
      Bool.and(cmd_strs_fit(p), LawsBase.wire_fits(String.length(w)))
    case FCmd.NoCmdW{}:
      True{}

def cmd_menu_fits(m: FCmd.MenuW) -> Bool:
  match m:
    case FCmd.NamesW{}:
      True{}
    case FCmd.KidsW{p, +xs}:
      Bool.and(cmd_strs_fit(p), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs)))
    case FCmd.ShutW{}:
      True{}

def cmd_out_fits(o: FCmd.OutW) -> Bool:
  match o:
    case FCmd.OutW{l, a, b}:
      LawsBase.wire_fits(String.length(l))

def cmd_out_back(+x: FCmd.OutW, rest: String) -> Wr.Dec<FCmd.OutW>:
  Bool.pick(Wr.Dec<FCmd.OutW>, cmd_out_fits(x), Wr.Got{x, rest}, Wr.Bad{})

def cmd_menu_got(d: Wr.Dec<FCmd.MenuW>) -> Bool:
  match d:
    case Wr.Got{x, r}:
      True{}
    case Wr.Bad{}:
      False{}

law command_ffi_round_trip:
  for +r: FCmd.Req
  for +rest: String
  for h: {cmd_req_fits(r) == True{} : Bool}
  {FCmd.get_req(FCmd.put_req(r, rest)) == Wr.Got{r, rest} : Wr.Dec<FCmd.Req>}

law command_ffi_left_over:
  for +r: FCmd.Req
  for +rest: String
  for h: {cmd_req_fits(r) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FCmd.ffi(FCmd.put_req(r, rest)) == Wr.err("command: input left over") : String}

law command_ffi_res_round_trip:
  for +x: FCmd.ResW
  for +rest: String
  for h: {cmd_res_fits(x) == True{} : Bool}
  {FCmd.get_res(FCmd.put_res(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.ResW>}

law command_ffi_menu_round_trip:
  for +x: FCmd.MenuW
  for +rest: String
  for h: {cmd_menu_fits(x) == True{} : Bool}
  {FCmd.get_menu(FCmd.put_menu(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.MenuW>}

law command_ffi_out_round_trip:
  for +x: FCmd.OutW
  for +rest: String
  for h: {cmd_out_fits(x) == True{} : Bool}
  {FCmd.get_out(FCmd.put_out(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.OutW>}

law command_ffi_witness:
  exs r: FCmd.Req
  exs s: String
  exs rest: String
  {(cmd_req_fits(r), (FCmd.get_req(s), String.is_empty(rest))) == (True{}, (Wr.Bad{}, False{})) : Bool & (Wr.Dec<FCmd.Req> & Bool)}

def cmd_codes(s: String) -> List<&2, Nat>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, r}:
      U32.to_nat(Char.to_u32(c)) <> cmd_codes(r)

def cmd_text(ns: List<&2, Nat>) -> String:
  match ns:
    case Nil{}:
      SNil{}
    case Con{n, r}:
      SCon{Chr{U32.from_nat(n)}, cmd_text(r)}

def cmd_texts(ps: List<&2, List<&2, Nat>>) -> List<&2, String>:
  match ps:
    case Nil{}:
      Nil{}
    case Con{p, r}:
      cmd_text(p) <> cmd_texts(r)

def cmd_name_codes(xs: List<&2, String>) -> List<&2, List<&2, Nat>>:
  match xs:
    case Nil{}:
      Nil{}
    case Con{x, r}:
      cmd_codes(x) <> cmd_name_codes(r)

def cmd_model_table(t: List<&2, FCmd.EntW>) -> List<&2, Cmd.Ent>:
  match t:
    case Nil{}:
      Nil{}
    case Con{FCmd.EntW{p, a, r, f, g}, rest}:
      Cmd.Ent{cmd_name_codes(p), cmd_name_codes(a), r, f, g} <> cmd_model_table(rest)

def cmd_spell_ent(e: FCmd.EntW, rest: String) -> String:
  match e:
    case FCmd.EntW{p, a, r, f, g}:
      LawsBase.wire_spell_strs(p, LawsBase.wire_spell_strs(a, Wr.put_bool(r, Wr.put_bool(f, Wr.put_bool(g, rest)))))

def cmd_spell_ents(t: List<&2, FCmd.EntW>, rest: String) -> String:
  match t:
    case Nil{}:
      rest
    case Con{e, more}:
      cmd_spell_ent(e, cmd_spell_ents(more, rest))

def cmd_spell_table(+t: List<&2, FCmd.EntW>, rest: String) -> String:
  Wr.put_nat(List.length(&2, FCmd.EntW, t), cmd_spell_ents(t, rest))

def cmd_spell_sel(x: Cmd.Sel, rest: String) -> String:
  match x:
    case Cmd.NoRow{}:
      Wr.put_nat(0n, rest)
    case Cmd.Row{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))

def cmd_spell_press(k: Cmd.Press, rest: String) -> String:
  match k:
    case Cmd.Tab{}:
      Wr.put_nat(0n, rest)
    case Cmd.Enter{}:
      Wr.put_nat(1n, rest)

def cmd_spell_query(q: FCmd.Query, rest: String) -> String:
  match q:
    case FCmd.QResolve{l}:
      Wr.put_nat(0n, Wr.put_str(l, rest))
    case FCmd.QMenu{l}:
      Wr.put_nat(1n, Wr.put_str(l, rest))
    case FCmd.QKey{l, x, k}:
      Wr.put_nat(2n, Wr.put_str(l, cmd_spell_sel(x, cmd_spell_press(k, rest))))

def cmd_spell_req(r: FCmd.Req, rest: String) -> String:
  match r:
    case FCmd.Req{t, q}:
      cmd_spell_table(t, cmd_spell_query(q, rest))

def cmd_spell_res(x: Cmd.Res) -> String:
  match x:
    case Cmd.Runs{p, a}:
      Wr.put_nat(0n, LawsBase.wire_spell_strs(cmd_texts(p), Wr.put_str(cmd_text(a), "")))
    case Cmd.Opens{p}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(cmd_texts(p), ""))
    case Cmd.Unknown{p, w}:
      Wr.put_nat(2n, LawsBase.wire_spell_strs(cmd_texts(p), Wr.put_str(cmd_text(w), "")))
    case Cmd.NoCmd{}:
      Wr.put_nat(3n, "")

def cmd_spell_menu(m: Cmd.Menu) -> String:
  match m:
    case Cmd.Names{}:
      Wr.put_nat(0n, "")
    case Cmd.Kids{p, xs}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(cmd_texts(p), LawsBase.wire_spell_nats(xs, "")))
    case Cmd.Shut{}:
      Wr.put_nat(2n, "")

def cmd_spell_out(o: Cmd.Out) -> String:
  match o:
    case Cmd.Out{l, a, b}:
      Wr.put_str(cmd_text(l), Wr.put_bool(a, Wr.put_bool(b, "")))

def cmd_spell_resw(r: FCmd.ResW, rest: String) -> String:
  match r:
    case FCmd.RunsW{p, a}:
      Wr.put_nat(0n, LawsBase.wire_spell_strs(p, Wr.put_str(a, rest)))
    case FCmd.OpensW{p}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(p, rest))
    case FCmd.UnknownW{p, w}:
      Wr.put_nat(2n, LawsBase.wire_spell_strs(p, Wr.put_str(w, rest)))
    case FCmd.NoCmdW{}:
      Wr.put_nat(3n, rest)

def cmd_spell_menuw(m: FCmd.MenuW, rest: String) -> String:
  match m:
    case FCmd.NamesW{}:
      Wr.put_nat(0n, rest)
    case FCmd.KidsW{p, xs}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(p, LawsBase.wire_spell_nats(xs, rest)))
    case FCmd.ShutW{}:
      Wr.put_nat(2n, rest)

def cmd_spell_outw(o: FCmd.OutW, rest: String) -> String:
  match o:
    case FCmd.OutW{l, a, b}:
      Wr.put_str(l, Wr.put_bool(a, Wr.put_bool(b, rest)))

def cmd_spell_answer(+t: List<&2, Cmd.Ent>, q: FCmd.Query) -> String:
  match q:
    case FCmd.QResolve{l}:
      cmd_spell_res(Cmd.resolve(t, cmd_codes(l)))
    case FCmd.QMenu{l}:
      cmd_spell_menu(Cmd.menu(t, cmd_codes(l)))
    case FCmd.QKey{l, x, k}:
      cmd_spell_out(Cmd.key(t, cmd_codes(l), x, k))

def cmd_spell_reply(r: FCmd.Req) -> String:
  match r:
    case FCmd.Req{t, q}:
      cmd_spell_answer(cmd_model_table(t), q)

def cmd_example_wire_table() -> String:
  "4,1,6,memory0,TFF2,6,memory4,view0,TTF2,6,memory5,model0,TTF1,4,goal0,TTT"

law command_ffi_req_spells:
  for +r: FCmd.Req
  for +rest: String
  {FCmd.put_req(r, rest) == cmd_spell_req(r, rest) : String}

law command_ffi_res_spells:
  for +x: FCmd.ResW
  for +rest: String
  {FCmd.put_res(x, rest) == cmd_spell_resw(x, rest) : String}

law command_ffi_menu_spells:
  for +x: FCmd.MenuW
  for +rest: String
  {FCmd.put_menu(x, rest) == cmd_spell_menuw(x, rest) : String}

law command_ffi_out_back:
  for +x: FCmd.OutW
  for +rest: String
  {FCmd.get_out(FCmd.put_out(x, rest)) == cmd_out_back(x, rest) : Wr.Dec<FCmd.OutW>}

law command_ffi_decides:
  for +r: FCmd.Req
  for h: {cmd_req_fits(r) == True{} : Bool}
  {FCmd.ffi(cmd_spell_req(r, "")) == cmd_spell_reply(r) : String}

law command_ffi_spelled_left_over:
  for +r: FCmd.Req
  for +rest: String
  for h: {cmd_req_fits(r) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FCmd.ffi(cmd_spell_req(r, rest)) == Wr.err("command: input left over") : String}

law command_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCmd.ffi(s)) == False{} : Bool}
  exs r: FCmd.Req
  {(s, (cmd_req_fits(r), FCmd.ffi(s))) == (cmd_spell_req(r, ""), (True{}, cmd_spell_reply(r))) : String & (Bool & String)}

law command_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FCmd.ffi(s), Wr.err("command: malformed request")) == False{} : Bool}
  exs r: FCmd.Req
  exs rest: String
  {(s, cmd_req_fits(r)) == (cmd_spell_req(r, rest), True{}) : String & Bool}

law command_ffi_unknown_query:
  for +t: List<&2, FCmd.EntW>
  for +n: Nat
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, FCmd.EntW, t)), cmd_ents_all(t)) == True{} : Bool}
  {FCmd.ffi(cmd_spell_table(t, Wr.put_nat(3n+n, rest))) == Wr.err("command: malformed request") : String}

law command_ffi_unknown_row:
  for +t: List<&2, FCmd.EntW>
  for +l: String
  for +n: Nat
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, FCmd.EntW, t)), cmd_ents_all(t)) == True{} : Bool}
  for hl: {LawsBase.wire_fits(String.length(l)) == True{} : Bool}
  {FCmd.ffi(cmd_spell_table(t, Wr.put_nat(2n, Wr.put_str(l, Wr.put_nat(2n+n, rest))))) == Wr.err("command: malformed request") : String}

law command_ffi_unknown_press:
  for +t: List<&2, FCmd.EntW>
  for +l: String
  for +x: Cmd.Sel
  for +n: Nat
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, FCmd.EntW, t)), cmd_ents_all(t)) == True{} : Bool}
  for hl: {Bool.and(LawsBase.wire_fits(String.length(l)), cmd_sel_fits(x)) == True{} : Bool}
  {FCmd.ffi(cmd_spell_table(t, Wr.put_nat(2n, Wr.put_str(l, cmd_spell_sel(x, Wr.put_nat(2n+n, rest)))))) == Wr.err("command: malformed request") : String}

law command_ffi_unknown_res:
  for +n: Nat
  for +rest: String
  {FCmd.get_res(Wr.put_nat(4n+n, rest)) == Wr.Bad{} : Wr.Dec<FCmd.ResW>}

law command_ffi_unknown_menu:
  for +n: Nat
  for +rest: String
  {FCmd.get_menu(Wr.put_nat(3n+n, rest)) == Wr.Bad{} : Wr.Dec<FCmd.MenuW>}

law command_ffi_res_reads_spelled:
  for +x: FCmd.ResW
  for +rest: String
  for h: {cmd_res_fits(x) == True{} : Bool}
  {FCmd.get_res(cmd_spell_resw(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.ResW>}

law command_ffi_menu_reads_spelled:
  for +x: FCmd.MenuW
  for +rest: String
  for h: {cmd_menu_fits(x) == True{} : Bool}
  {FCmd.get_menu(cmd_spell_menuw(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.MenuW>}

law command_ffi_out_reads_spelled:
  for +x: FCmd.OutW
  for +rest: String
  for h: {cmd_out_fits(x) == True{} : Bool}
  {FCmd.get_out(cmd_spell_outw(x, rest)) == Wr.Got{x, rest} : Wr.Dec<FCmd.OutW>}

law command_ffi_res_exact:
  for +s: String
  for +x: FCmd.ResW
  for +rest: String
  for h: {FCmd.get_res(s) == Wr.Got{x, rest} : Wr.Dec<FCmd.ResW>}
  {(s, cmd_res_fits(x)) == (cmd_spell_resw(x, rest), True{}) : String & Bool}

law command_ffi_menu_exact:
  for +s: String
  for +x: FCmd.MenuW
  for +rest: String
  for h: {FCmd.get_menu(s) == Wr.Got{x, rest} : Wr.Dec<FCmd.MenuW>}
  {(s, cmd_menu_fits(x)) == (cmd_spell_menuw(x, rest), True{}) : String & Bool}

law command_ffi_out_exact:
  for +s: String
  for +x: FCmd.OutW
  for +rest: String
  for h: {FCmd.get_out(s) == Wr.Got{x, rest} : Wr.Dec<FCmd.OutW>}
  {(s, cmd_out_fits(x)) == (cmd_spell_outw(x, rest), True{}) : String & Bool}

law command_ffi_req_exact:
  for +s: String
  for +r: FCmd.Req
  for +rest: String
  for h: {FCmd.get_req(s) == Wr.Got{r, rest} : Wr.Dec<FCmd.Req>}
  {(s, cmd_req_fits(r)) == (cmd_spell_req(r, rest), True{}) : String & Bool}

law command_ffi_req_example:
  {(FCmd.get_req("0,0,0,"), (FCmd.get_req("00,0,0,"), FCmd.get_req(",0,0,"))) == (Wr.Got{FCmd.Req{[], FCmd.QResolve{""}}, ""}, (Wr.Bad{}, Wr.Bad{})) : Wr.Dec<FCmd.Req> & (Wr.Dec<FCmd.Req> & Wr.Dec<FCmd.Req>)}

law command_ffi_cut_reply_example:
  {(FCmd.get_res("0,1,6,memory"), (FCmd.get_menu("1,1,6,memory"), FCmd.get_out("7,memory T"))) == (Wr.Bad{}, (Wr.Bad{}, Wr.Bad{})) : Wr.Dec<FCmd.ResW> & (Wr.Dec<FCmd.MenuW> & Wr.Dec<FCmd.OutW>)}

law command_ffi_reply_example:
  {(FCmd.get_res("0,2,6,memory5,model0,"), (FCmd.get_menu("1,1,6,memory2,1,2,"), FCmd.get_out("7,memory TF"))) == (Wr.Got{FCmd.RunsW{["memory", "model"], ""}, ""}, (Wr.Got{FCmd.KidsW{["memory"], [1n, 2n]}, ""}, Wr.Got{FCmd.OutW{"memory ", True{}, False{}}, ""})) : Wr.Dec<FCmd.ResW> & (Wr.Dec<FCmd.MenuW> & Wr.Dec<FCmd.OutW>)}

law command_ffi_long_reply_example:
  {(cmd_menu_got(FCmd.get_menu("1,0,1,99999999999999,")), FCmd.get_menu("1,0,1,100000000000000,")) == (True{}, Wr.Bad{}) : Bool & Wr.Dec<FCmd.MenuW>}

law command_ffi_example:
  {[FCmd.ffi(String.concat([cmd_example_wire_table(), "0,12,memory model"])), FCmd.ffi(String.concat([cmd_example_wire_table(), "1,7,memory "])), FCmd.ffi(String.concat([cmd_example_wire_table(), "2,3,mem1,0,0,"])), FCmd.ffi(String.concat([cmd_example_wire_table(), "7,"])), FCmd.ffi(String.concat([cmd_example_wire_table(), "2,3,mem2,0,"])), FCmd.ffi(String.concat([cmd_example_wire_table(), "2,3,mem0,5,"]))] == ["0,2,6,memory5,model0,", "1,1,6,memory2,1,2,", "7,memory TF", "E command: malformed request", "E command: malformed request", "E command: malformed request"] : List<&2, String>}

law command_ffi_premises_witness:
  {Bool.and(cmd_req_fits(FCmd.Req{[], FCmd.QResolve{""}}), Bool.and(cmd_res_fits(FCmd.NoCmdW{}), Bool.and(cmd_menu_fits(FCmd.NamesW{}), cmd_out_fits(FCmd.OutW{"", True{}, True{}})))) == True{} : Bool} & {FCmd.get_req("") == Wr.Bad{} : Wr.Dec<FCmd.Req>}
