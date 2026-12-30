import Base
import ../bend/wait.bend as Wt
import ../bend/ffi_wait_race.bend as FWt
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def ww_sig_eq(a: Wt.Sig, b: Wt.Sig) -> Bool:
  match a b:
    case Wt.Arrive{} Wt.Arrive{}:
      True{}
    case Wt.Arrive{} Wt.Tick{}:
      False{}
    case Wt.Arrive{} Wt.Cancel{}:
      False{}
    case Wt.Tick{} Wt.Arrive{}:
      False{}
    case Wt.Tick{} Wt.Tick{}:
      True{}
    case Wt.Tick{} Wt.Cancel{}:
      False{}
    case Wt.Cancel{} Wt.Arrive{}:
      False{}
    case Wt.Cancel{} Wt.Tick{}:
      False{}
    case Wt.Cancel{} Wt.Cancel{}:
      True{}

def ww_has(+x: Wt.Sig, xs: List<&2, Wt.Sig>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case s <> rest:
      Bool.or(ww_sig_eq(x, s), ww_has(x, rest))

def ww_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def ww_count.add(b: Bool, +n: Nat) -> Nat:
  match b:
    case True{}:
      1n+n
    case False{}:
      n

def ww_count(+x: Wt.Sig, xs: List<&2, Wt.Sig>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case s <> rest:
      ww_count.add(ww_sig_eq(x, s), ww_count(x, rest))

def ww_passed(dl: Maybe<&2, Nat>, n: Nat) -> Bool:
  match dl:
    case None{}:
      False{}
    case Some{d}:
      Nat.is_le(d, n)

def ww_stops(+dl: Maybe<&2, Nat>, +xs: List<&2, Wt.Sig>) -> Bool:
  Bool.or(ww_has(Wt.Cancel{}, xs), ww_passed(dl, ww_count(Wt.Tick{}, xs)))

def ww_exits(+dl: Maybe<&2, Nat>, +xs: List<&2, Wt.Sig>) -> Bool:
  Bool.or(ww_has(Wt.Arrive{}, xs), ww_stops(dl, xs))

law wait_ends_once:
  for +dl: Maybe<&2, Nat>
  for +xs: List<&2, Wt.Sig>
  {List.length(&2, Wt.End, Wt.run(dl, xs)) == ww_bit(ww_exits(dl, xs)) : Nat}

law wait_end_is_final:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for stop: {ww_stops(dl, pre) == True{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, post)) == Wt.run(dl, pre) : List<&2, Wt.End>}

law wait_arrival_wins:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for calm: {ww_exits(dl, pre) == False{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, Wt.Arrive{} <> post)) == [Wt.Arrived{}] : List<&2, Wt.End>}

law wait_cancel_wins:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for calm: {ww_exits(dl, pre) == False{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, Wt.Cancel{} <> post)) == [Wt.Cancelled{}] : List<&2, Wt.End>}

law wait_deadline_wins:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for quiet: {Bool.or(ww_has(Wt.Arrive{}, pre), ww_has(Wt.Cancel{}, pre)) == False{} : Bool}
  for due: {ww_passed(dl, ww_count(Wt.Tick{}, pre)) == True{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, post)) == [Wt.Expired{}] : List<&2, Wt.End>}

def ww_order() -> List<&2, Wt.Sig>:
  [Wt.Arrive{}, Wt.Cancel{}, Wt.Tick{}]

def ww_ready(r: Wt.Polled, s: Wt.Sig) -> Bool:
  match r:
    case Wt.Polled{w, c, l}:
      match s:
        case Wt.Arrive{}:
          w
        case Wt.Cancel{}:
          c
        case Wt.Tick{}:
          l

def ww_keep(b: Bool, s: Wt.Sig, rest: List<&2, Wt.Sig>) -> List<&2, Wt.Sig>:
  match b:
    case True{}:
      s <> rest
    case False{}:
      rest

def ww_pick(+r: Wt.Polled, xs: List<&2, Wt.Sig>) -> List<&2, Wt.Sig>:
  match xs:
    case Nil{}:
      Nil{}
    case +s <> rest:
      ww_keep(ww_ready(r, s), s, ww_pick(r, rest))

def ww_sigs(+r: Wt.Polled) -> List<&2, Wt.Sig>:
  ww_pick(r, ww_order())

def ww_flat(ps: List<&2, Wt.Polled>) -> List<&2, Wt.Sig>:
  match ps:
    case Nil{}:
      Nil{}
    case p <> rest:
      List.append(&2, Wt.Sig, ww_sigs(p), ww_flat(rest))

