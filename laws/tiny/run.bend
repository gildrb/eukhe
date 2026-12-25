import Base
import ../../bend/ffi_tiny_run.bend as FTr
import ../../bend/tiny.bend as Tn
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def sp_w_probe(p: Tn.Probe, rest: String) -> String:
  match p:
    case Tn.Missing{}:
      Wr.put_nat(0n, rest)
    case Tn.Unreachable{}:
      Wr.put_nat(1n, rest)
    case Tn.Pong{t}:
      Wr.put_nat(2n, Wr.put_str(t, rest))
    case Tn.Odd{}:
      Wr.put_nat(3n, rest)
    case Tn.Garbled{}:
      Wr.put_nat(4n, rest)
    case Tn.Hung{}:
      Wr.put_nat(5n, rest)

def sp_w_heard(h: Tn.Heard) -> Nat:
  match h:
    case Tn.Bye{}:
      0n
    case Tn.Other{}:
      1n
    case Tn.Eof{}:
      2n
    case Tn.Dropped{}:
      3n

def sp_w_got(g: Tn.Got) -> Nat:
  match g:
    case Tn.Started{}:
      0n
    case Tn.Joined{}:
      1n
    case Tn.Replaced{}:
      2n

def sp_w_why(w: Tn.Why) -> Nat:
  match w:
    case Tn.WhyIo{}:
      0n
    case Tn.WhyProtocol{}:
      1n
    case Tn.WhyMistagged{}:
      2n
    case Tn.WhyVacant{}:
      3n
    case Tn.WhySpawn{}:
      4n

def sp_w_launch(l: Tn.Launch) -> Nat:
  match l:
    case Tn.Bound{}:
      0n
    case Tn.Adopted{}:
      1n

def sp_w_seen(s: Tn.Seen, rest: String) -> String:
  match s:
    case Tn.Pinged{p}:
      Wr.put_nat(0n, sp_w_probe(p, rest))
    case Tn.ShutHeard{h}:
      Wr.put_nat(1n, Wr.put_nat(sp_w_heard(h), rest))
    case Tn.Came{l}:
      Wr.put_nat(2n, Wr.put_nat(sp_w_launch(l), rest))
    case Tn.NoSpawn{}:
      Wr.put_nat(3n, rest)
    case Tn.Locked{}:
      Wr.put_nat(4n, rest)

def sp_w_open(o: FTr.Open, rest: String) -> String:
  match o:
    case FTr.ONeed{m}:
      Wr.put_nat(0n, Wr.put_str(m, rest))
    case FTr.OSeat{}:
      Wr.put_nat(1n, rest)

def sp_w_do(d: Tn.Do) -> String:
  match d:
    case Tn.DoPing{}:
      Wr.put_nat(0n, "")
    case Tn.DoShutdown{}:
      Wr.put_nat(1n, "")
    case Tn.DoLaunch{}:
      Wr.put_nat(2n, "")
    case Tn.DoUse{g}:
      Wr.put_nat(3n, Wr.put_nat(sp_w_got(g), ""))
    case Tn.DoFail{w}:
      Wr.put_nat(4n, Wr.put_nat(sp_w_why(w), ""))
    case Tn.DoLock{}:
      Wr.put_nat(5n, "")
    case Tn.DoAdopt{}:
      Wr.put_nat(6n, "")
    case Tn.DoTake{}:
      Wr.put_nat(7n, "")
    case Tn.DoFault{}:
      Wr.put_nat(8n, "")
    case Tn.DoNothing{}:
      Wr.put_nat(9n, "")

def sp_w_dos(ds: List<&2, Tn.Do>) -> List<&2, String>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> t:
      sp_w_do(d) <> sp_w_dos(t)

def sp_fit_probe(p: Tn.Probe) -> Bool:
  match p:
    case Tn.Missing{}:
      True{}
    case Tn.Unreachable{}:
      True{}
    case Tn.Pong{t}:
      LawsBase.wire_fits(String.length(t))
    case Tn.Odd{}:
      True{}
    case Tn.Garbled{}:
      True{}
    case Tn.Hung{}:
      True{}

def sp_fit_seen(s: Tn.Seen) -> Bool:
  match s:
    case Tn.Pinged{p}:
      sp_fit_probe(p)
    case Tn.ShutHeard{h}:
      True{}
    case Tn.Came{l}:
      True{}
    case Tn.NoSpawn{}:
      True{}
    case Tn.Locked{}:
      True{}

def sp_all_fit(ss: List<&2, Tn.Seen>) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case s <> t:
      Bool.and(sp_fit_seen(s), sp_all_fit(t))

