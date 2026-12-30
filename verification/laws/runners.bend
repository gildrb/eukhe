import Base
import ../bend/ffi_runners.bend as FRu
import ../bend/runners.bend as Ru
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law gate_covers_every_runner:
  for +i: Nat
  for +t: Ru.ToolReg
  for at: {List.get(&2, Ru.ToolReg, Ru.registry(), i) == Some{t} : Maybe<&2, Ru.ToolReg>}
  for runs: {Ru.runs(t) == True{} : Bool}
  {Ru.gated(t) == True{} : Bool}

law python_gated_each_call:
  {Ru.find(Ru.registry(), "python") == Some{Ru.ToolReg{"python", [Ru.exec()], Ru.EachCall{}}} : Maybe<&2, Ru.ToolReg>}

def read_names() -> List<&2, String>:
  ["read", "grep", "glob", "zoom", "date"]

def worker_names() -> List<&2, String>:
  ["worker_assign", "worker_forward", "worker_status"]

def named_in(+n: String, ns: List<&2, String>) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case m <> rest:
      Bool.or(String.eq(m, n), named_in(n, rest))

def no_caps(c: List<&2, Nat>) -> Bool:
  match c:
    case Nil{}:
      True{}
    case x <> rest:
      False{}

def quiet(t: Ru.ToolReg) -> Bool:
  match t:
    case Ru.ToolReg{n, c, g}:
      Bool.and(no_caps(c), Bool.not(Ru.Gate.gated(g)))

def main_ok(+t: Ru.ToolReg) -> Bool:
  Bool.and(quiet(t), Bool.or(named_in(Ru.ToolReg.name(t), read_names()), named_in(Ru.ToolReg.name(t), worker_names())))

def worker_tool(+t: Ru.ToolReg) -> Bool:
  named_in(Ru.ToolReg.name(t), worker_names())

law main_roster_read_or_workers:
  for +chat: Bool
  for +i: Nat
  for +t: Ru.ToolReg
  for at: {List.get(&2, Ru.ToolReg, Ru.main_roster(chat), i) == Some{t} : Maybe<&2, Ru.ToolReg>}
  {main_ok(t) == True{} : Bool}

law main_roster_offers_workers:
  for +chat: Bool
  {Ru.find(Ru.main_roster(chat), "worker_assign") == Some{Ru.plain("worker_assign")} : Maybe<&2, Ru.ToolReg>} &
  {Ru.find(Ru.main_roster(chat), "worker_forward") == Some{Ru.plain("worker_forward")} : Maybe<&2, Ru.ToolReg>} &
  {Ru.find(Ru.main_roster(chat), "worker_status") == Some{Ru.plain("worker_status")} : Maybe<&2, Ru.ToolReg>}

law worker_tools_main_only:
  for +i: Nat
  for +t: Ru.ToolReg
  for at: {List.get(&2, Ru.ToolReg, Ru.registry(), i) == Some{t} : Maybe<&2, Ru.ToolReg>}
  {worker_tool(t) == False{} : Bool}

def spell_ns(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def spell_req(q: FRu.Req, rest: String) -> String:
  match q:
    case FRu.QRegistry{}:
      Wr.put_nat(2n, rest)
    case FRu.QMain{h}:
      Wr.put_nat(3n, Wr.put_bool(h, rest))

def spell_gate(g: Ru.Gate) -> Nat:
  match g:
    case Ru.Ungated{}:
      0n
    case Ru.EachStep{}:
      1n
    case Ru.EachCall{}:
      2n

def spell_tool(t: Ru.ToolReg, rest: String) -> String:
  match t:
    case Ru.ToolReg{n, c, g}:
      Wr.put_str(n, spell_ns(c, Wr.put_nat(spell_gate(g), rest)))

def spell_answer(q: FRu.Req) -> String:
  match q:
    case FRu.QRegistry{}:
      Wr.put_list(~Ru.ToolReg, ~spell_tool, Ru.registry(), "")
    case FRu.QMain{h}:
      Wr.put_list(~Ru.ToolReg, ~spell_tool, Ru.main_roster(h), "")

def malformed() -> String:
  SCon{'E', SCon{' ', "runners: malformed request"}}

law runners_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FRu.ffi(s)) == False{} : Bool}
  exs q: FRu.Req
  {s == spell_req(q, "") : String}

law runners_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FRu.ffi(s)) == True{} : Bool}
  {FRu.ffi(s) == malformed() : String}

law runners_ffi_answers:
  for +q: FRu.Req
  {FRu.ffi(spell_req(q, "")) == spell_answer(q) : String}

law runners_ffi_left_over:
  for +q: FRu.Req
  for +more: String
  for some: {String.is_empty(more) == False{} : Bool}
  {FRu.ffi(spell_req(q, more)) == malformed() : String}

law runners_ffi_example:
  {FRu.ffi("2,") == "14,6,python1,2,2,4,zoom0,0,4,date0,0,8,workflow0,0,4,read0,0,5,write0,0,4,edit0,0,4,grep0,0,4,glob0,0,4,bash7,0,1,2,3,4,5,6,1,3,dyn0,0,8,codemode0,0,27,pi.codemode.models.classify0,0,33,pi.codemode.models.generateImages0,0," : String} &
  {FRu.ffi("3,T") == "8,4,zoom0,0,4,date0,0,13,worker_assign0,0,14,worker_forward0,0,13,worker_status0,0,4,read0,0,4,grep0,0,4,glob0,0," : String}

