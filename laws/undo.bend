import Base
import ../bend/undo.bend as U
import ../bend/ffi_undo.bend as FU
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def sp_act(r: U.St & U.Act) -> U.Act:
  (st, a) = r
  a

def sp_state(r: U.St & U.Act) -> U.St:
  (st, a) = r
  st

def sp_replay(h: List<&2, U.Ev>) -> U.St:
  match h:
    case Nil{}:
      U.St{Nil{}, None{}}
    case Con{e, older}:
      sp_state(U.step(sp_replay(older), e))

def sp_live(h: List<&2, U.Ev>, k: Nat) -> List<&2, Nat>:
  match h:
    case Nil{}:
      Nil{}
    case Con{e, older}:
      match e:
        case U.TurnStart{t}:
          match k:
            case 0n:
              t <> sp_live(older, 0n)
            case 1n+j:
              sp_live(older, j)
        case U.Undo{}:
          sp_live(older, 1n+k)
        case U.Diff{s}:
          sp_live(older, k)

def sp_first.of(m: Maybe<&2, Nat>, e: U.Ev) -> Maybe<&2, Nat>:
  match m:
    case Some{t}:
      Some{t}
    case None{}:
      match e:
        case U.TurnStart{t}:
          Some{t}
        case U.Undo{}:
          None{}
        case U.Diff{s}:
          None{}

def sp_first(h: List<&2, U.Ev>) -> Maybe<&2, Nat>:
  match h:
    case Nil{}:
      None{}
    case Con{e, older}:
      sp_first.of(sp_first(older), e)

def sp_undo(live: List<&2, Nat>) -> U.Act:
  match live:
    case Nil{}:
      U.Refused{}
    case Con{t, rest}:
      U.Restore{t}

def sp_cmp(m: Maybe<&2, Nat>) -> U.Act:
  match m:
    case None{}:
      U.NoSnapshot{}
    case Some{t}:
      U.Compare{t}

def sp_head(xs: List<&2, Nat>) -> Maybe<&2, Nat>:
  match xs:
    case Nil{}:
      None{}
    case Con{x, t}:
      Some{x}

def sp_nat_eq(a: Nat, b: Nat) -> Bool:
  match a b:
    case 0n 0n:
      True{}
    case 0n 1n+y:
      False{}
    case 1n+x 0n:
      False{}
    case 1n+x 1n+y:
      sp_nat_eq(x, y)

def sp_same(a: Maybe<&2, Nat>, b: Maybe<&2, Nat>) -> Bool:
  match a b:
    case None{} None{}:
      True{}
    case None{} Some{y}:
      False{}
    case Some{x} None{}:
      False{}
    case Some{x} Some{y}:
      sp_nat_eq(x, y)

def sp_apply(r: U.Row, f: U.Fix) -> Maybe<&2, Maybe<&2, Nat>>:
  match r:
    case U.Row{b, n, h}:
      match b:
        case None{}:
          match f:
            case U.Keep{}:
              Some{n}
            case U.Remove{}:
              Some{None{}}
            case U.Write{}:
              None{}
        case Some{x}:
          match f:
            case U.Keep{}:
              Some{n}
            case U.Remove{}:
              Some{None{}}
            case U.Write{}:
              Some{Some{x}}

def sp_after.cons(m: Maybe<&2, Maybe<&2, Nat>>, rest: Maybe<&2, List<&2, Maybe<&2, Nat>>>) -> Maybe<&2, List<&2, Maybe<&2, Nat>>>:
  match m:
    case None{}:
      None{}
    case Some{c}:
      match rest:
        case None{}:
          None{}
        case Some{cs}:
          Some{c <> cs}

def sp_after(rows: List<&2, U.Row>, fs: List<&2, U.Fix>) -> Maybe<&2, List<&2, Maybe<&2, Nat>>>:
  match rows fs:
    case Nil{} Nil{}:
      Some{Nil{}}
    case Nil{} Con{f, t}:
      None{}
    case Con{r, rs} Nil{}:
      None{}
    case Con{+r, rs} Con{f, t}:
      sp_after.cons(sp_apply(r, f), sp_after(rs, t))

def sp_goal(rows: List<&2, U.Row>) -> List<&2, Maybe<&2, Nat>>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      match r:
        case U.Row{b, n, h}:
          match h:
            case True{}:
              n <> sp_goal(t)
            case False{}:
              b <> sp_goal(t)

def sp_kept(fs: List<&2, U.Fix>) -> List<&2, Bool>:
  match fs:
    case Nil{}:
      Nil{}
    case Con{f, t}:
      match f:
        case U.Keep{}:
          True{} <> sp_kept(t)
        case U.Remove{}:
          False{} <> sp_kept(t)
        case U.Write{}:
          False{} <> sp_kept(t)

def sp_alone(rows: List<&2, U.Row>) -> List<&2, Bool>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      match r:
        case U.Row{b, n, h}:
          Bool.or(h, sp_same(b, n)) <> sp_alone(t)