def sp_fit_open(o: FTr.Open) -> Bool:
  match o:
    case FTr.ONeed{m}:
      LawsBase.wire_fits(String.length(m))
    case FTr.OSeat{}:
      True{}

def sp_open(o: FTr.Open) -> Tn.Run & Tn.Do:
  match o:
    case FTr.ONeed{m}:
      (Tn.Run{m, Tn.Probing{}}, Tn.DoPing{})
    case FTr.OSeat{}:
      (Tn.Run{"", Tn.Locking{}}, Tn.DoLock{})

def sp_reply(r: Tn.Run & Tn.Do) -> FTr.St & String:
  (x, d) = r
  (FTr.Live{x}, sp_w_do(d))

def tr_snd(r: FTr.St & String) -> String:
  (st, out) = r
  out

def tr_replies(ss: List<&2, Tn.Seen>, r: Tn.Run & Tn.Do) -> List<&2, Tn.Do>:
  match ss:
    case Nil{}:
      (x, d) = r
      [d]
    case s <> t:
      (x, d) = r
      d <> tr_replies(t, Tn.step_run(x, s))

def tr_feed(ss: List<&2, Tn.Seen>, r: FTr.St & String) -> List<&2, String>:
  match ss:
    case Nil{}:
      (st, out) = r
      [out]
    case s <> t:
      (st, out) = r
      out <> tr_feed(t, FTr.step(st, sp_w_seen(s, "")))