def ww_spell(r: Wt.Polled) -> String:
  match r:
    case Wt.Polled{w, c, l}:
      Wr.put_bool(w, Wr.put_bool(c, Wr.put_bool(l, "")))

def ww_spell_dl(dl: Maybe<&2, Nat>) -> String:
  match dl:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{d}:
      Wr.put_nat(1n, Wr.put_nat(d, ""))

def ww_spell_end(e: Wt.End, rest: String) -> String:
  match e:
    case Wt.Arrived{}:
      Wr.put_nat(0n, rest)
    case Wt.Expired{}:
      Wr.put_nat(1n, rest)
    case Wt.Cancelled{}:
      Wr.put_nat(2n, rest)

def ww_spell_ends.items(es: List<&2, Wt.End>) -> String:
  match es:
    case Nil{}:
      ""
    case e <> rest:
      ww_spell_end(e, ww_spell_ends.items(rest))

def ww_spell_ends(+es: List<&2, Wt.End>) -> String:
  Wr.put_nat(List.length(&2, Wt.End, es), ww_spell_ends.items(es))

def ww_bad_poll() -> String:
  SCon{'E', SCon{' ', "wait: malformed poll"}}

def ww_bad_open() -> String:
  SCon{'E', SCon{' ', "wait: malformed open"}}

def ww_refused() -> String:
  SCon{'E', SCon{' ', "wait: the open was refused"}}

def ww_state(r: FWt.St & String) -> FWt.St:
  (s, x) = r
  s

def ww_reply(r: FWt.St & String) -> String:
  (s, x) = r
  x

def ww_feed(ps: List<&2, Wt.Polled>, st: FWt.St) -> FWt.St:
  match ps:
    case Nil{}:
      st
    case p <> rest:
      ww_feed(rest, ww_state(FWt.step(st, ww_spell(p))))

def ww_replies(ins: List<&2, String>, +st: FWt.St) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case +i <> rest:
      ww_reply(FWt.step(st, i)) <> ww_replies(rest, ww_state(FWt.step(st, i)))

def ww_copies(n: Nat, +e: String) -> List<&2, String>:
  match n:
    case 0n:
      Nil{}
    case 1n+k:
      e <> ww_copies(k, e)

def ww_opened(dl: Maybe<&2, Nat>) -> FWt.St:
  ww_state(FWt.open(ww_spell_dl(dl)))

def ww_new.go(done: List<&2, Wt.End>, later: List<&2, Wt.End>) -> List<&2, Wt.End>:
  match done:
    case Nil{}:
      later
    case e <> t:
      Nil{}

def ww_new(+dl: Maybe<&2, Nat>, +pre: List<&2, Wt.Polled>, p: Wt.Polled) -> List<&2, Wt.End>:
  ww_new.go(Wt.run(dl, ww_flat(pre)), Wt.run(dl, List.append(&2, Wt.Sig, ww_flat(pre), ww_sigs(p))))

def ww_tick_spec(left: Maybe<&2, Nat>) -> FWt.St & String:
  match left:
    case None{}:
      (FWt.Live{Wt.Open{None{}}}, ww_spell_ends(Nil{}))
    case Some{m}:
      match m:
        case 0n:
          (FWt.Live{Wt.Over{}}, ww_spell_ends([Wt.Expired{}]))
        case 1n+q:
          (FWt.Live{Wt.Open{Some{q}}}, ww_spell_ends(Nil{}))

def ww_poll_spec(w: Wt.W, r: Wt.Polled) -> FWt.St & String:
  match w:
    case Wt.Over{}:
      (FWt.Live{Wt.Over{}}, ww_spell_ends(Nil{}))
    case Wt.Open{left}:
      match r:
        case Wt.Polled{a, c, l}:
          match a:
            case True{}:
              (FWt.Live{Wt.Over{}}, ww_spell_ends([Wt.Arrived{}]))
            case False{}:
              match c:
                case True{}:
                  (FWt.Live{Wt.Over{}}, ww_spell_ends([Wt.Cancelled{}]))
                case False{}:
                  match l:
                    case True{}:
                      ww_tick_spec(left)
                    case False{}:
                      (FWt.Live{Wt.Open{left}}, ww_spell_ends(Nil{}))

law wait_entry_priority:
  for +w: Wt.W
  for +r: Wt.Polled
  {FWt.step(FWt.Live{w}, ww_spell(r)) == ww_poll_spec(w, r) : FWt.St & String}

def ww_race_dl(armed: Bool) -> Maybe<&2, Nat>:
  match armed:
    case True{}:
      Some{1n}
    case False{}:
      None{}

