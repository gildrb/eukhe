import Base
import ../bend/model_name.bend as M
import ../bend/ffi_model_name.bend as FM
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_code(x: Char) -> U32:
  Char.to_u32(x)

def sp_eq(x: Char, y: Char) -> Bool:
  U32.is_eq(sp_code(x), sp_code(y))

def sp_pre(p: String, s: String) -> Bool:
  match p:
    case SNil{}:
      True{}
    case SCon{c, pt}:
      match s:
        case SNil{}:
          False{}
        case SCon{x, st}:
          Bool.and(sp_eq(c, x), sp_pre(pt, st))

def sp_same(p: String, s: String) -> Bool:
  match p:
    case SNil{}:
      String.is_empty(s)
    case SCon{c, pt}:
      match s:
        case SNil{}:
          False{}
        case SCon{x, st}:
          Bool.and(sp_eq(c, x), sp_same(pt, st))

def sp_digit(x: Char) -> Bool:
  +v = sp_code(x)
  Bool.and(U32.is_le(48, v), U32.is_le(v, 57))

def sp_zero(x: Char) -> Bool:
  U32.is_eq(sp_code(x), 48)

def sp_value(x: Char) -> Nat:
  Nat.sub(U32.to_nat(sp_code(x)), 48n)

def sp_ends(w: Bool, x: Char) -> Bool:
  match w:
    case True{}:
      U32.is_eq(sp_code(x), 45)
    case False{}:
      True{}

def sp_has_slash(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.or(U32.is_eq(sp_code(x), 47), sp_has_slash(t))

def sp_pick(b: Bool, x: String, y: String) -> String:
  match b:
    case True{}:
      x
    case False{}:
      y

def sp_seg(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+x, +t}:
      sp_pick(sp_has_slash(t), sp_seg(t), sp_pick(U32.is_eq(sp_code(x), 47), t, SCon{x, t}))

def sp_no_lf(y: String) -> Bool:
  match y:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Bool.not(U32.is_eq(sp_code(x), 10)), sp_no_lf(t))

def sp_zeros(z: String) -> Bool:
  match z:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_zero(x), sp_zeros(t))

def sp_digits(d: String) -> Bool:
  match d:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_digit(x), sp_digits(t))

def sp_sig(d: String, n: Nat) -> Bool:
  match d:
    case SNil{}:
      False{}
    case SCon{+x, +t}:
      Bool.and(Bool.and(sp_digit(x), Bool.not(sp_zero(x))), Bool.and(sp_digits(t), Bool.or(Bool.not(String.is_empty(t)), Nat.is_le(n, sp_value(x)))))

def sp_after(w: Bool, r: String) -> Bool:
  match r:
    case SNil{}:
      True{}
    case SCon{+x, t}:
      Bool.and(Bool.not(sp_digit(x)), sp_ends(w, x))

