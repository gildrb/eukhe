import Base
import ../bend/cron.bend as Cr
import ../bend/cron_store.bend as CS
import ./cron.bend as Cron
import ./cron_store.bend as CronStore
import ./cron_terms.bend as CronTerms
import ./cron_step.bend as CronStep

type Rest is Data:
  Rest{id: Nat, sched: Cr.Sched, runs: List<&2, Nat>, starts: List<&2, Nat>, hist: List<&2, Cr.Mark>}

def rest_spec(j: Cr.Job) -> Rest:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      Rest{i, s, rs, ss, h}

def started_spec(was: Maybe<&2, Cr.Claim>, now: Maybe<&2, Cr.Claim>, r: Rest) -> Rest:
  match was:
    case Some{x}:
      r
    case None{}:
      match now:
        case None{}:
          r
        case Some{x}:
          match x:
            case Cr.Claim{occ, owner}:
              match r:
                case Rest{i, s, rs, ss, h}:
                  Rest{i, s, owner <> rs, occ <> ss, h}

def counted_spec(x: CS.Fin, failed: Bool, h: List<&2, Cr.Mark>) -> List<&2, Cr.Mark>:
  match x:
    case CS.Untouched{}:
      h
    case CS.Ran{st, n, k}:
      match failed:
        case True{}:
          Cr.MLoss{} <> h
        case False{}:
          Cr.MWin{} <> h
    case CS.Skipped{st, n, k}:
      h

def finished_spec(x: CS.Fin, failed: Bool, +p: Nat, r: Rest) -> Rest:
  match r:
    case Rest{i, s, rs, ss, h}:
      Rest{i, s, CronStep.drop_spec(p, rs), ss, counted_spec(x, failed, h)}

def owned_spec(+p: Nat, j: Cr.Job) -> Bool:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      CronTerms.owns_spec(cl, p)

def resumed_spec(x: CS.Again, r: Rest) -> Rest:
  match x:
    case CS.Resumed{st, n, k}:
      match r:
        case Rest{i, s, rs, ss, h}:
          Rest{i, s, rs, ss, Cr.MReset{} <> h}
    case CS.Ended{}:
      r
    case CS.NotRecurring{}:
      r

def edited_spec(x: CS.Edit, n: Nat, r: Rest) -> Rest:
  match x:
    case CS.Locked{}:
      r
    case CS.Edited{st, nx}:
      match r:
        case Rest{i, s, rs, ss, h}:
          Rest{i, Cr.Every{n}, rs, ss, h}

def starts_spec(j: Cr.Job) -> List<&2, Nat>:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      ss

def take_spec(e: Cr.Ev) -> Bool:
  match e:
    case Cr.Take{p}:
      True{}
    case _:
      False{}

def fired_by_spec(e: Cr.Ev, +x: Nat) -> Maybe<&2, Cr.Claim>:
  match e:
    case Cr.Take{p}:
      Some{Cr.Claim{x, p}}
    case _:
      None{}

def clears_spec(+p: Nat, +o: Nat, rs: List<&2, Nat>, dead: List<&2, Nat>) -> Bool:
  Bool.or(Bool.and(Nat.is_eq(o, p), Bool.not(CronTerms.has_spec(p, rs))), CronTerms.has_spec(o, dead))

def withdrawn_spec(b: Bool, st: Cr.Status, s: Cr.Sched, r: Rest) -> Rest:
  match b:
    case False{}:
      r
    case True{}:
      match st:
        case Cr.Active{}:
          match s:
            case Cr.Once{d}:
              match r:
                case Rest{i, s2, rs, ss, h}:
                  Rest{i, s2, rs, Nil{}, h}
            case Cr.Every{n}:
              r
        case Cr.Paused{}:
          r
        case Cr.Finished{}:
          r
        case Cr.Cancelled{}:
          r

def recovered_spec(+p: Nat, +dead: List<&2, Nat>, j: Cr.Job) -> Rest:
  match j:
    case Cr.Job{+i, +s, st, nx, k, cl, +rs, +ss, +h}:
      match cl:
        case None{}:
          Rest{i, s, rs, ss, h}
        case Some{x}:
          match x:
            case Cr.Claim{oc, o}:
              withdrawn_spec(clears_spec(p, o, rs, dead), st, s, Rest{i, s, rs, ss, h})