def ww_prio.late(l: Bool, armed: Bool) -> List<&2, Wt.End>:
  match l armed:
    case True{} True{}:
      [Wt.Expired{}]
    case True{} False{}:
      Nil{}
    case False{} armed:
      Nil{}

def ww_prio(armed: Bool, r: Wt.Polled) -> List<&2, Wt.End>:
  match r:
    case Wt.Polled{w, c, l}:
      match w c:
        case True{} c:
          [Wt.Arrived{}]
        case False{} True{}:
          [Wt.Cancelled{}]
        case False{} False{}:
          ww_prio.late(l, armed)

law wait_poll_refines:
  for +armed: Bool
  for +r: Wt.Polled
  {ww_reply(FWt.step(ww_opened(ww_race_dl(armed)), ww_spell(r))) == ww_spell_ends(ww_prio(armed, r)) : String}

law wait_step_is_model:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Polled>
  for +p: Wt.Polled
  for fits: {LawsBase.wire_mfits(dl) == True{} : Bool}
  {ww_reply(FWt.step(ww_feed(pre, ww_opened(dl)), ww_spell(p))) == ww_spell_ends(ww_new(dl, pre, p)) : String}

law wait_entry_once:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Polled>
  for +p: Wt.Polled
  for +mid: List<&2, Wt.Polled>
  for +q: Wt.Polled
  for fits: {LawsBase.wire_mfits(dl) == True{} : Bool}
  for ended: {String.eq(ww_reply(FWt.step(ww_feed(pre, ww_opened(dl)), ww_spell(p))), "0,") == False{} : Bool}
  {ww_reply(FWt.step(ww_feed(List.append(&2, Wt.Polled, pre, p <> mid), ww_opened(dl)), ww_spell(q))) == "0," : String}

law wait_entry_calm:
  for +w: Wt.W
  {FWt.step(FWt.Live{w}, ww_spell(Wt.Polled{False{}, False{}, False{}})) == (FWt.Live{w}, "0,") : FWt.St & String}

law wait_entry_reads_only_polls:
  for +w: Wt.W
  for +s: String
  for other: {LawsBase.wire_opens_err(ww_reply(FWt.step(FWt.Live{w}, s))) == False{} : Bool}
  exs r: Wt.Polled
  {s == ww_spell(r) : String}

law wait_entry_malformed_keeps:
  for +w: Wt.W
  for +s: String
  for bad: {LawsBase.wire_opens_err(ww_reply(FWt.step(FWt.Live{w}, s))) == True{} : Bool}
  {FWt.step(FWt.Live{w}, s) == (FWt.Live{w}, ww_bad_poll()) : FWt.St & String}

law wait_entry_open:
  for +dl: Maybe<&2, Nat>
  for fits: {LawsBase.wire_mfits(dl) == True{} : Bool}
  {ww_reply(FWt.open(ww_spell_dl(dl))) == ww_spell_ends(Wt.run(dl, Nil{})) : String}

law wait_entry_open_reads_only:
  for +s: String
  for other: {LawsBase.wire_opens_err(ww_reply(FWt.open(s))) == False{} : Bool}
  exs dl: Maybe<&2, Nat>
  {(s, LawsBase.wire_mfits(dl)) == (ww_spell_dl(dl), True{}) : String & Bool}

law wait_entry_open_refused:
  for +s: String
  for bad: {LawsBase.wire_opens_err(ww_reply(FWt.open(s))) == True{} : Bool}
  {FWt.open(s) == (FWt.Shut{}, ww_bad_open()) : FWt.St & String}

law wait_entry_refused_stays:
  for +s: String
  for +ins: List<&2, String>
  for bad: {LawsBase.wire_opens_err(ww_reply(FWt.open(s))) == True{} : Bool}
  {ww_replies(ins, ww_state(FWt.open(s))) == ww_copies(List.length(&2, String, ins), ww_refused()) : List<&2, String>}

law wait_entry_example:
  {[ww_reply(FWt.open("0,")), ww_reply(FWt.open("1,0,")), ww_reply(FWt.open("1,1,")), ww_reply(FWt.open("2,")), ww_reply(FWt.open("0,x"))] == ["0,", "1,1,", "0,", SCon{'E', SCon{' ', "wait: malformed open"}}, SCon{'E', SCon{' ', "wait: malformed open"}}] : List<&2, String>} & {[ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "TTT")), ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "FTT")), ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "FFT")), ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "FFF")), ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "TF")), ww_reply(FWt.step(ww_state(FWt.open("1,1,")), "TFFx")), ww_reply(FWt.step(ww_state(FWt.open("0,")), "FFT")), ww_reply(FWt.step(ww_state(FWt.step(ww_state(FWt.open("1,1,")), "FTF")), "TFF")), ww_reply(FWt.step(ww_state(FWt.open("2,")), "TFF"))] == ["1,0,", "1,2,", "1,1,", "0,", SCon{'E', SCon{' ', "wait: malformed poll"}}, SCon{'E', SCon{' ', "wait: malformed poll"}}, "0,", "0,", SCon{'E', SCon{' ', "wait: the open was refused"}}] : List<&2, String>}