def sp_seen_of(same: Bool) -> U.Seen:
  match same:
    case True{}:
      U.Same{}
    case False{}:
      U.Differs{}

def sp_seens(rows: List<&2, U.Row>) -> List<&2, U.Seen>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      match r:
        case U.Row{b, n, h}:
          match h:
            case True{}:
              U.Skipped{} <> sp_seens(t)
            case False{}:
              sp_seen_of(sp_same(b, n)) <> sp_seens(t)

def sp_w_maybe(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{t}:
      1n+t

def sp_w_ev(e: U.Ev) -> Nat:
  match e:
    case U.Undo{}:
      0n
    case U.Diff{s}:
      match s:
        case U.Turn{}:
          1n
        case U.All{}:
          2n
    case U.TurnStart{t}:
      3n+t

def sp_w_held(h: Bool) -> Nat:
  match h:
    case False{}:
      0n
    case True{}:
      1n

def sp_flat(rows: List<&2, U.Row>) -> List<&2, Nat>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{r, t}:
      match r:
        case U.Row{b, n, h}:
          sp_w_maybe(b) <> (sp_w_maybe(n) <> (sp_w_held(h) <> sp_flat(t)))

def sp_w_req(q: FU.Req, rest: String) -> String:
  match q:
    case FU.QStep{st, e}:
      match st:
        case U.St{+live, b}:
          Wr.put_nat(0n, LawsBase.wire_spell_nats(live, Wr.put_nat(sp_w_maybe(b), Wr.put_nat(sp_w_ev(e), rest))))
    case FU.QFix{rows}:
      Wr.put_nat(1n, LawsBase.wire_spell_nats(sp_flat(rows), rest))
    case FU.QSeen{rows}:
      Wr.put_nat(2n, LawsBase.wire_spell_nats(sp_flat(rows), rest))

def sp_w_act(a: U.Act, rest: String) -> String:
  match a:
    case U.Took{}:
      Wr.put_nat(0n, rest)
    case U.Restore{t}:
      Wr.put_nat(1n, Wr.put_nat(t, rest))
    case U.Refused{}:
      Wr.put_nat(2n, rest)
    case U.Compare{t}:
      Wr.put_nat(3n, Wr.put_nat(t, rest))
    case U.NoSnapshot{}:
      Wr.put_nat(4n, rest)

def sp_w_fixes(fs: List<&2, U.Fix>) -> List<&2, Nat>:
  match fs:
    case Nil{}:
      Nil{}
    case Con{f, t}:
      match f:
        case U.Keep{}:
          0n <> sp_w_fixes(t)
        case U.Remove{}:
          1n <> sp_w_fixes(t)
        case U.Write{}:
          2n <> sp_w_fixes(t)

def sp_w_seens(ss: List<&2, U.Seen>) -> List<&2, Nat>:
  match ss:
    case Nil{}:
      Nil{}
    case Con{x, t}:
      match x:
        case U.Same{}:
          0n <> sp_w_seens(t)
        case U.Differs{}:
          1n <> sp_w_seens(t)
        case U.Skipped{}:
          2n <> sp_w_seens(t)

def sp_w_step(r: U.St & U.Act) -> String:
  (st, a) = r
  match st:
    case U.St{live, b}:
      sp_w_act(a, LawsBase.wire_spell_nats(live, Wr.put_nat(sp_w_maybe(b), "")))

def sp_w_reply(q: FU.Req) -> String:
  match q:
    case FU.QStep{st, e}:
      sp_w_step(U.step(st, e))
    case FU.QFix{rows}:
      LawsBase.wire_spell_nats(sp_w_fixes(U.fixes(rows)), "")
    case FU.QSeen{rows}:
      LawsBase.wire_spell_nats(sp_w_seens(U.seens(rows)), "")

def sp_fit_nats(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def sp_fit_req(q: FU.Req) -> Bool:
  match q:
    case FU.QStep{st, e}:
      match st:
        case U.St{live, b}:
          Bool.and(sp_fit_nats(live), Bool.and(LawsBase.wire_fits(sp_w_maybe(b)), LawsBase.wire_fits(sp_w_ev(e))))
    case FU.QFix{rows}:
      sp_fit_nats(sp_flat(rows))
    case FU.QSeen{rows}:
      sp_fit_nats(sp_flat(rows))

law undo_state:
  for +h: List<&2, U.Ev>
  {sp_replay(h) == U.St{sp_live(h, 0n), sp_first(h)} : U.St}

law undo_restores_newest:
  for +h: List<&2, U.Ev>
  {sp_act(U.step(sp_replay(h), U.Undo{})) == sp_undo(sp_live(h, 0n)) : U.Act}

law undo_turn_takes:
  for +st: U.St
  for t: Nat
  {sp_act(U.step(st, U.TurnStart{t})) == U.Took{} : U.Act}

law undo_turn_any_state:
  for t: Nat
  for live: List<&2, Nat>
  for f: Nat
  {sp_state(U.step(U.St{live, None{}}, U.TurnStart{t})) == U.St{t <> live, Some{t}} : U.St} & {sp_state(U.step(U.St{live, Some{f}}, U.TurnStart{t})) == U.St{t <> live, Some{f}} : U.St}

law undo_takes_newest:
  for t: Nat
  for rest: List<&2, Nat>
  for b: Maybe<&2, Nat>
  {U.step(U.St{t <> rest, b}, U.Undo{}) == (U.St{rest, b}, U.Restore{t}) : U.St & U.Act}

law undo_refused_changes_nothing:
  for +b: Maybe<&2, Nat>
  {U.step(U.St{Nil{}, b}, U.Undo{}) == (U.St{Nil{}, b}, U.Refused{}) : U.St & U.Act}

law undo_refusal_keeps_state:
  for +st: U.St
  for r: {sp_act(U.step(st, U.Undo{})) == U.Refused{} : U.Act}
  {sp_state(U.step(st, U.Undo{})) == st : U.St}

law undo_diff_compares:
  for +h: List<&2, U.Ev>
  {sp_act(U.step(sp_replay(h), U.Diff{U.Turn{}})) == sp_cmp(sp_head(sp_live(h, 0n))) : U.Act} & {sp_act(U.step(sp_replay(h), U.Diff{U.All{}})) == sp_cmp(sp_first(h)) : U.Act}

law undo_diff_any_state:
  for t: Nat
  for rest: List<&2, Nat>
  for live: List<&2, Nat>
  for b: Maybe<&2, Nat>
  for f: Nat
  {sp_act(U.step(U.St{t <> rest, b}, U.Diff{U.Turn{}})) == U.Compare{t} : U.Act} & {sp_act(U.step(U.St{Nil{}, b}, U.Diff{U.Turn{}})) == U.NoSnapshot{} : U.Act} & {sp_act(U.step(U.St{live, Some{f}}, U.Diff{U.All{}})) == U.Compare{f} : U.Act} & {sp_act(U.step(U.St{live, None{}}, U.Diff{U.All{}})) == U.NoSnapshot{} : U.Act}

law undo_diff_keeps:
  for +st: U.St
  for +s: U.Scope
  {sp_state(U.step(st, U.Diff{s})) == st : U.St}

law undo_example:
  {sp_replay([U.TurnStart{3n}, U.Undo{}, U.TurnStart{2n}, U.TurnStart{1n}]) == U.St{[3n, 1n], Some{1n}} : U.St} &
  {sp_act(U.step(sp_replay([U.Undo{}, U.TurnStart{3n}, U.Undo{}, U.TurnStart{2n}, U.TurnStart{1n}]), U.Undo{})) == U.Restore{1n} : U.Act}

law undo_restores_rows:
  for +rows: List<&2, U.Row>
  {sp_after(rows, U.fixes(rows)) == Some{sp_goal(rows)} : Maybe<&2, List<&2, Maybe<&2, Nat>>>}

law undo_touches_only_changed:
  for +rows: List<&2, U.Row>
  {sp_kept(U.fixes(rows)) == sp_alone(rows) : List<&2, Bool>}

law undo_diff_rows:
  for +rows: List<&2, U.Row>
  {U.seens(rows) == sp_seens(rows) : List<&2, U.Seen>}

law undo_entry_answers:
  for +q: FU.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FU.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law undo_entry_reads:
  for +q: FU.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FU.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FU.Req>}

law undo_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FU.ffi(s)) == False{} : Bool}
  exs r: FU.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law undo_entry_req_exact:
  for +s: String
  for +q: FU.Req
  for +rest: String
  for +h: {FU.get_req(s) == Wr.Got{q, rest} : Wr.Dec<FU.Req>}
  {s == sp_w_req(q, rest) : String} & {sp_fit_req(q) == True{} : Bool}

law undo_entry_req_example:
  {[FU.get_req("3,"), FU.get_req("01,"), FU.get_req("")] == [Wr.Bad{}, Wr.Bad{}, Wr.Bad{}] : List<&2, Wr.Dec<FU.Req>>}

law undo_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FU.ffi(s)) == True{} : Bool}
  {FU.ffi(s) == Wr.err("undo: malformed request") : String}

law undo_entry_example:
  {[FU.ffi("0,2,3,1,2,0,"), FU.ffi("0,0,0,5,"), FU.ffi("1,6,1,0,0,0,4,1,"), FU.ffi("2,6,1,2,0,3,3,1,"), FU.ffi("1,2,1,0,"), FU.ffi("1,3,1,0,2,"), FU.ffi("0,0,0,0,x")] == ["1,3,1,1,2,", "0,1,2,3,", "2,2,0,", "2,1,2,", Wr.err("undo: malformed request"), Wr.err("undo: malformed request"), Wr.err("undo: malformed request")] : List<&2, String>}
