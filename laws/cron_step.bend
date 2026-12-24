import Base
import ../bend/cron.bend as Cr

def first_spec(sc: Cr.Sched, +c: Nat) -> Nat:
  match sc:
    case Cr.Once{d}:
      Nat.add(c, 1n+d)
    case Cr.Every{k}:
      Nat.add(c, 1n+k)

def new_job_spec(+n: Nat, +sc: Cr.Sched, +c: Nat) -> Cr.Job:
  Cr.Job{n, sc, Cr.Active{}, Some{first_spec(sc, c)}, 0n, None{}, Nil{}, Nil{}, Nil{}}

def healed_spec(bad: Maybe<&2, Nat>, aside: List<&2, Nat>) -> List<&2, Nat>:
  match bad:
    case None{}:
      aside
    case Some{t}:
      t <> aside

def keep_run_spec(gone: Bool, x: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match gone:
    case True{}:
      rest
    case False{}:
      x <> rest

def drop_spec(+p: Nat, xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case +x <> t:
      keep_run_spec(Nat.is_eq(x, p), x, drop_spec(p, t))

def unrun_spec(+p: Nat, j: Cr.Job) -> Cr.Job:
  match j:
    case Cr.Job{i, s, st, nx, k, cl, rs, ss, h}:
      Cr.Job{i, s, st, nx, k, cl, drop_spec(p, rs), ss, h}

def named_spec(b: Bool, a: Cr.Job, j: Cr.Job) -> Cr.Job:
  match b:
    case True{}:
      a
    case False{}:
      j

def job_spec(+e: Cr.Ev, +c: Nat, +dead: List<&2, Nat>, +j: Cr.Job) -> Cr.Job:
  match e:
    case Cr.Create{p, sc}:
      j
    case Cr.Take{p}:
      Cr.take(p, c, j)
    case Cr.Recover{p}:
      Cr.recover(p, dead, j)
    case Cr.Finish{p, i, o}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.finish(p, c, o, j), j)
    case Cr.Abort{p}:
      unrun_spec(p, j)
    case Cr.Die{p}:
      unrun_spec(p, j)
    case Cr.Cancel{p, i}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.cancel(j), j)
    case Cr.Resume{p, i}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.resume(c, j), j)
    case Cr.Tick{d}:
      j
    case Cr.RawJob{t}:
      j
    case Cr.RawClaim{t}:
      j
    case Cr.Corrupt{t}:
      j
    case Cr.Pause{p, i}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.pause(j), j)
    case Cr.Stop{p, i}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.stop(j), j)
    case Cr.Delete{p, i}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.delete(j), j)
    case Cr.Edit{p, i, k}:
      named_spec(Nat.is_eq(Cr.Job.id(j), i), Cr.edit(c, k, j), j)

def recs_spec(+e: Cr.Ev, +c: Nat, +dead: List<&2, Nat>, rs: List<&2, Cr.Rec>) -> List<&2, Cr.Rec>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match r:
        case Cr.Known{j}:
          Cr.Known{job_spec(e, c, dead, j)} <> recs_spec(e, c, dead, t)
        case Cr.Raw{x}:
          Cr.Raw{x} <> recs_spec(e, c, dead, t)

def live_spec(dead: Bool, after: Cr.S, before: Cr.S) -> Cr.S:
  match dead:
    case True{}:
      before
    case False{}:
      after

def readable_spec(bad: Maybe<&2, Nat>, after: Cr.S, before: Cr.S) -> Cr.S:
  match bad:
    case None{}:
      after
    case Some{t}:
      before

def step_spec(s: Cr.S, +e: Cr.Ev) -> Cr.S:
  match s:
    case Cr.S{+bad, +rs, +rd, +dead, +c, +n, +aside}:
      match e:
        case Cr.Create{+p, +sc}:
          live_spec(Cr.has(p, dead), Cr.S{None{}, List.append(&2, Cr.Rec, rs, [Cr.Known{new_job_spec(n, sc, c)}]), rd, dead, c, 1n+n, healed_spec(bad, aside)}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Take{+p}:
          live_spec(Cr.has(p, dead), Cr.S{None{}, recs_spec(e, c, dead, rs), rd, dead, c, n, healed_spec(bad, aside)}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Recover{+p}:
          live_spec(Cr.has(p, dead), Cr.S{None{}, recs_spec(e, c, dead, rs), rd, dead, c, n, healed_spec(bad, aside)}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Finish{+p, i, o}:
          live_spec(Cr.has(p, dead), Cr.S{None{}, recs_spec(e, c, dead, rs), rd, dead, c, n, healed_spec(bad, aside)}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Abort{+p}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Die{p}:
          Cr.S{bad, recs_spec(e, c, dead, rs), rd, p <> dead, c, n, aside}
        case Cr.Cancel{+p, i}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Resume{+p, i}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Tick{d}:
          Cr.S{bad, rs, rd, dead, Nat.add(c, d), n, aside}
        case Cr.RawJob{t}:
          readable_spec(bad, Cr.S{None{}, List.append(&2, Cr.Rec, rs, [Cr.Raw{t}]), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.RawClaim{t}:
          readable_spec(bad, Cr.S{None{}, rs, List.append(&2, Nat, rd, [t]), dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Corrupt{t}:
          Cr.S{Some{t}, Nil{}, Nil{}, dead, c, n, aside}
        case Cr.Pause{+p, i}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Stop{+p, i}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Delete{+p, i}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})
        case Cr.Edit{+p, i, k}:
          live_spec(Cr.has(p, dead), Cr.S{bad, recs_spec(e, c, dead, rs), rd, dead, c, n, aside}, Cr.S{bad, rs, rd, dead, c, n, aside})

law cron_step_exact:
  for +s: Cr.S
  for +e: Cr.Ev
  {Cr.step(s, e) == step_spec(s, e) : Cr.S}

law cron_step_example:
  {Cr.run([Cr.Create{0n, Cr.Every{0n}}, Cr.Tick{1n}, Cr.Take{0n}, Cr.Finish{0n, 0n, Cr.Loss{}}, Cr.Die{1n}, Cr.Create{1n, Cr.Once{0n}}, Cr.RawJob{7n}]) == Cr.S{None{}, [Cr.Known{Cr.Job{0n, Cr.Every{0n}, Cr.Active{}, Some{3n}, 1n, None{}, [], [1n], [Cr.MLoss{}]}}, Cr.Raw{7n}], [], [1n], 1n, 1n, []} : Cr.S} &
  {Cr.run([Cr.Create{0n, Cr.Once{2n}}, Cr.Corrupt{9n}, Cr.Create{0n, Cr.Once{2n}}]) == Cr.S{None{}, [Cr.Known{Cr.Job{1n, Cr.Once{2n}, Cr.Active{}, Some{3n}, 0n, None{}, [], [], []}}], [], [], 0n, 2n, [9n]} : Cr.S}

law cron_run_extends:
  for +evs: List<&2, Cr.Ev>
  for +e: Cr.Ev
  {Cr.run(Nil{}) == Cr.S{None{}, Nil{}, Nil{}, Nil{}, 0n, 0n, Nil{}} : Cr.S} & {Cr.run(List.append(&2, Cr.Ev, evs, [e])) == Cr.step(Cr.run(evs), e) : Cr.S}