def go_spec.at(w: Wt.W, e: Wt.End) -> List<&2, Wt.End>:
  match w:
    case Wt.Over{}:
      Nil{}
    case Wt.Open{left}:
      [e]

def go_spec(xs: List<&2, Wt.Sig>, w: Wt.W) -> List<&2, Wt.End>:
  match xs:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Wt.Arrive{}:
          go_spec.at(w, Wt.Arrived{})
        case Wt.Cancel{}:
          go_spec.at(w, Wt.Cancelled{})
        case Wt.Tick{}:
          match w:
            case Wt.Over{}:
              Nil{}
            case Wt.Open{left}:
              match left:
                case None{}:
                  go_spec(rest, Wt.Open{None{}})
                case Some{m}:
                  match m:
                    case 0n:
                      [Wt.Expired{}]
                    case 1n+q:
                      go_spec(rest, Wt.Open{Some{q}})

law wait_go_exact:
  for +xs: List<&2, Wt.Sig>
  for +w: Wt.W
  {Wt.go(xs, w) == go_spec(xs, w) : List<&2, Wt.End>}

def arrive_spec(xs: List<&2, Wt.Sig>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Wt.Arrive{}:
          True{}
        case Wt.Tick{}:
          arrive_spec(rest)
        case Wt.Cancel{}:
          arrive_spec(rest)

def cancel_spec(xs: List<&2, Wt.Sig>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case s <> rest:
      match s:
        case Wt.Arrive{}:
          cancel_spec(rest)
        case Wt.Tick{}:
          cancel_spec(rest)
        case Wt.Cancel{}:
          True{}

def once_spec(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def reached_spec(dl: Maybe<&2, Nat>, k: Nat) -> Bool:
  match dl:
    case None{}:
      False{}
    case Some{d}:
      Nat.is_le(d, k)

def ticks_spec(xs: List<&2, Wt.Sig>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case s <> rest:
      match s:
        case Wt.Arrive{}:
          ticks_spec(rest)
        case Wt.Tick{}:
          1n+ticks_spec(rest)
        case Wt.Cancel{}:
          ticks_spec(rest)

law wait_terms_exact:
  for +dl: Maybe<&2, Nat>
  for +xs: List<&2, Wt.Sig>
  for +k: Nat
  for +b: Bool
  {Wt.has_arrive(xs) == arrive_spec(xs) : Bool} & {Wt.has_cancel(xs) == cancel_spec(xs) : Bool} & {Wt.ticks(xs) == ticks_spec(xs) : Nat} & {Wt.reached(dl, k) == reached_spec(dl, k) : Bool} & {Wt.stops(dl, xs) == Bool.or(cancel_spec(xs), reached_spec(dl, ticks_spec(xs))) : Bool} & {Wt.exits(dl, xs) == Bool.or(arrive_spec(xs), Bool.or(cancel_spec(xs), reached_spec(dl, ticks_spec(xs)))) : Bool} & {Wt.once(b) == once_spec(b) : Nat}

law wait_ends_once_orig:
  for +dl: Maybe<&2, Nat>
  for +xs: List<&2, Wt.Sig>
  {List.length(&2, Wt.End, Wt.run(dl, xs)) == Wt.once(Wt.exits(dl, xs)) : Nat}

law wait_end_is_final_orig:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for stop: {Wt.stops(dl, pre) == True{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, post)) == Wt.run(dl, pre) : List<&2, Wt.End>}

law wait_arrival_wins_orig:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for calm: {Wt.exits(dl, pre) == False{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, Wt.Arrive{} <> post)) == [Wt.Arrived{}] : List<&2, Wt.End>}

law wait_cancel_wins_orig:
  for +dl: Maybe<&2, Nat>
  for +pre: List<&2, Wt.Sig>
  for +post: List<&2, Wt.Sig>
  for calm: {Wt.exits(dl, pre) == False{} : Bool}
  {Wt.run(dl, List.append(&2, Wt.Sig, pre, Wt.Cancel{} <> post)) == [Wt.Cancelled{}] : List<&2, Wt.End>}