def sp_seg_start(a: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{x, t}:
      match t:
        case SNil{}:
          U32.is_eq(sp_code(x), 47)
        case SCon{y, u}:
          sp_seg_start(SCon{y, u})

type SpWs is Data:
  SpWsOne{c: U32}
  SpWsRun{lo: U32, hi: U32}

def sp_ws_rows() -> List<&2, SpWs>:
  [SpWsRun{9, 13}, SpWsOne{32}, SpWsOne{133}, SpWsOne{160}, SpWsOne{5760}, SpWsRun{8192, 8202}, SpWsOne{8232}, SpWsOne{8233}, SpWsOne{8239}, SpWsOne{8287}, SpWsOne{12288}]

def sp_ws_in(+x: U32, w: SpWs) -> Bool:
  match w:
    case SpWsOne{c}:
      U32.is_eq(x, c)
    case SpWsRun{lo, hi}:
      Bool.and(U32.is_le(lo, x), U32.is_le(x, hi))

def sp_ws_any.at(t: List<&2, SpWs>, w: SpWs, +x: U32) -> Bool:
  match t:
    case Nil{}:
      sp_ws_in(x, w)
    case v <> u:
      Bool.or(sp_ws_in(x, w), sp_ws_any.at(u, v, x))

def sp_ws_any(+x: U32, ws: List<&2, SpWs>) -> Bool:
  match ws:
    case Nil{}:
      False{}
    case w <> t:
      sp_ws_any.at(t, w, x)

def sp_ws(+x: U32) -> Bool:
  sp_ws_any(x, sp_ws_rows())

def sp_sep(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(sp_ws(x), Bool.or(U32.is_eq(x, 95), Bool.or(U32.is_eq(x, 46), U32.is_eq(x, 58))))

def sp_no_sep(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Bool.not(sp_sep(x)), sp_no_sep(t))

def sp_all_sep(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_sep(x), sp_all_sep(t))

def sp_ends_free(a: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{x, t}:
      match t:
        case SNil{}:
          Bool.not(sp_sep(x))
        case SCon{y, u}:
          sp_ends_free(SCon{y, u})

def sp_starts_free(b: String) -> Bool:
  match b:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.not(sp_sep(x))

def sp_dash_all(ts: List<&2, String>) -> List<&2, String>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> more:
      M.dash(t) <> sp_dash_all(more)

def sp_w_rule(r: M.Rule, rest: String) -> String:
  match r:
    case M.RContains{ps}:
      Wr.put_nat(0n, LawsBase.wire_spell_strs(ps, rest))
    case M.RIs{ps}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(ps, rest))
    case M.RStarts{ps}:
      Wr.put_nat(2n, LawsBase.wire_spell_strs(ps, rest))
    case M.RThen{a, b}:
      Wr.put_nat(3n, Wr.put_str(a, Wr.put_str(b, rest)))
    case M.RNumber{ps, n, w}:
      Wr.put_nat(4n, LawsBase.wire_spell_strs(ps, Wr.put_nat(n, Wr.put_bool(w, rest))))
    case M.RSegment{ps}:
      Wr.put_nat(5n, LawsBase.wire_spell_strs(ps, rest))

def sp_w_rules.items(rs: List<&2, M.Rule>, rest: String) -> String:
  match rs:
    case Nil{}:
      rest
    case r <> more:
      sp_w_rule(r, sp_w_rules.items(more, rest))

def sp_w_rules(+rs: List<&2, M.Rule>, rest: String) -> String:
  Wr.put_nat(List.length(&2, M.Rule, rs), sp_w_rules.items(rs, rest))

def sp_w_sets.items(sets: List<&2, List<&2, M.Rule>>, rest: String) -> String:
  match sets:
    case Nil{}:
      rest
    case rs <> more:
      sp_w_rules(rs, sp_w_sets.items(more, rest))

def sp_w_sets(+sets: List<&2, List<&2, M.Rule>>, rest: String) -> String:
  Wr.put_nat(List.length(&2, List<&2, M.Rule>, sets), sp_w_sets.items(sets, rest))

def sp_w_groups.items(gs: List<&2, List<&2, String>>, rest: String) -> String:
  match gs:
    case Nil{}:
      rest
    case g <> more:
      LawsBase.wire_spell_strs(g, sp_w_groups.items(more, rest))

def sp_w_groups(+gs: List<&2, List<&2, String>>, rest: String) -> String:
  Wr.put_nat(List.length(&2, List<&2, String>, gs), sp_w_groups.items(gs, rest))

def sp_w_req(q: FM.Req, rest: String) -> String:
  match q:
    case FM.QHolds{sets, gs}:
      Wr.put_nat(0n, sp_w_sets(sets, sp_w_groups(gs, rest)))
    case FM.QDash{ts}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(ts, rest))

def sp_w_bools.items(bs: List<&2, Bool>, rest: String) -> String:
  match bs:
    case Nil{}:
      rest
    case b <> more:
      Wr.put_bool(b, sp_w_bools.items(more, rest))

def sp_w_bools(+bs: List<&2, Bool>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Bool, bs), sp_w_bools.items(bs, rest))

def sp_w_reply(q: FM.Req) -> String:
  match q:
    case FM.QHolds{sets, gs}:
      sp_w_bools(M.holds(sets, gs), "")
    case FM.QDash{ts}:
      LawsBase.wire_spell_strs(sp_dash_all(ts), "")

def sp_fit_rule(r: M.Rule) -> Bool:
  match r:
    case M.RContains{ps}:
      LawsBase.wire_strs_fit(ps)
    case M.RIs{ps}:
      LawsBase.wire_strs_fit(ps)
    case M.RStarts{ps}:
      LawsBase.wire_strs_fit(ps)
    case M.RThen{a, b}:
      Bool.and(LawsBase.wire_fits(String.length(a)), LawsBase.wire_fits(String.length(b)))
    case M.RNumber{ps, n, w}:
      Bool.and(LawsBase.wire_strs_fit(ps), LawsBase.wire_fits(n))
    case M.RSegment{ps}:
      LawsBase.wire_strs_fit(ps)

