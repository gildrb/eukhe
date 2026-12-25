import Base
import ../bend/slash_suggest.bend as Ss
import ../bend/ffi_slash_suggest.bend as FSs
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./skill_load.bend as SkillLoad

def sp_pick(b: Bool, x: Nat, y: Nat) -> Nat:
  match b:
    case True{}:
      x
    case False{}:
      y

def sp_min(+x: Nat, +y: Nat) -> Nat:
  sp_pick(Nat.is_le(x, y), x, y)

def sp_cost(b: Bool) -> Nat:
  match b:
    case True{}:
      0n
    case False{}:
      1n

def sp_lev(a: String, b: String) -> Nat:
  match a b:
    case SNil{} _:
      String.length(b)
    case SCon{c, t} SNil{}:
      Nat.add(1n, String.length(t))
    case SCon{+c, +t} SCon{+x, +u}:
      sp_min(sp_min(Nat.add(1n, sp_lev(t, SCon{x, u})), Nat.add(1n, sp_lev(SCon{c, t}, u))), Nat.add(sp_lev(t, u), sp_cost(Char.is_eq(c, x))))

def sp_ok(+e: Nat, +n: Nat) -> Bool:
  +small = Nat.is_le(n, 3n)
  Bool.or(Bool.and(small, Nat.is_le(e, 1n)), Bool.and(Bool.not(small), Bool.or(Nat.is_le(e, 2n), Nat.is_le(e, Nat.div(n, 3n)))))

def sp_low.min(d: Nat, m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      d
    case Some{e}:
      sp_min(d, e)

def sp_low(+w: String, cs: List<&2, String>) -> Maybe<&2, Nat>:
  match cs:
    case Nil{}:
      None{}
    case x <> t:
      Some{sp_low.min(sp_lev(w, x), sp_low(w, t))}

def sp_at(+w: String, +e: Nat, cs: List<&2, String>) -> Nat:
  match cs:
    case Nil{}:
      0n
    case x <> t:
      sp_pick(Nat.is_eq(sp_lev(w, x), e), 0n, Nat.add(1n, sp_at(w, e, t)))

def sp_suggest.ok(b: Bool, j: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{j}
    case False{}:
      None{}

def sp_suggest.low(+w: String, cs: List<&2, String>, m: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match m:
    case None{}:
      None{}
    case Some{+e}:
      sp_suggest.ok(sp_ok(e, SkillLoad.sl_bytes(w)), sp_at(w, e, cs))

def sp_suggest(+w: String, +cs: List<&2, String>) -> Maybe<&2, Nat>:
  sp_suggest.low(w, cs, sp_low(w, cs))

def sp_w_req(q: FSs.Req, rest: String) -> String:
  match q:
    case FSs.QSuggest{w, cs}:
      Wr.put_str(w, Wr.put_list(~String, ~Wr.put_str, cs, rest))

def sp_w_answer(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{j}:
      Wr.put_nat(1n, Wr.put_nat(j, ""))

def sp_w_reply(q: FSs.Req) -> String:
  match q:
    case FSs.QSuggest{w, cs}:
      sp_w_answer(Ss.suggest(w, cs))

def sp_fit_strs(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(LawsBase.wire_fits(String.length(x)), sp_fit_strs(t))

def sp_fit_req(q: FSs.Req) -> Bool:
  match q:
    case FSs.QSuggest{w, +cs}:
      Bool.and(LawsBase.wire_fits(String.length(w)), Bool.and(LawsBase.wire_fits(List.length(&2, String, cs)), sp_fit_strs(cs)))

law slash_suggest_distance:
  for +a: String
  for +b: String
  {Ss.dist(a, b) == sp_lev(a, b) : Nat}

law slash_suggest_first_nearest:
  for +w: String
  for +cs: List<&2, String>
  {Ss.suggest(w, cs) == sp_suggest(w, cs) : Maybe<&2, Nat>}

law slash_suggest_limit_example:
  {[sp_ok(1n, 0n), sp_ok(2n, 3n), sp_ok(1n, 3n), sp_ok(2n, 4n), sp_ok(3n, 4n), sp_ok(3n, 8n), sp_ok(3n, 9n), sp_ok(4n, 9n)] == [True{}, False{}, True{}, True{}, False{}, False{}, True{}, False{}] : List<&2, Bool>}

law slash_suggest_example:
  {[Ss.suggest("modle", ["new", "model"]), Ss.suggest("comapct", ["compact"]), Ss.suggest("zzzzzz", ["model"]), Ss.suggest("ab", ["ac", "ad"]), Ss.suggest("x", []), Ss.suggest("éé", ["ab"]), Ss.suggest("😀", ["ab"]), Ss.suggest("abc", ["a"])] == [Some{1n}, Some{0n}, None{}, Some{0n}, None{}, Some{0n}, Some{0n}, None{}] : List<&2, Maybe<&2, Nat>>}

law slash_suggest_distance_example:
  {[sp_lev("abc", "abc"), sp_lev("ab", "ac"), sp_lev("", "abc"), sp_lev("abc", ""), sp_lev("ab", "ba")] == [0n, 1n, 3n, 3n, 2n] : List<&2, Nat>}

law slash_suggest_entry_answers:
  for +q: FSs.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FSs.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law slash_suggest_entry_reads:
  for +q: FSs.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FSs.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FSs.Req>}

law slash_suggest_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSs.ffi(s)) == False{} : Bool}
  exs r: FSs.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law slash_suggest_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FSs.ffi(s)) == True{} : Bool}
  {FSs.ffi(s) == Wr.err("slash_suggest: malformed request") : String}

law slash_suggest_entry_example:
  {[FSs.ffi("5,modle2,3,new5,model"), FSs.ffi("2,zz1,5,model"), FSs.ffi("2,zz0,"), FSs.ffi("5,modle2,3,new5,modelx"), FSs.ffi("x")] == ["1,1,", "0,", "0,", Wr.err("slash_suggest: malformed request"), Wr.err("slash_suggest: malformed request")] : List<&2, String>}
