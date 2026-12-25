import Base
import ../bend/skill_load.bend as Sk
import ../bend/ffi_skill_load.bend as FSk
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law skill_failure_reported:
  for cs: List<&2, Sk.Cand>
  for i: Nat
  for +c: Sk.Cand
  for at: {List.get(&2, Sk.Cand, cs, i) == Some{c} : Maybe<&2, Sk.Cand>}
  {Bool.or(Sk.listed(Sk.loaded(cs), Sk.Cand.path(c)), Sk.listed(Sk.named(Sk.diags(cs)), Sk.Cand.path(c))) == True{} : Bool}

law skill_loaded_not_failed:
  for cs: List<&2, Sk.Cand>
  for +n: Nat
  for +d: {Sk.distinct(cs) == True{} : Bool}
  {Bool.and(Sk.listed(Sk.loaded(cs), n), Sk.listed(Sk.named(Sk.diags(cs)), n)) == False{} : Bool}

law skill_distinct_example:
  {Sk.distinct([Sk.Cand{0n, Sk.Good{}}, Sk.Cand{1n, Sk.Unreadable{}}]) == True{} : Bool} &
  {Sk.distinct([Sk.Cand{0n, Sk.Good{}}, Sk.Cand{0n, Sk.Malformed{}}]) == False{} : Bool}

law skill_loaded_order:
  for +xs: List<&2, Sk.Cand>
  for +ys: List<&2, Sk.Cand>
  {Sk.loaded(List.append(&2, Sk.Cand, xs, ys)) == List.append(&2, Nat, Sk.loaded(xs), Sk.loaded(ys)) : List<&2, Nat>}

law skill_loaded_one:
  for +p: Nat
  {Sk.loaded([Sk.Cand{p, Sk.Good{}}]) == [p] : List<&2, Nat>} &
  {Sk.loaded([Sk.Cand{p, Sk.Unreadable{}}]) == [] : List<&2, Nat>} &
  {Sk.loaded([Sk.Cand{p, Sk.Malformed{}}]) == [] : List<&2, Nat>} &
  {Sk.loaded([Sk.Cand{p, Sk.Incomplete{}}]) == [] : List<&2, Nat>}

law skill_diags_order:
  for +xs: List<&2, Sk.Cand>
  for +ys: List<&2, Sk.Cand>
  {Sk.diags(List.append(&2, Sk.Cand, xs, ys)) == List.append(&2, Sk.Diag, Sk.diags(xs), Sk.diags(ys)) : List<&2, Sk.Diag>}

law skill_diags_one:
  for +p: Nat
  {Sk.diags([Sk.Cand{p, Sk.Good{}}]) == [] : List<&2, Sk.Diag>} &
  {Sk.diags([Sk.Cand{p, Sk.Unreadable{}}]) == [Sk.Diag{p, 0n}] : List<&2, Sk.Diag>} &
  {Sk.diags([Sk.Cand{p, Sk.Malformed{}}]) == [Sk.Diag{p, 1n}] : List<&2, Sk.Diag>} &
  {Sk.diags([Sk.Cand{p, Sk.Incomplete{}}]) == [Sk.Diag{p, 2n}] : List<&2, Sk.Diag>}

def sl_utf8.pick(b: Bool, x: Nat, y: Nat) -> Nat:
  match b:
    case True{}:
      x
    case False{}:
      y

def sl_utf8(c: Char) -> Nat:
  match c:
    case Chr{+x}:
      sl_utf8.pick(U32.is_lt(x, 128), 1n, sl_utf8.pick(U32.is_lt(x, 2048), 2n, sl_utf8.pick(U32.is_lt(x, 65536), 3n, 4n)))

def sl_bytes(s: String) -> Nat:
  match s:
    case SNil{}:
      0n
    case SCon{c, t}:
      Nat.add(sl_utf8(c), sl_bytes(t))