def sp_fit_rules(rs: List<&2, M.Rule>) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> more:
      Bool.and(sp_fit_rule(r), sp_fit_rules(more))

def sp_fit_set(+rs: List<&2, M.Rule>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, M.Rule, rs)), sp_fit_rules(rs))

def sp_fit_sets.all(sets: List<&2, List<&2, M.Rule>>) -> Bool:
  match sets:
    case Nil{}:
      True{}
    case rs <> more:
      Bool.and(sp_fit_set(rs), sp_fit_sets.all(more))

def sp_fit_sets(+sets: List<&2, List<&2, M.Rule>>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, List<&2, M.Rule>, sets)), sp_fit_sets.all(sets))

def sp_fit_groups.all(gs: List<&2, List<&2, String>>) -> Bool:
  match gs:
    case Nil{}:
      True{}
    case g <> more:
      Bool.and(LawsBase.wire_strs_fit(g), sp_fit_groups.all(more))

def sp_fit_groups(+gs: List<&2, List<&2, String>>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, List<&2, String>, gs)), sp_fit_groups.all(gs))

def sp_fit_req(q: FM.Req) -> Bool:
  match q:
    case FM.QHolds{sets, gs}:
      Bool.and(sp_fit_sets(sets), sp_fit_groups(gs))
    case FM.QDash{ts}:
      LawsBase.wire_strs_fit(ts)

law model_name_contains_complete:
  for +pre: List<&2, String>
  for +p: String
  for +post: List<&2, String>
  for +a: String
  for +b: String
  {M.rule(M.RContains{List.append(&2, String, pre, p <> post)}, String.append(a, String.append(p, b))) == True{} : Bool}

law model_name_contains_sound:
  for +ps: List<&2, String>
  for +s: String
  for h: {M.rule(M.RContains{ps}, s) == True{} : Bool}
  exs pre: List<&2, String>
  exs p: String
  exs post: List<&2, String>
  exs a: String
  exs b: String
  {ps == List.append(&2, String, pre, p <> post) : List<&2, String>} & {s == String.append(a, String.append(p, b)) : String}

law model_name_is_complete:
  for +pre: List<&2, String>
  for +s: String
  for +post: List<&2, String>
  {M.rule(M.RIs{List.append(&2, String, pre, s <> post)}, s) == True{} : Bool}

law model_name_is_sound:
  for +ps: List<&2, String>
  for +s: String
  for h: {M.rule(M.RIs{ps}, s) == True{} : Bool}
  exs pre: List<&2, String>
  exs post: List<&2, String>
  {ps == List.append(&2, String, pre, s <> post) : List<&2, String>}

law model_name_starts_complete:
  for +pre: List<&2, String>
  for +p: String
  for +post: List<&2, String>
  for +b: String
  {M.rule(M.RStarts{List.append(&2, String, pre, p <> post)}, String.append(p, b)) == True{} : Bool}

law model_name_starts_sound:
  for +ps: List<&2, String>
  for +s: String
  for h: {M.rule(M.RStarts{ps}, s) == True{} : Bool}
  exs pre: List<&2, String>
  exs p: String
  exs post: List<&2, String>
  exs b: String
  {ps == List.append(&2, String, pre, p <> post) : List<&2, String>} & {s == String.append(p, b) : String}

law model_name_then_complete:
  for +a: String
  for +b: String
  for +x: String
  for +y: String
  for +z: String
  for h: {sp_no_lf(y) == True{} : Bool}
  {M.rule(M.RThen{a, b}, String.append(x, String.append(a, String.append(y, String.append(b, z))))) == True{} : Bool}

law model_name_then_sound:
  for +a: String
  for +b: String
  for +s: String
  for h: {M.rule(M.RThen{a, b}, s) == True{} : Bool}
  exs x: String
  exs y: String
  exs z: String
  {s == String.append(x, String.append(a, String.append(y, String.append(b, z)))) : String} & {sp_no_lf(y) == True{} : Bool}

