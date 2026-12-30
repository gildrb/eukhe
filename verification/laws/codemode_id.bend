import Base
import ../bend/codemode_id.bend as Ci
import ../bend/ffi_codemode_id.bend as FCi
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def letter_spec(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), Bool.and(U32.is_le(97, x), U32.is_le(x, 122)))

def digit_spec(+x: U32) -> Bool:
  Bool.and(U32.is_le(48, x), U32.is_le(x, 57))

def mark_spec(+x: U32) -> Bool:
  Bool.or(U32.is_eq(x, 95), U32.is_eq(x, 36))

def ok_spec(first: Bool, +x: U32) -> Bool:
  Bool.or(Bool.or(letter_spec(x), mark_spec(x)), Bool.and(Bool.not(first), digit_spec(x)))

def parts_spec(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          Bool.and(ok_spec(False{}, x), parts_spec(t))

def ident_spec(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          Bool.and(ok_spec(True{}, x), parts_spec(t))

def req_fits(q: FCi.Req) -> Bool:
  match q:
    case FCi.QId{n}:
      LawsBase.wire_fits(String.length(n))
    case FCi.QIs{n}:
      LawsBase.wire_fits(String.length(n))

law codemode_id_length:
  for c: Char
  for t: String
  {String.length(Ci.of(SCon{c, t})) == 1n+String.length(t) : Nat}

law codemode_id_kept:
  for a: String
  for +x: U32
  for b: String
  for ok: {ok_spec(String.is_empty(a), x) == True{} : Bool}
  {String.get(Ci.of(String.append(a, SCon{Chr{x}, b})), String.length(a)) == Some{Chr{x}} : Maybe<&2, Char>}

law codemode_id_replaced:
  for a: String
  for +x: U32
  for b: String
  for no: {ok_spec(String.is_empty(a), x) == False{} : Bool}
  {String.get(Ci.of(String.append(a, SCon{Chr{x}, b})), String.length(a)) == Some{'_'} : Maybe<&2, Char>}

law codemode_id_is_identifier:
  for s: String
  {ident_spec(Ci.of(s)) == True{} : Bool}

law codemode_id_keeps_identifiers:
  for +s: String
  for ok: {ident_spec(s) == True{} : Bool}
  {Ci.of(s) == s : String}

law codemode_id_example:
  {Ci.of("mcp__docs__search") == "mcp__docs__search" : String} &
  {Ci.of("$x_1") == "$x_1" : String} &
  {Ci.of("my-tool") == "my_tool" : String} &
  {Ci.of("1st.tool") == "_st_tool" : String} &
  {Ci.of("a😀b") == "a_b" : String} &
  {Ci.of("é") == "_" : String} &
  {Ci.of("") == "_" : String}

law codemode_id_is_of:
  for +s: String
  {Ci.test(s) == Bool.and(Bool.not(String.is_empty(s)), String.eq(Ci.of(s), s)) : Bool}

law codemode_id_is_example:
  {Ci.test("tools") == True{} : Bool} &
  {Ci.test("$x_1") == True{} : Bool} &
  {Ci.test("my-tool") == False{} : Bool} &
  {Ci.test("1st") == False{} : Bool} &
  {Ci.test("é") == False{} : Bool} &
  {Ci.test("") == False{} : Bool}

def spell_id(name: String, rest: String) -> String:
  Wr.put_nat(0n, Wr.put_str(name, rest))

def spell_is(text: String, rest: String) -> String:
  Wr.put_nat(1n, Wr.put_str(text, rest))

def spell_req(q: FCi.Req, rest: String) -> String:
  match q:
    case FCi.QId{n}:
      spell_id(n, rest)
    case FCi.QIs{n}:
      spell_is(n, rest)

law codemode_id_ffi_answers:
  for +name: String
  for fit: {LawsBase.wire_fits(String.length(name)) == True{} : Bool}
  {FCi.ffi(spell_id(name, "")) == Wr.put_str(Ci.of(name), "") : String}

law codemode_id_ffi_is:
  for +text: String
  for fit: {LawsBase.wire_fits(String.length(text)) == True{} : Bool}
  {FCi.ffi(spell_is(text, "")) == Wr.put_bool(Ci.test(text), "") : String}

law codemode_id_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCi.ffi(s)) == False{} : Bool}
  exs q: FCi.Req
  {s == spell_req(q, "") : String}

law codemode_id_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FCi.ffi(s), Wr.err("codemode_id: malformed request")) == False{} : Bool}
  exs q: FCi.Req
  exs rest: String
  {(s, req_fits(q)) == (spell_req(q, rest), True{}) : String & Bool}

law codemode_id_ffi_left_over:
  for +q: FCi.Req
  for +c: Char
  for +t: String
  for fit: {req_fits(q) == True{} : Bool}
  {FCi.ffi(spell_req(q, SCon{c, t})) == Wr.err("codemode_id: input left after the request") : String}

law codemode_id_ffi_example:
  {FCi.ffi("0,7,my-tool") == "7,my_tool" : String} &
  {FCi.ffi("0,0,") == "1,_" : String} &
  {FCi.ffi("1,7,my_tool") == "T" : String} &
  {FCi.ffi("2,7,my-tool") == Wr.err("codemode_id: malformed request") : String} &
  {FCi.ffi("0,1,ab") == Wr.err("codemode_id: input left after the request") : String}