def sl_in(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def sl_white(c: Char) -> Bool:
  +x = Char.to_u32(c)
  Bool.or(sl_in(x, 9, 13), Bool.or(U32.is_eq(x, 32), Bool.or(U32.is_eq(x, 133), Bool.or(U32.is_eq(x, 160), Bool.or(U32.is_eq(x, 5760), Bool.or(sl_in(x, 8192, 8202), Bool.or(U32.is_eq(x, 8232), Bool.or(U32.is_eq(x, 8233), Bool.or(U32.is_eq(x, 8239), Bool.or(U32.is_eq(x, 8287), U32.is_eq(x, 12288)))))))))))

def sl_blank(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sl_white(c), sl_blank(t))

def sl_desc(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      ""
    case Some{d}:
      d

def sl_name_char(c: Char) -> Bool:
  +x = Char.to_u32(c)
  Bool.or(sl_in(x, 97, 122), Bool.or(sl_in(x, 48, 57), U32.is_eq(x, 45)))

def sl_name_chars(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(sl_name_char(c), sl_name_chars(t))

def sl_name_ok(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.and(sl_name_char(c), sl_name_chars(t))

def sl_dash_first(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Char.is_eq(c, '-')

def sl_edge(+s: String) -> Bool:
  Bool.or(sl_dash_first(s), sl_dash_first(String.reverse(s)))

def sl_pair.go(s: String, prev: Bool) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, t}:
      +d = Char.is_eq(c, '-')
      Bool.or(Bool.and(prev, d), sl_pair.go(t, d))

def sl_pair(s: String) -> Bool:
  sl_pair.go(s, False{})

def sl_only(b: Bool, x: String) -> List<&2, String>:
  match b:
    case True{}:
      [x]
    case False{}:
      []

def sl_messages(+name: String, +parent: String, +d: String) -> List<&2, String>:
  +n = sl_bytes(d)
  +k = sl_bytes(name)
  +blank = sl_blank(d)
  List.concat(&2, String, [sl_only(blank, "description is required"), sl_only(Bool.and(Bool.not(blank), Nat.is_lt(1024n, n)), String.concat(["description exceeds 1024 characters (", Nat.show(n), ")"])), sl_only(Bool.not(String.eq(name, parent)), String.concat(["name \"", name, "\" does not match parent directory \"", parent, "\""])), sl_only(Nat.is_lt(64n, k), String.concat(["name exceeds 64 characters (", Nat.show(k), ")"])), sl_only(Bool.not(sl_name_ok(name)), "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)"), sl_only(sl_edge(name), "name must not start or end with a hyphen"), sl_only(sl_pair(name), "name must not contain consecutive hyphens")])

def sl_loaded(c: Sk.Checked) -> Bool:
  match c:
    case Sk.Checked{l, n, ms}:
      l

def sl_name(c: Sk.Checked) -> String:
  match c:
    case Sk.Checked{l, n, ms}:
      n

def sl_msgs(c: Sk.Checked) -> List<&2, String>:
  match c:
    case Sk.Checked{l, n, ms}:
      ms

def sl_drop_start.at(w: Bool, c: Char, t: String, r: String) -> String:
  match w:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def sl_drop_start(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      sl_drop_start.at(sl_white(c), c, t, sl_drop_start(t))

def sl_drop_end.at(w: Bool, c: Char, r: String) -> String:
  match w:
    case True{}:
      match r:
        case SNil{}:
          SNil{}
        case SCon{d, u}:
          SCon{c, SCon{d, u}}
    case False{}:
      SCon{c, r}

def sl_drop_end(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      sl_drop_end.at(sl_white(c), c, sl_drop_end(t))

def sl_trim(s: String) -> String:
  sl_drop_end(sl_drop_start(s))

def sl_dark(l: String) -> Bool:
  Bool.not(sl_blank(l))

def sl_head(ls: List<&2, String>) -> String:
  match ls:
    case Nil{}:
      ""
    case l <> rest:
      l

def sl_line(ls: List<&2, String>) -> String:
  sl_trim(sl_head(List.filter(~String, ~sl_dark, ls)))

law skill_loads_iff_described:
  for m: Maybe<&2, String>
  for +parent: String
  for +dm: Maybe<&2, String>
  {sl_loaded(Sk.check(m, parent, dm)) == Bool.not(sl_blank(sl_desc(dm))) : Bool}

law skill_name_falls_back:
  for +parent: String
  for +dm: Maybe<&2, String>
  for +c: Char
  for +t: String
  {sl_name(Sk.check(None{}, parent, dm)) == parent : String} &
  {sl_name(Sk.check(Some{""}, parent, dm)) == parent : String} &
  {sl_name(Sk.check(Some{SCon{c, t}}, parent, dm)) == SCon{c, t} : String}

law skill_messages:
  for +m: Maybe<&2, String>
  for +parent: String
  for +dm: Maybe<&2, String>
  {sl_msgs(Sk.check(m, parent, dm)) == sl_messages(sl_name(Sk.check(m, parent, dm)), parent, sl_desc(dm)) : List<&2, String>}

law skill_template_given:
  for +d: String
  for e: {String.is_empty(d) == False{} : Bool}
  for body: String
  {Sk.summary(Some{d}, body) == d : String}

law skill_template_short:
  for +body: String
  for +s: {Nat.is_lt(60n, String.length(sl_line(String.lines(body)))) == False{} : Bool}
  {Sk.summary(None{}, body) == sl_line(String.lines(body)) : String} &
  {Sk.summary(Some{""}, body) == sl_line(String.lines(body)) : String}

law skill_template_long:
  for +body: String
  for +s: {Nat.is_lt(60n, String.length(sl_line(String.lines(body)))) == True{} : Bool}
  {Sk.summary(None{}, body) == String.append(String.take(sl_line(String.lines(body)), 60n), "...") : String} &
  {Sk.summary(Some{""}, body) == String.append(String.take(sl_line(String.lines(body)), 60n), "...") : String}

def spell_text(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))

def spell_ask(a: Sk.Ask, rest: String) -> String:
  match a:
    case Sk.AskSkill{n, p, d}:
      Wr.put_nat(0n, spell_text(n, Wr.put_str(p, spell_text(d, rest))))
    case Sk.AskTemplate{d, b}:
      Wr.put_nat(1n, spell_text(d, Wr.put_str(b, rest)))

def text_fits(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      LawsBase.wire_fits(String.length(x))

def ask_fits(a: Sk.Ask) -> Bool:
  match a:
    case Sk.AskSkill{n, p, d}:
      Bool.and(text_fits(n), Bool.and(LawsBase.wire_fits(String.length(p)), text_fits(d)))
    case Sk.AskTemplate{d, b}:
      Bool.and(text_fits(d), LawsBase.wire_fits(String.length(b)))

def spell_checked(c: Sk.Checked) -> String:
  match c:
    case Sk.Checked{l, n, ms}:
      Wr.put_bool(l, Wr.put_str(n, LawsBase.wire_spell_strs(ms, "")))

def spell_reply(a: Sk.Ask) -> String:
  match a:
    case Sk.AskSkill{n, p, d}:
      spell_checked(Sk.check(n, p, d))
    case Sk.AskTemplate{d, b}:
      Wr.put_str(Sk.summary(d, b), "")

law skill_ffi_answers:
  for +a: Sk.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FSk.ffi(spell_ask(a, "")) == spell_reply(a) : String}

law skill_ffi_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSk.ffi(s)) == False{} : Bool}
  exs a: Sk.Ask
  {s == spell_ask(a, "") : String} & {ask_fits(a) == True{} : Bool}

law skill_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FSk.ffi(s)) == True{} : Bool}
  {FSk.ffi(s) == Wr.err("skill_load: malformed request") : String}

law skill_ffi_example:
  {FSk.ffi("0,1,10,web-search10,web-search1,14,Search the web") == "T10,web-search0," : String} &
  {FSk.ffi("0,0,5,Bad--1,2,\u{3000} ") == "F5,Bad--4,23,description is required75,name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)40,name must not start or end with a hyphen41,name must not contain consecutive hyphens" : String} &
  {Sk.check(Some{"éééééééééééééééééééééééééééééééé-"}, "dir", Some{"d"}) == Sk.Checked{True{}, "éééééééééééééééééééééééééééééééé-", ["name \"éééééééééééééééééééééééééééééééé-\" does not match parent directory \"dir\"", "name exceeds 64 characters (65)", "name contains invalid characters (must be lowercase a-z, 0-9, hyphens only)", "name must not start or end with a hyphen"]} : Sk.Checked} &
  {FSk.ffi("1,0,8,\n  hi \nx") == "2,hi" : String} &
  {FSk.ffi("1,1,0,64,  01234567890123456789012345678901234567890123456789012345678901") == "63,012345678901234567890123456789012345678901234567890123456789..." : String} &
  {FSk.ffi("1,1,5,given1,xy") == Wr.err("skill_load: malformed request") : String} &
  {FSk.ffi("2,") == Wr.err("skill_load: malformed request") : String}