law model_name_number_complete:
  for +pre: List<&2, String>
  for +p: String
  for +post: List<&2, String>
  for +z: String
  for +d: String
  for +r: String
  for +n: Nat
  for +w: Bool
  for hz: {sp_zeros(z) == True{} : Bool}
  for hd: {sp_sig(d, n) == True{} : Bool}
  for hr: {sp_after(w, r) == True{} : Bool}
  {M.rule(M.RNumber{List.append(&2, String, pre, p <> post), n, w}, String.append(p, String.append(z, String.append(d, r)))) == True{} : Bool}

law model_name_number_sound:
  for +ps: List<&2, String>
  for +s: String
  for +n: Nat
  for +w: Bool
  for h: {M.rule(M.RNumber{ps, n, w}, s) == True{} : Bool}
  exs pre: List<&2, String>
  exs p: String
  exs post: List<&2, String>
  exs z: String
  exs d: String
  exs r: String
  {ps == List.append(&2, String, pre, p <> post) : List<&2, String>} & ({s == String.append(p, String.append(z, String.append(d, r))) : String} & ({sp_zeros(z) == True{} : Bool} & ({sp_sig(d, n) == True{} : Bool} & {sp_after(w, r) == True{} : Bool})))

law model_name_segment_complete:
  for +pre: List<&2, String>
  for +p: String
  for +post: List<&2, String>
  for +a: String
  for +b: String
  for ha: {sp_seg_start(a) == True{} : Bool}
  for hb: {sp_has_slash(String.append(p, b)) == False{} : Bool}
  {M.rule(M.RSegment{List.append(&2, String, pre, p <> post)}, String.append(a, String.append(p, b))) == True{} : Bool}

law model_name_segment_sound:
  for +ps: List<&2, String>
  for +s: String
  for h: {M.rule(M.RSegment{ps}, s) == True{} : Bool}
  exs pre: List<&2, String>
  exs p: String
  exs post: List<&2, String>
  exs a: String
  exs b: String
  {ps == List.append(&2, String, pre, p <> post) : List<&2, String>} & ({s == String.append(a, String.append(p, b)) : String} & ({sp_seg_start(a) == True{} : Bool} & {sp_has_slash(String.append(p, b)) == False{} : Bool}))

law model_name_holds_cell_complete:
  for +pre: List<&2, M.Rule>
  for +r: M.Rule
  for +post: List<&2, M.Rule>
  for +gp: List<&2, String>
  for +s: String
  for +gq: List<&2, String>
  for h: {M.rule(r, s) == True{} : Bool}
  {M.holds([List.append(&2, M.Rule, pre, r <> post)], [List.append(&2, String, gp, s <> gq)]) == [True{}] : List<&2, Bool>}

law model_name_holds_cell_sound:
  for +rs: List<&2, M.Rule>
  for +g: List<&2, String>
  for h: {M.holds([rs], [g]) == [True{}] : List<&2, Bool>}
  exs pre: List<&2, M.Rule>
  exs r: M.Rule
  exs post: List<&2, M.Rule>
  exs gp: List<&2, String>
  exs s: String
  exs gq: List<&2, String>
  {rs == List.append(&2, M.Rule, pre, r <> post) : List<&2, M.Rule>} & ({g == List.append(&2, String, gp, s <> gq) : List<&2, String>} & {M.rule(r, s) == True{} : Bool})

law model_name_holds_count:
  for +sets: List<&2, List<&2, M.Rule>>
  for +groups: List<&2, List<&2, String>>
  {List.length(&2, Bool, M.holds(sets, groups)) == Nat.mul(List.length(&2, List<&2, String>, groups), List.length(&2, List<&2, M.Rule>, sets)) : Nat}

law model_name_holds_groups_append:
  for +sets: List<&2, List<&2, M.Rule>>
  for +g1: List<&2, List<&2, String>>
  for +g2: List<&2, List<&2, String>>
  {M.holds(sets, List.append(&2, List<&2, String>, g1, g2)) == List.append(&2, Bool, M.holds(sets, g1), M.holds(sets, g2)) : List<&2, Bool>}

law model_name_holds_sets_append:
  for +s1: List<&2, List<&2, M.Rule>>
  for +s2: List<&2, List<&2, M.Rule>>
  for +g: List<&2, String>
  {M.holds(List.append(&2, List<&2, M.Rule>, s1, s2), [g]) == List.append(&2, Bool, M.holds(s1, [g]), M.holds(s2, [g])) : List<&2, Bool>}