law cron_holds_keep_rest:
  for +p: Nat
  for +dead: List<&2, Nat>
  for +j: Cr.Job
  {rest_spec(Cr.cancel(j)) == rest_spec(j) : Rest} & {rest_spec(Cr.pause(j)) == rest_spec(j) : Rest} & {rest_spec(Cr.stop(j)) == rest_spec(j) : Rest} & {rest_spec(Cr.delete(j)) == rest_spec(j) : Rest} & {rest_spec(Cr.recover(p, dead, j)) == recovered_spec(p, dead, j) : Rest}

law cron_take_starts_claim:
  for +p: Nat
  for +c: Nat
  for +j: Cr.Job
  {rest_spec(Cr.take(p, c, j)) == started_spec(Cr.Job.claim(j), Cr.Job.claim(Cr.take(p, c, j)), rest_spec(j)) : Rest}

law cron_finish_idle:
  for +p: Nat
  for +c: Nat
  for +o: Cr.Out
  for +j: Cr.Job
  for idle: {Cr.has(p, Cron.runs_of(j)) == False{} : Bool}
  {Cr.finish(p, c, o, j) == j : Cr.Job}

law cron_finish_unowned:
  for +p: Nat
  for +c: Nat
  for +o: Cr.Out
  for +j: Cr.Job
  for run: {Cr.has(p, Cron.runs_of(j)) == True{} : Bool}
  for unowned: {owned_spec(p, j) == False{} : Bool}
  {Cr.finish(p, c, o, j) == Cr.unrun(p, j) : Cr.Job}

law cron_finish_counts_run:
  for +v: Nat
  for +p: Nat
  for +c: Nat
  for +o: Cr.Out
  for +x: Nat
  for +j: Cr.Job
  for run: {Cr.has(p, Cron.runs_of(j)) == True{} : Bool}
  for own: {Cr.Job.claim(j) == Some{Cr.Claim{x, p}} : Maybe<&2, Cr.Claim>}
  {rest_spec(Cr.finish(p, c, o, j)) == finished_spec(CronStore.finish_spec(1n+v, Cron.fact_of(j, 1n+v), Cron.ran_of(o), Cron.failed_of(o), Nat.mul(c, 1n+v)), Cron.failed_of(o), p, rest_spec(j)) : Rest}

law cron_resume_counts_reset:
  for +v: Nat
  for +c: Nat
  for +j: Cr.Job
  {rest_spec(Cr.resume(c, j)) == resumed_spec(CronStore.resume_spec(Cron.fact_of(j, 1n+v), Nat.mul(c, 1n+v)), rest_spec(j)) : Rest}

law cron_edit_reschedules:
  for +v: Nat
  for +c: Nat
  for +k: Nat
  for +j: Cr.Job
  {rest_spec(Cr.edit(c, k, j)) == edited_spec(CronStore.edit_spec(Cron.fact_of(j, 1n+v), Some{Nat.mul(Nat.add(c, 1n+k), 1n+v)}), k, rest_spec(j)) : Rest}

law cron_once_refires:
  for +p: Nat
  for +dead: List<&2, Nat>
  for +i: Nat
  for +d: Nat
  for +nx: Maybe<&2, Nat>
  for +k: Nat
  for +oc: Nat
  for +o: Nat
  for +rs: List<&2, Nat>
  for +ss: List<&2, Nat>
  for +h: List<&2, Cr.Mark>
  for cl: {clears_spec(p, o, rs, dead) == True{} : Bool}
  {Cr.recover(p, dead, Cr.Job{i, Cr.Once{d}, Cr.Active{}, nx, k, Some{Cr.Claim{oc, o}}, rs, ss, h}) == Cr.Job{i, Cr.Once{d}, Cr.Active{}, Some{oc}, k, None{}, rs, Nil{}, h} : Cr.Job}

law cron_fire_claims:
  for +e: Cr.Ev
  for +c: Nat
  for +dead: List<&2, Nat>
  for +j: Cr.Job
  for +x: Nat
  for st: {starts_spec(Cr.job(e, c, dead, j)) == x <> starts_spec(j) : List<&2, Nat>}
  ({take_spec(e) == True{} : Bool} & ({Cr.Job.claim(j) == None{} : Maybe<&2, Cr.Claim>} & {Cr.Job.claim(Cr.job(e, c, dead, j)) == fired_by_spec(e, x) : Maybe<&2, Cr.Claim>}))
