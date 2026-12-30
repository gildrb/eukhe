import Base
import ../bend/cron.bend as Cr
import ../bend/cron_store.bend as CS
import ../bend/ffi_cron.bend as FC
import ./cron.bend as Cron
import ./cron_store.bend as CronStore

def edit_view(x: CS.Edit, j: Cr.Job, +u: Nat) -> Cron.View():
  match x:
    case CS.Locked{}:
      Cron.view(j, u)
    case CS.Edited{st2, m}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          (st2, (CronStore.next_of_spec(m), (k, Cron.scale_claim(cl, u))))

type JV is Data:
  JV{st: Cr.Status, n: CS.Next, k: Nat, cl: Maybe<&2, Cr.Claim>}

def made_jv(x: CS.Made) -> JV:
  match x:
    case CS.Made{st, n, k}:
      JV{st, CS.NAt{n}, k, None{}}

def last_job.pick(m: Maybe<&2, Cr.Job>, j: Cr.Job) -> Maybe<&2, Cr.Job>:
  match m:
    case None{}:
      Some{j}
    case Some{x}:
      Some{x}

def last_job(rs: List<&2, Cr.Rec>) -> Maybe<&2, Cr.Job>:
  match rs:
    case Nil{}:
      None{}
    case r <> t:
      match r:
        case Cr.Raw{x}:
          last_job(t)
        case Cr.Known{j}:
          last_job.pick(last_job(t), j)

def last_jv(m: Maybe<&2, Cr.Job>, +u: Nat) -> Maybe<&2, JV>:
  match m:
    case None{}:
      None{}
    case Some{j}:
      match j:
        case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
          Some{JV{st, CronStore.next_of_spec(Cron.scale_opt(nx, u)), k, Cron.scale_claim(cl, u)}}

def clock_of(s: Cr.S) -> Nat:
  match s:
    case Cr.S{b, rs, rd, dead, c, n, a}:
      c

law cron_pause_refines:
  for +v: Nat
  for +j: Cr.Job
  {Cron.cut_view(CronStore.halt_spec(Cron.fact_of(j, 1n+v), CS.HPause{}), j, 1n+v) == Cron.view(Cr.pause(j), 1n+v) : Cron.View()}

law cron_stop_refines:
  for +v: Nat
  for +j: Cr.Job
  {Cron.cut_view(CronStore.halt_spec(Cron.fact_of(j, 1n+v), CS.HStop{}), j, 1n+v) == Cron.view(Cr.stop(j), 1n+v) : Cron.View()}

law cron_delete_refines:
  for +v: Nat
  for +j: Cr.Job
  {Cron.cut_view(CronStore.halt_spec(Cron.fact_of(j, 1n+v), CS.HDelete{}), j, 1n+v) == Cron.view(Cr.delete(j), 1n+v) : Cron.View()}

law cron_edit_refines:
  for +v: Nat
  for +c: Nat
  for +k: Nat
  for +j: Cr.Job
  {edit_view(CronStore.edit_spec(Cron.fact_of(j, 1n+v), Some{Nat.mul(Nat.add(c, 1n+k), 1n+v)}), j, 1n+v) == Cron.view(Cr.edit(c, k, j), 1n+v) : Cron.View()}

law cron_make_refines:
  for +v: Nat
  for +s: Cr.S
  for +p: Nat
  for +sc: Cr.Sched
  for alive: {Cr.has(p, Cr.S.dead(s)) == False{} : Bool}
  {Some{made_jv(CronStore.make_spec(Nat.mul(Cr.first(sc, clock_of(s)), 1n+v)))} == last_jv(last_job(Cr.S.recs(Cr.step(s, Cr.Create{p, sc}))), 1n+v) : Maybe<&2, JV>}

law cron_entry_user_example:
  {FC.ffi("6,0,1,6,1,10,0,0,") == "1,1,0," : String} &
  {FC.ffi("6,2,1,6,1,10,0,1,") == "0," : String} &
  {FC.ffi("6,3,1,6,1,10,0,2,") == "1,3,0," : String} &
  {FC.ffi("7,1,1,6,1,10,0,1,99,") == "1,1,0," : String} &
  {FC.ffi("7,2,0,0,0,1,9,") == "0," : String} &
  {FC.ffi("8,99,") == "0,99,0," : String} &
  {FC.ffi("9,T") == "T" : String} &
  {FC.ffi("9,F") == "F" : String}