law model_name_dash_plain:
  for +s: String
  for h: {sp_no_sep(s) == True{} : Bool}
  {M.dash(s) == s : String}

law model_name_dash_split:
  for +a: String
  for +c: Char
  for +r: String
  for +b: String
  for ha: {sp_ends_free(a) == True{} : Bool}
  for hr: {sp_all_sep(SCon{c, r}) == True{} : Bool}
  for hb: {sp_starts_free(b) == True{} : Bool}
  {M.dash(String.append(a, String.append(SCon{c, r}, b))) == String.append(M.dash(a), SCon{'-', M.dash(b)}) : String}

law model_name_rule_example:
  {[M.rule(M.RNumber{["gpt-5."], 6n, True{}}, "gpt-5.6"), M.rule(M.RNumber{["gpt-5."], 6n, True{}}, "gpt-5.10.1"), M.rule(M.RNumber{["gpt-5."], 6n, True{}}, "gpt-5.010-x"), M.rule(M.RNumber{["gemini-"], 3n, False{}}, "gemini-2.5"), M.rule(M.RNumber{["gemini-"], 3n, False{}}, "gemini-25"), M.rule(M.RNumber{["gemini-", "gemini-live-"], 3n, False{}}, "gemini-live-3"), M.rule(M.RThen{"claude", "-4-"}, "claude-opus-4-6"), M.rule(M.RThen{"-4-", "claude"}, SCon{'x', SCon{'-', SCon{'4', SCon{'-', SCon{'\n', "claude"}}}}}), M.rule(M.RSegment{["qwen", "qwq"]}, "vendor/qwq-32b"), M.rule(M.RSegment{["qwen"]}, "qwen/llama"), M.rule(M.RIs{["gpt-5.4"]}, "gpt-5.45"), M.rule(M.RContains{["2.5-flash"]}, "x-2.5-flash-y")] == [True{}, False{}, True{}, False{}, True{}, True{}, True{}, False{}, True{}, False{}, False{}, True{}] : List<&2, Bool>}

law model_name_dash_example:
  {[M.dash("a 1.5:_b"), M.dash(SCon{'a', SCon{Chr{12288}, "b"}}), M.dash("ab")] == ["a-1-5-b", "a-b", "ab"] : List<&2, String>}

law model_name_entry_decides:
  for +q: FM.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FM.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law model_name_entry_left_over:
  for +q: FM.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FM.ffi(sp_w_req(q, rest)) == Wr.err("model_name: malformed request") : String}

law model_name_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FM.ffi(s)) == False{} : Bool}
  exs q: FM.Req
  {(s, (sp_fit_req(q), FM.ffi(s))) == (sp_w_req(q, ""), (True{}, sp_w_reply(q))) : String & (Bool & String)}

law model_name_entry_unknown_request:
  for +n: Nat
  for +rest: String
  {FM.ffi(Wr.put_nat(2n+n, rest)) == Wr.err("model_name: malformed request") : String}

law model_name_entry_unknown_rule:
  for +m: Nat
  for +j: Nat
  for +n: Nat
  for +rest: String
  {FM.ffi(Wr.put_nat(0n, Wr.put_nat(1n+m, Wr.put_nat(1n+j, Wr.put_nat(6n+n, rest))))) == Wr.err("model_name: malformed request") : String}

law model_name_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FM.ffi(s), Wr.err("model_name: malformed request")) == False{} : Bool}
  exs q: FM.Req
  exs rest: String
  {(s, sp_fit_req(q)) == (sp_w_req(q, rest), True{}) : String & Bool}

law model_name_entry_example:
  {[FM.ffi("1,1,3,a b"), FM.ffi("0,2,1,0,1,1,b1,3,1,a1,c1,1,3,abc"), FM.ffi("0,1,1,4,1,2,v.6,T1,1,3,v.7"), FM.ffi("0,0,0,"), FM.ffi("2,"), FM.ffi("0,1,1,6,"), FM.ffi("1,0,x")] == ["1,3,a-b", "2,TT", "1,T", "0,", Wr.err("model_name: malformed request"), Wr.err("model_name: malformed request"), Wr.err("model_name: malformed request")] : List<&2, String>}

law model_name_entry_premises_witness:
  {(sp_fit_req(FM.QDash{["x"]}), FM.ffi("")) == (True{}, Wr.err("model_name: malformed request")) : Bool & String}
