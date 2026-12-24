import Base
import ../../bend/refine_plan.bend as Rp
import ./model.bend as RefinePlan

def rs_rows(p: Rp.Plan) -> List<&2, Rp.Row>:
  match p:
    case Rp.Plan{rows, changes}:
      rows

def rs_changes(p: Rp.Plan) -> List<&2, String>:
  match p:
    case Rp.Plan{rows, changes}:
      changes

def rs_picks(b: Rp.Back) -> List<&2, Rp.Pick>:
  match b:
    case Rp.Back{summary, rationale, outcome, reason, picks}:
      picks

def rs_tag(c: Rp.Comp) -> Nat:
  match c:
    case Rp.KPrompt{}:
      0n
    case Rp.KMemory{}:
      1n
    case Rp.KSkill{}:
      2n
    case Rp.KSubagent{}:
      3n
    case Rp.KFactory{}:
      4n

def rs_same(a: Rp.Comp, b: Rp.Comp) -> Bool:
  Nat.is_eq(rs_tag(a), rs_tag(b))

def rs_left.at(hit: Bool, p: Bool, acc: Maybe<&2, Bool>) -> Maybe<&2, Bool>:
  match hit:
    case True{}:
      Some{p}
    case False{}:
      acc

def rs_left.out(x: Rp.Out, hit: Bool, acc: Maybe<&2, Bool>) -> Maybe<&2, Bool>:
  match x:
    case Rp.OInvalid{m}:
      acc
    case Rp.ORefused{m}:
      acc
    case Rp.ORemoved{}:
      rs_left.at(hit, False{}, acc)
    case Rp.OWritten{}:
      rs_left.at(hit, True{}, acc)

def rs_left.row(r: Rp.Row, +c: Rp.Comp, +id: String, acc: Maybe<&2, Bool>) -> Maybe<&2, Bool>:
  match r:
    case Rp.Row{rv, rc, rid, x}:
      rs_left.out(x, Bool.and(rs_same(rc, c), String.eq(rid, id)), acc)

def rs_left.go(rows: List<&2, Rp.Row>, +c: Rp.Comp, +id: String, acc: Maybe<&2, Bool>) -> Maybe<&2, Bool>:
  match rows:
    case Nil{}:
      acc
    case r <> t:
      rs_left.go(t, c, id, rs_left.row(r, c, id, acc))

def rs_left(rows: List<&2, Rp.Row>, +c: Rp.Comp, +id: String) -> Maybe<&2, Bool>:
  rs_left.go(rows, c, id, None{})

def rs_head(xs: List<&2, Maybe<&2, String>>) -> Maybe<&2, String>:
  match xs:
    case Nil{}:
      None{}
    case x <> t:
      x

def rs_cid(+e: Rp.Ed) -> Maybe<&2, String>:
  rs_head(Rp.ids([e]))

def rs_bad_verb(e: Rp.Ed) -> Rp.Verb:
  match e:
    case Rp.Ed{verb, comp, id, title, content, pyref, args, exists, differs, held}:
      match verb:
        case None{}:
          Rp.ACreate{}
        case Some{v}:
          match comp:
            case None{}:
              Rp.ACreate{}
            case Some{c}:
              v

def rs_kind(e: Rp.Ed) -> Rp.Comp:
  match e:
    case Rp.Ed{verb, comp, id, title, content, pyref, args, exists, differs, held}:
      match comp:
        case None{}:
          Rp.KMemory{}
        case Some{c}:
          c

def rs_final(v: Rp.Verb, p: Bool) -> Rp.Out:
  match v:
    case Rp.ACreate{}:
      match p:
        case True{}:
          Rp.ORefused{"entry already exists"}
        case False{}:
          Rp.OWritten{}
    case Rp.AUpdate{}:
      match p:
        case True{}:
          Rp.OWritten{}
        case False{}:
          Rp.ORefused{"entry not found"}
    case Rp.ADelete{}:
      match p:
        case True{}:
          Rp.ORemoved{}
        case False{}:
          Rp.ORefused{"entry not found"}

def rs_decide.at(m: Maybe<&2, String>, f: Rp.Out) -> Rp.Out:
  match m:
    case None{}:
      f
    case Some{x}:
      Rp.ORefused{x}