def tr_raw(ins: List<&2, String>, r: FTr.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      (st, out) = r
      [out]
    case i <> t:
      (st, out) = r
      out <> tr_raw(t, FTr.step(st, i))

def tr_each(ins: List<&2, String>, +x: String) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case i <> t:
      x <> tr_each(t, x)

def tr_used(ds: List<&2, Tn.Do>) -> List<&2, Tn.Got>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> t:
      match d:
        case Tn.DoUse{g}:
          g <> tr_used(t)
        case Tn.DoPing{}:
          tr_used(t)
        case Tn.DoShutdown{}:
          tr_used(t)
        case Tn.DoLaunch{}:
          tr_used(t)
        case Tn.DoFail{w}:
          tr_used(t)
        case Tn.DoLock{}:
          tr_used(t)
        case Tn.DoAdopt{}:
          tr_used(t)
        case Tn.DoTake{}:
          tr_used(t)
        case Tn.DoFault{}:
          tr_used(t)
        case Tn.DoNothing{}:
          tr_used(t)

def tr_pong(+m: String, want: Bool, s: Tn.Seen) -> Bool:
  match s:
    case Tn.Pinged{p}:
      match p:
        case Tn.Pong{t}:
          Bool.not(Bool.xor(LawsBase.text_same(t, m), want))
        case Tn.Missing{}:
          False{}
        case Tn.Unreachable{}:
          False{}
        case Tn.Odd{}:
          False{}
        case Tn.Garbled{}:
          False{}
        case Tn.Hung{}:
          False{}
    case Tn.ShutHeard{h}:
      False{}
    case Tn.Came{l}:
      False{}
    case Tn.NoSpawn{}:
      False{}
    case Tn.Locked{}:
      False{}

def tr_vacant(s: Tn.Seen) -> Bool:
  match s:
    case Tn.Pinged{p}:
      match p:
        case Tn.Missing{}:
          True{}
        case Tn.Hung{}:
          True{}
        case Tn.Pong{t}:
          False{}
        case Tn.Unreachable{}:
          False{}
        case Tn.Odd{}:
          False{}
        case Tn.Garbled{}:
          False{}
    case Tn.ShutHeard{h}:
      match h:
        case Tn.Bye{}:
          True{}
        case Tn.Eof{}:
          True{}
        case Tn.Other{}:
          False{}
        case Tn.Dropped{}:
          False{}
    case Tn.Came{l}:
      False{}
    case Tn.NoSpawn{}:
      False{}
    case Tn.Locked{}:
      False{}

def tr_allowed(+m: String, +s: Tn.Seen, d: Tn.Do) -> Bool:
  match d:
    case Tn.DoUse{g}:
      tr_pong(m, True{}, s)
    case Tn.DoShutdown{}:
      tr_pong(m, False{}, s)
    case Tn.DoLaunch{}:
      tr_vacant(s)
    case Tn.DoPing{}:
      True{}
    case Tn.DoFail{w}:
      True{}
    case Tn.DoLock{}:
      True{}
    case Tn.DoAdopt{}:
      True{}
    case Tn.DoTake{}:
      True{}
    case Tn.DoFault{}:
      True{}
    case Tn.DoNothing{}:
      True{}

def tr_mine(x: Tn.Run) -> String:
  match x:
    case Tn.Run{m, ph}:
      m

def tr_run(r: Tn.Run & Tn.Do) -> Tn.Run:
  (x, d) = r
  x

def tr_do(r: Tn.Run & Tn.Do) -> Tn.Do:
  (x, d) = r
  d

def tr_safe(ss: List<&2, Tn.Seen>, +x: Tn.Run) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case +s <> t:
      Bool.and(tr_allowed(tr_mine(x), s, tr_do(Tn.step_run(x, s))), tr_safe(t, tr_run(Tn.step_run(x, s))))

def tr_is(d: Tn.Do, k: Nat) -> Nat:
  match d:
    case Tn.DoLaunch{}:
      match k:
        case 0n:
          1n
        case 1n+j:
          0n
    case Tn.DoShutdown{}:
      match k:
        case 0n:
          0n
        case 1n+j:
          match j:
            case 0n:
              1n
            case 1n+i:
              0n
    case Tn.DoPing{}:
      match k:
        case 0n:
          0n
        case 1n+j:
          match j:
            case 0n:
              0n
            case 1n+i:
              1n
    case Tn.DoUse{g}:
      0n
    case Tn.DoFail{w}:
      0n
    case Tn.DoLock{}:
      0n
    case Tn.DoAdopt{}:
      0n
    case Tn.DoTake{}:
      0n
    case Tn.DoFault{}:
      0n
    case Tn.DoNothing{}:
      0n

def tr_count(+k: Nat, ss: List<&2, Tn.Seen>, +x: Tn.Run) -> Nat:
  match ss:
    case Nil{}:
      0n
    case +s <> t:
      Nat.add(tr_is(tr_do(Tn.step_run(x, s)), k), tr_count(k, t, tr_run(Tn.step_run(x, s))))

def tr_ends(d: Tn.Do) -> Bool:
  match d:
    case Tn.DoUse{g}:
      True{}
    case Tn.DoFail{w}:
      True{}
    case Tn.DoAdopt{}:
      True{}
    case Tn.DoTake{}:
      True{}
    case Tn.DoFault{}:
      True{}
    case Tn.DoPing{}:
      False{}
    case Tn.DoShutdown{}:
      False{}
    case Tn.DoLaunch{}:
      False{}
    case Tn.DoLock{}:
      False{}
    case Tn.DoNothing{}:
      False{}

def tr_nothing(d: Tn.Do) -> Bool:
  match d:
    case Tn.DoNothing{}:
      True{}
    case Tn.DoPing{}:
      False{}
    case Tn.DoShutdown{}:
      False{}
    case Tn.DoLaunch{}:
      False{}
    case Tn.DoUse{g}:
      False{}
    case Tn.DoFail{w}:
      False{}
    case Tn.DoLock{}:
      False{}
    case Tn.DoAdopt{}:
      False{}
    case Tn.DoTake{}:
      False{}
    case Tn.DoFault{}:
      False{}

def tr_once.at(ended: Bool, +d: Tn.Do) -> Bool:
  match ended:
    case True{}:
      tr_nothing(d)
    case False{}:
      True{}

def tr_once(ss: List<&2, Tn.Seen>, +x: Tn.Run, +ended: Bool) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case +s <> t:
      Bool.and(tr_once.at(ended, tr_do(Tn.step_run(x, s))), tr_once(t, tr_run(Tn.step_run(x, s)), Bool.or(ended, tr_ends(tr_do(Tn.step_run(x, s))))))

def tr_is_lock(s: Tn.Seen) -> Bool:
  match s:
    case Tn.Locked{}:
      True{}
    case Tn.Pinged{p}:
      False{}
    case Tn.ShutHeard{h}:
      False{}
    case Tn.Came{l}:
      False{}
    case Tn.NoSpawn{}:
      False{}

def tr_is_ping(s: Tn.Seen) -> Bool:
  match s:
    case Tn.Pinged{p}:
      True{}
    case Tn.Locked{}:
      False{}
    case Tn.ShutHeard{h}:
      False{}
    case Tn.Came{l}:
      False{}
    case Tn.NoSpawn{}:
      False{}

def tr_seat_ok(held: Bool, +s: Tn.Seen, d: Tn.Do) -> Bool:
  match d:
    case Tn.DoPing{}:
      tr_is_lock(s)
    case Tn.DoAdopt{}:
      Bool.and(held, tr_is_ping(s))
    case Tn.DoTake{}:
      Bool.and(held, tr_is_ping(s))
    case Tn.DoFault{}:
      Bool.and(held, tr_is_ping(s))
    case Tn.DoNothing{}:
      True{}
    case Tn.DoShutdown{}:
      False{}
    case Tn.DoLaunch{}:
      False{}
    case Tn.DoUse{g}:
      False{}
    case Tn.DoFail{w}:
      False{}
    case Tn.DoLock{}:
      False{}

def tr_seat(ss: List<&2, Tn.Seen>, +x: Tn.Run, +held: Bool) -> Bool:
  match ss:
    case Nil{}:
      True{}
    case +s <> t:
      Bool.and(tr_seat_ok(held, s, tr_do(Tn.step_run(x, s))), tr_seat(t, tr_run(Tn.step_run(x, s)), Bool.or(held, tr_is_lock(s))))

def tr_is_heard(s: Tn.Seen) -> Bool:
  match s:
    case Tn.ShutHeard{h}:
      True{}
    case Tn.Pinged{p}:
      False{}
    case Tn.Came{l}:
      False{}
    case Tn.NoSpawn{}:
      False{}
    case Tn.Locked{}:
      False{}

def tr_is_launched(s: Tn.Seen) -> Bool:
  match s:
    case Tn.Came{l}:
      True{}
    case Tn.NoSpawn{}:
      True{}
    case Tn.Pinged{p}:
      False{}
    case Tn.ShutHeard{h}:
      False{}
    case Tn.Locked{}:
      False{}

def tr_awaits(ph: Tn.Phase, +s: Tn.Seen) -> Bool:
  match ph:
    case Tn.Probing{}:
      tr_is_ping(s)
    case Tn.Shutting{}:
      tr_is_heard(s)
    case Tn.Launching{f}:
      tr_is_launched(s)
    case Tn.Checking{g}:
      tr_is_ping(s)
    case Tn.Locking{}:
      tr_is_lock(s)
    case Tn.Seating{}:
      tr_is_ping(s)
    case Tn.Over{}:
      False{}

law tiny_run_waits:
  for +m: String
  for +ph: Tn.Phase
  for +s: Tn.Seen
  for idle: {tr_awaits(ph, s) == False{} : Bool}
  {Tn.step_run(Tn.Run{m, ph}, s) == (Tn.Run{m, ph}, Tn.DoNothing{}) : Tn.Run & Tn.Do}

law tiny_run_safe:
  for +x: Tn.Run
  for +ss: List<&2, Tn.Seen>
  {tr_safe(ss, x) == True{} : Bool}

law tiny_run_at_most_once:
  for +x: Tn.Run
  for +ss: List<&2, Tn.Seen>
  {[Nat.is_le(tr_count(0n, ss, x), 1n), Nat.is_le(tr_count(1n, ss, x), 1n), Nat.is_le(tr_count(2n, ss, x), 1n)] == [True{}, True{}, True{}] : List<&2, Bool>}

law tiny_run_ends_once:
  for +x: Tn.Run
  for +ss: List<&2, Tn.Seen>
  {tr_once(ss, x, False{}) == True{} : Bool}

law tiny_seat_under_lock:
  for +ss: List<&2, Tn.Seen>
  {tr_seat(ss, Tn.Run{"", Tn.Locking{}}, False{}) == True{} : Bool}

law tiny_run_is_model:
  for +o: Nat
  for +t: Nat
  for +q: Nat
  for +m: Nat
  for +a: String
  for +b: String
  for named: {LawsBase.text_same(a, b) == Nat.is_eq(t, m) : Bool}
  {tr_used(tr_replies([Tn.Pinged{Tn.Pong{a}}, Tn.ShutHeard{Tn.Bye{}}, Tn.Came{Tn.Bound{}}, Tn.Pinged{Tn.Pong{b}}], Tn.need(b))) == Tn.got(Tn.Worker{o, t}, Tn.Need{q, m}) : List<&2, Tn.Got>} & {tr_used(tr_replies([Tn.Pinged{Tn.Missing{}}, Tn.Came{Tn.Bound{}}, Tn.Pinged{Tn.Pong{b}}], Tn.need(b))) == Tn.got(Tn.NoWorker{}, Tn.Need{q, m}) : List<&2, Tn.Got>}

law tiny_run_example:
  {[tr_replies([Tn.Pinged{Tn.Pong{"b"}}, Tn.ShutHeard{Tn.Eof{}}, Tn.Came{Tn.Bound{}}, Tn.Pinged{Tn.Pong{"a"}}, Tn.Locked{}], Tn.need("a")), tr_replies([Tn.Pinged{Tn.Hung{}}, Tn.Came{Tn.Adopted{}}, Tn.Pinged{Tn.Pong{"b"}}], Tn.need("a")), tr_replies([Tn.Pinged{Tn.Missing{}}, Tn.NoSpawn{}, Tn.Came{Tn.Bound{}}], Tn.need("a")), tr_replies([Tn.Pinged{Tn.Missing{}}, Tn.Locked{}, Tn.Pinged{Tn.Missing{}}], Tn.seat())] == [[Tn.DoPing{}, Tn.DoShutdown{}, Tn.DoLaunch{}, Tn.DoPing{}, Tn.DoUse{Tn.Replaced{}}, Tn.DoNothing{}], [Tn.DoPing{}, Tn.DoLaunch{}, Tn.DoPing{}, Tn.DoFail{Tn.WhyMistagged{}}], [Tn.DoPing{}, Tn.DoLaunch{}, Tn.DoFail{Tn.WhySpawn{}}, Tn.DoNothing{}], [Tn.DoLock{}, Tn.DoNothing{}, Tn.DoPing{}, Tn.DoTake{}]] : List<&2, List<&2, Tn.Do>>}

law tiny_run_entry_open:
  for +o: FTr.Open
  for h: {sp_fit_open(o) == True{} : Bool}
  {FTr.open(sp_w_open(o, "")) == sp_reply(sp_open(o)) : FTr.St & String}

law tiny_run_entry_open_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(tr_snd(FTr.open(s))) == False{} : Bool}
  exs o: FTr.Open
  {s == sp_w_open(o, "") : String} & {sp_fit_open(o) == True{} : Bool}

