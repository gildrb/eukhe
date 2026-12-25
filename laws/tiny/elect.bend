import Base
import ../../bend/tiny.bend as Tn
import ../base.bend as LawsBase

def sp_need(a: Tn.Act) -> List<&2, Tn.Got>:
  match a:
    case Tn.Join{}:
      [Tn.Joined{}]
    case Tn.Replace{}:
      [Tn.Replaced{}]
    case Tn.Start{}:
      [Tn.Started{}]
    case Tn.Broken{}:
      Nil{}

law tiny_run_own_tag_used:
  for +m: String
  for +g: Tn.Got
  {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Pong{m}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoUse{Tn.Joined{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Pong{m}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoUse{g}) : Tn.Run & Tn.Do}

law tiny_run_other_tag_replaced:
  for +m: String
  for +t: String
  for +g: Tn.Got
  for ne: {t != m : String}
  {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Pong{t}}) == (Tn.Run{m, Tn.Shutting{}}, Tn.DoShutdown{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Pong{t}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyMistagged{}}) : Tn.Run & Tn.Do}

law tiny_run_no_worker:
  for +m: String
  for +g: Tn.Got
  {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Missing{}}) == (Tn.Run{m, Tn.Launching{Tn.First{}}}, Tn.DoLaunch{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Hung{}}) == (Tn.Run{m, Tn.Launching{Tn.First{}}}, Tn.DoLaunch{}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Missing{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyVacant{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Hung{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyVacant{}}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Missing{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoTake{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Hung{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoTake{}) : Tn.Run & Tn.Do}

law tiny_run_socket_fails:
  for +m: String
  for +g: Tn.Got
  {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Unreachable{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Odd{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Probing{}}, Tn.Pinged{Tn.Garbled{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Unreachable{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Odd{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Checking{g}}, Tn.Pinged{Tn.Garbled{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Unreachable{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFault{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Odd{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFault{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Garbled{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFault{}) : Tn.Run & Tn.Do}

law tiny_seat_adopts_live:
  for +m: String
  for +t: String
  {Tn.step_run(Tn.Run{m, Tn.Locking{}}, Tn.Locked{}) == (Tn.Run{m, Tn.Seating{}}, Tn.DoPing{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Seating{}}, Tn.Pinged{Tn.Pong{t}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoAdopt{}) : Tn.Run & Tn.Do}

law tiny_run_shutdown_answered:
  for +m: String
  {Tn.step_run(Tn.Run{m, Tn.Shutting{}}, Tn.ShutHeard{Tn.Bye{}}) == (Tn.Run{m, Tn.Launching{Tn.Again{}}}, Tn.DoLaunch{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Shutting{}}, Tn.ShutHeard{Tn.Eof{}}) == (Tn.Run{m, Tn.Launching{Tn.Again{}}}, Tn.DoLaunch{}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Shutting{}}, Tn.ShutHeard{Tn.Other{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyProtocol{}}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Shutting{}}, Tn.ShutHeard{Tn.Dropped{}}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhyIo{}}) : Tn.Run & Tn.Do}

law tiny_run_launch_ended:
  for +m: String
  for +f: Tn.Fresh
  {Tn.step_run(Tn.Run{m, Tn.Launching{Tn.First{}}}, Tn.Came{Tn.Bound{}}) == (Tn.Run{m, Tn.Checking{Tn.Started{}}}, Tn.DoPing{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Launching{Tn.Again{}}}, Tn.Came{Tn.Bound{}}) == (Tn.Run{m, Tn.Checking{Tn.Replaced{}}}, Tn.DoPing{}) : Tn.Run & Tn.Do} &
  {Tn.step_run(Tn.Run{m, Tn.Launching{f}}, Tn.Came{Tn.Adopted{}}) == (Tn.Run{m, Tn.Checking{Tn.Joined{}}}, Tn.DoPing{}) : Tn.Run & Tn.Do} & {Tn.step_run(Tn.Run{m, Tn.Launching{f}}, Tn.NoSpawn{}) == (Tn.Run{m, Tn.Over{}}, Tn.DoFail{Tn.WhySpawn{}}) : Tn.Run & Tn.Do}

law tiny_elect_is_worker_model:
  for +o: Nat
  for +t: Nat
  for +q: Nat
  for +m: Nat
  for +a: String
  for +b: String
  for named: {LawsBase.text_same(a, b) == Nat.is_eq(t, m) : Bool}
  {sp_need(Tn.elect(Tn.Pong{a}, b)) == Tn.got(Tn.Worker{o, t}, Tn.Need{q, m}) : List<&2, Tn.Got>} & {sp_need(Tn.elect(Tn.Missing{}, b)) == Tn.got(Tn.NoWorker{}, Tn.Need{q, m}) : List<&2, Tn.Got>}