def rs_decide(o: Rp.Opts, e: Rp.Ed, +v: Rp.Verb, +c: Rp.Comp, +look: Maybe<&2, Bool>) -> Rp.Out:
  match o:
    case Rp.Opts{factory, baseline}:
      match e:
        case Rp.Ed{verb, comp, id, title, content, pyref, args, exists, differs, held}:
          rs_decide.at(RefinePlan.rs_first([RefinePlan.RsRule{Bool.and(baseline, Bool.and(Maybe.is_none(&2, Bool, look), differs)), "entry changed during refinement planning"}, RefinePlan.RsRule{Bool.and(RefinePlan.rs_is_factory(c), Bool.and(Bool.not(RefinePlan.rs_is_delete(v)), Bool.not(factory))), "the factory is disabled; run /factory on to enable it"}, RefinePlan.RsRule{Bool.not(held), "eukhe's memory is the chat: say it in your reply"}]), rs_final(v, Maybe.default(&2, Bool, look, exists)))

def rs_row.at(+o: Rp.Opts, +prev: List<&2, Rp.Row>, +e: Rp.Ed, +id: String, k: Rp.Check) -> Rp.Row:
  match k:
    case Rp.CBad{msg}:
      Rp.Row{rs_bad_verb(e), rs_kind(e), id, Rp.OInvalid{msg}}
    case Rp.COk{+v, +c}:
      Rp.Row{v, c, id, rs_decide(o, e, v, c, rs_left(prev, c, id))}

def rs_row(+o: Rp.Opts, +prev: List<&2, Rp.Row>, +e: Rp.Ed) -> Rp.Row:
  +cid = rs_cid(e)
  rs_row.at(o, prev, e, Maybe.default(&2, String, cid, ""), Rp.check(e, cid))

def rs_applied(r: Rp.Row) -> Bool:
  match r:
    case Rp.Row{v, c, id, x}:
      match x:
        case Rp.OInvalid{m}:
          False{}
        case Rp.ORefused{m}:
          False{}
        case Rp.ORemoved{}:
          True{}
        case Rp.OWritten{}:
          True{}

def rs_line(r: Rp.Row) -> String:
  match r:
    case Rp.Row{v, c, id, x}:
      String.concat([RefinePlan.rp_verb_name(v), " ", RefinePlan.rp_comp_name(c), ":", id])

def rs_lines.each(rows: List<&2, Rp.Row>) -> List<&2, String>:
  match rows:
    case Nil{}:
      Nil{}
    case r <> t:
      rs_line(r) <> rs_lines.each(t)

def rs_lines(rows: List<&2, Rp.Row>) -> List<&2, String>:
  rs_lines.each(List.filter(~Rp.Row, ~rs_applied, rows))

def rs_plan.go(eds: List<&2, Rp.Ed>, +o: Rp.Opts, +prev: List<&2, Rp.Row>) -> List<&2, Rp.Row>:
  match eds:
    case Nil{}:
      prev
    case e <> t:
      rs_plan.go(t, o, List.append(&2, Rp.Row, prev, [rs_row(o, prev, e)]))

def rs_plan_rows(+o: Rp.Opts, eds: List<&2, Rp.Ed>) -> List<&2, Rp.Row>:
  rs_plan.go(eds, o, [])

def rs_pick(w: Rp.Was, i: Nat) -> List<&2, Rp.Pick>:
  match w:
    case Rp.Was{applied, before, after}:
      match applied:
        case False{}:
          []
        case True{}:
          match before:
            case True{}:
              match after:
                case True{}:
                  [Rp.Pick{i, Rp.AUpdate{}}]
                case False{}:
                  [Rp.Pick{i, Rp.ACreate{}}]
            case False{}:
              match after:
                case True{}:
                  [Rp.Pick{i, Rp.ADelete{}}]
                case False{}:
                  []

def rs_back.go(was: List<&2, Rp.Was>, +i: Nat, acc: List<&2, Rp.Pick>) -> List<&2, Rp.Pick>:
  match was:
    case Nil{}:
      acc
    case w <> t:
      rs_back.go(t, 1n+i, List.append(&2, Rp.Pick, rs_pick(w, i), acc))

def rs_back_picks(was: List<&2, Rp.Was>) -> List<&2, Rp.Pick>:
  rs_back.go(was, 0n, [])

law refine_plan_plan_rows:
  for +o: Rp.Opts
  for +eds: List<&2, Rp.Ed>
  {rs_rows(Rp.plan(o, eds)) == rs_plan_rows(o, eds) : List<&2, Rp.Row>}

law refine_plan_plan_lines:
  for +o: Rp.Opts
  for +eds: List<&2, Rp.Ed>
  {rs_changes(Rp.plan(o, eds)) == rs_lines(rs_rows(Rp.plan(o, eds))) : List<&2, String>}

law refine_plan_back_whole:
  for +id: String
  for was: List<&2, Rp.Was>
  {Rp.back(id, was) == Rp.Back{String.append("Rollback refinement ", id), String.append("Restores continual harness state snapshots from refinement ", String.append(id, ".")), "Faulty refinement edits are reverted.", String.append("Rollback ", id), rs_back_picks(was)} : Rp.Back}