law tiny_run_entry_open_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(tr_snd(FTr.open(s))) == True{} : Bool}
  {FTr.open(s) == (FTr.Refused{}, Wr.err("tiny_run: malformed open")) : FTr.St & String}

law tiny_run_entry_refused_stays:
  for +s: String
  for bad: {LawsBase.wire_opens_err(tr_snd(FTr.open(s))) == True{} : Bool}
  for +ins: List<&2, String>
  {tr_raw(ins, FTr.open(s)) == Wr.err("tiny_run: malformed open") <> tr_each(ins, Wr.err("tiny_run: the open was refused")) : List<&2, String>}

law tiny_run_entry_answers:
  for +x: Tn.Run
  for +e: Tn.Seen
  for h: {sp_fit_seen(e) == True{} : Bool}
  {FTr.step(FTr.Live{x}, sp_w_seen(e, "")) == sp_reply(Tn.step_run(x, e)) : FTr.St & String}

law tiny_run_entry_exact:
  for +x: Tn.Run
  for +s: String
  for ok: {LawsBase.wire_opens_err(tr_snd(FTr.step(FTr.Live{x}, s))) == False{} : Bool}
  exs e: Tn.Seen
  {s == sp_w_seen(e, "") : String} & {sp_fit_seen(e) == True{} : Bool}