def ru_names(ts: List<&2, Ru.ToolReg>) -> List<&2, String>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> rest:
      Ru.ToolReg.name(t) <> ru_names(rest)

law runners_registry_names:
  {ru_names(Ru.registry()) == ["python", "zoom", "date", "workflow", "read", "write", "edit", "grep", "glob", "bash", "dyn", "codemode", "pi.codemode.models.classify", "pi.codemode.models.generateImages"] : List<&2, String>}

law runners_registry_quiet:
  for +i: Nat
  for +t: Ru.ToolReg
  for at: {List.get(&2, Ru.ToolReg, Ru.registry(), i) == Some{t} : Maybe<&2, Ru.ToolReg>}
  for other: {named_in(Ru.ToolReg.name(t), ["python", "bash"]) == False{} : Bool}
  {quiet(t) == True{} : Bool}

law bash_gated_each_step:
  {Ru.find(Ru.registry(), "bash") == Some{Ru.ToolReg{"bash", [0n, 1n, 2n, 3n, 4n, 5n, 6n], Ru.EachStep{}}} : Maybe<&2, Ru.ToolReg>}

law runners_main_names:
  {[ru_names(Ru.main_roster(True{})), ru_names(Ru.main_roster(False{}))] == [["zoom", "date", "worker_assign", "worker_forward", "worker_status", "read", "grep", "glob"], ["worker_assign", "worker_forward", "worker_status", "read", "grep", "glob"]] : List<&2, List<&2, String>>}

def read_main(r: Wr.Dec<Bool>) -> Wr.Dec<FRu.Req>:
  match r:
    case Wr.Got{h, s}:
      Wr.Got{FRu.QMain{h}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def read_req.tag(t: Nat, s: String) -> Wr.Dec<FRu.Req>:
  match t:
    case 0n:
      Wr.Bad{}
    case 1n:
      Wr.Bad{}
    case 2n:
      Wr.Got{FRu.QRegistry{}, s}
    case 3n:
      read_main(Wr.get_bool(s))
    case 4n+u:
      Wr.Bad{}

def read_req.go(r: Wr.Dec<Nat>) -> Wr.Dec<FRu.Req>:
  match r:
    case Wr.Got{t, s}:
      read_req.tag(t, s)
    case Wr.Bad{}:
      Wr.Bad{}

def read_req(s: String) -> Wr.Dec<FRu.Req>:
  read_req.go(Wr.get_nat(s))

def ru_plain(n: String) -> Ru.ToolReg:
  Ru.ToolReg{n, Nil{}, Ru.Ungated{}}

def ru_main_roster(chat: Bool) -> List<&2, Ru.ToolReg>:
  match chat:
    case True{}:
      [ru_plain("zoom"), ru_plain("date"), ru_plain("worker_assign"), ru_plain("worker_forward"), ru_plain("worker_status"), ru_plain("read"), ru_plain("grep"), ru_plain("glob")]
    case False{}:
      [ru_plain("worker_assign"), ru_plain("worker_forward"), ru_plain("worker_status"), ru_plain("read"), ru_plain("grep"), ru_plain("glob")]

def ru_registry() -> List<&2, Ru.ToolReg>:
  [Ru.ToolReg{"python", [2n], Ru.EachCall{}}, ru_plain("zoom"), ru_plain("date"), ru_plain("workflow"), ru_plain("read"), ru_plain("write"), ru_plain("edit"), ru_plain("grep"), ru_plain("glob"), Ru.ToolReg{"bash", [0n, 1n, 2n, 3n, 4n, 5n, 6n], Ru.EachStep{}}, ru_plain("dyn"), ru_plain("codemode"), ru_plain("pi.codemode.models.classify"), ru_plain("pi.codemode.models.generateImages")]

def ru_reply(q: FRu.Req) -> String:
  match q:
    case FRu.QRegistry{}:
      Wr.put_list(~Ru.ToolReg, ~spell_tool, ru_registry(), "")
    case FRu.QMain{h}:
      Wr.put_list(~Ru.ToolReg, ~spell_tool, ru_main_roster(h), "")

def ru_spec.end(whole: Bool, q: FRu.Req) -> String:
  match whole:
    case True{}:
      ru_reply(q)
    case False{}:
      malformed()

def ru_spec.run(r: Wr.Dec<FRu.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      ru_spec.end(Wr.end(s), q)
    case Wr.Bad{}:
      malformed()

def ru_spec(s: String) -> String:
  ru_spec.run(read_req(s))

law runners_ffi_spec:
  for +s: String
  {FRu.ffi(s) == ru_spec(s) : String}

law runners_registry_spec:
  {Ru.registry() == ru_registry() : List<&2, Ru.ToolReg>}

def spec.end(whole: Bool, q: FRu.Req) -> String:
  match whole:
    case True{}:
      spell_answer(q)
    case False{}:
      malformed()

def spec.run(r: Wr.Dec<FRu.Req>) -> String:
  match r:
    case Wr.Got{q, s}:
      spec.end(Wr.end(s), q)
    case Wr.Bad{}:
      malformed()

def spec(s: String) -> String:
  spec.run(read_req(s))