law tiny_run_entry_refuses:
  for +x: Tn.Run
  for +s: String
  for bad: {LawsBase.wire_opens_err(tr_snd(FTr.step(FTr.Live{x}, s))) == True{} : Bool}
  {FTr.step(FTr.Live{x}, s) == (FTr.Live{x}, Wr.err("tiny_run: malformed event")) : FTr.St & String}

law tiny_run_entry_history:
  for +o: FTr.Open
  for +ss: List<&2, Tn.Seen>
  for fo: {sp_fit_open(o) == True{} : Bool}
  for fs: {sp_all_fit(ss) == True{} : Bool}
  {tr_feed(ss, FTr.open(sp_w_open(o, ""))) == sp_w_dos(tr_replies(ss, sp_open(o))) : List<&2, String>}

law tiny_run_entry_example:
  {[tr_raw(["0,2,1,b", "1,0,", "2,0,", "0,2,1,a", "7,", "0,0,x"], FTr.open("0,1,a")), tr_raw(["4,", "0,0,"], FTr.open("1,")), tr_raw(["4,"], FTr.open("2,"))] == [["0,", "1,", "2,", "0,", "3,2,", Wr.err("tiny_run: malformed event"), Wr.err("tiny_run: malformed event")], ["5,", "0,", "7,"], [Wr.err("tiny_run: malformed open"), Wr.err("tiny_run: the open was refused")]] : List<&2, List<&2, String>>}

law tiny_run_fits_example:
  {[sp_fit_open(FTr.ONeed{"a"}), sp_fit_open(FTr.OSeat{}), sp_all_fit([Tn.Pinged{Tn.Pong{"ab"}}, Tn.ShutHeard{Tn.Bye{}}, Tn.Came{Tn.Adopted{}}, Tn.NoSpawn{}, Tn.Locked{}])] == [True{}, True{}, True{}] : List<&2, Bool>}
