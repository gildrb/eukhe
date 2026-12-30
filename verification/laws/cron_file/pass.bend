import Base
import ../../bend/cron.bend as Cr
import ../../bend/cron_store.bend as CS
import ../../bend/cron_file.bend as CF
import ../cron_store.bend as CronStore

def names_spec(+k: Nat, m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      Nat.is_eq(k, x)

def claimed_spec(+k: Nat, cs: List<&2, Maybe<&2, Nat>>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case m <> t:
      Bool.or(names_spec(k, m), claimed_spec(k, t))

def take_all_spec(js: List<&2, CF.Slot>, +cs: List<&2, Maybe<&2, Nat>>, +due: Nat, +now: Nat) -> List<&2, CS.Took>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      match j:
        case CF.Slot{+key, f}:
          CronStore.take_spec(f, claimed_spec(key, cs), due, now) <> take_all_spec(t, cs, due, now)

def keep_spec(c: CF.Hold) -> Bool:
  match c:
    case CF.Held{m, w}:
      Bool.not(CronStore.clear_spec(w))
    case CF.Unheld{}:
      True{}

def keeps_spec(cs: List<&2, CF.Hold>) -> List<&2, Bool>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      keep_spec(c) <> keeps_spec(t)

def cleared_spec.one(+k: Nat, c: CF.Hold) -> Bool:
  match c:
    case CF.Held{m, w}:
      Bool.and(CronStore.clear_spec(w), names_spec(k, m))
    case CF.Unheld{}:
      False{}

def cleared_spec(+k: Nat, cs: List<&2, CF.Hold>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> t:
      Bool.or(cleared_spec.one(k, c), cleared_spec(k, t))

def recover_js_spec(js: List<&2, CF.Slot>, +cs: List<&2, CF.Hold>) -> List<&2, CS.Back>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      match j:
        case CF.Slot{+key, f}:
          CronStore.recover_spec(f, cleared_spec(key, cs)) <> recover_js_spec(t, cs)

def recover_all_spec(js: List<&2, CF.Slot>, +cs: List<&2, CF.Hold>) -> CF.Swept:
  CF.Swept{keeps_spec(cs), recover_js_spec(js, cs)}

def stays_spec(cs: List<&2, CF.Pin>) -> List<&2, Bool>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      True{} <> stays_spec(t)

def drops_spec.pin(h: Bool, t: List<&2, CF.Pin>, rest: List<&2, Bool>) -> List<&2, Bool>:
  match h:
    case True{}:
      False{} <> stays_spec(t)
    case False{}:
      True{} <> rest

def drops_spec(cs: List<&2, CF.Pin>) -> List<&2, Bool>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> +t:
      match c:
        case CF.Pinned{m, +h}:
          drops_spec.pin(h, t, drops_spec(t))
        case CF.Unpinned{}:
          True{} <> drops_spec(t)

def hit_spec.pin(h: Bool, m: Maybe<&2, Nat>, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match h:
    case True{}:
      m
    case False{}:
      rest

def hit_spec(cs: List<&2, CF.Pin>) -> Maybe<&2, Nat>:
  match cs:
    case Nil{}:
      None{}
    case c <> t:
      match c:
        case CF.Pinned{m, h}:
          hit_spec.pin(h, m, hit_spec(t))
        case CF.Unpinned{}:
          hit_spec(t)

def untouched_spec(js: List<&2, CF.Slot>) -> List<&2, CS.Fin>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      CS.Untouched{} <> untouched_spec(t)

def finish_js_spec.slot(b: Bool, f: CS.Fact, t: List<&2, CF.Slot>, +u: Nat, ran: Bool, failed: Bool, +now: Nat, rest: List<&2, CS.Fin>) -> List<&2, CS.Fin>:
  match b:
    case True{}:
      CronStore.finish_spec(u, f, ran, failed, now) <> untouched_spec(t)
    case False{}:
      CS.Untouched{} <> rest

def finish_js_spec(js: List<&2, CF.Slot>, +k: Maybe<&2, Nat>, +u: Nat, +ran: Bool, +failed: Bool, +now: Nat) -> List<&2, CS.Fin>:
  match js:
    case Nil{}:
      Nil{}
    case j <> +t:
      match j:
        case CF.Slot{+key, f}:
          finish_js_spec.slot(names_spec(key, k), f, t, u, ran, failed, now, finish_js_spec(t, k, u, ran, failed, now))

def finish_all_spec(+u: Nat, js: List<&2, CF.Slot>, +cs: List<&2, CF.Pin>, +ran: Bool, +failed: Bool, +now: Nat) -> CF.Closed:
  CF.Closed{drops_spec(cs), finish_js_spec(js, hit_spec(cs), u, ran, failed, now)}

def live_spec(f: CS.Fact) -> Bool:
  match f:
    case CS.Fact{st, p, nx, k}:
      match st:
        case Cr.Active{}:
          True{}
        case Cr.Paused{}:
          False{}
        case Cr.Finished{}:
          False{}
        case Cr.Cancelled{}:
          False{}

def kept_took_spec(live: Bool, a: CS.Took) -> Bool:
  match live:
    case True{}:
      True{}
    case False{}:
      match a:
        case CS.Keep{}:
          True{}
        case CS.Roll{n}:
          False{}
        case CS.Claimed{n}:
          False{}

def take_spares_spec(js: List<&2, CF.Slot>, ts: List<&2, CS.Took>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case j <> t:
      match j:
        case CF.Slot{key, f}:
          match ts:
            case Nil{}:
              True{}
            case a <> u:
              Bool.and(kept_took_spec(live_spec(f), a), take_spares_spec(t, u))

def kept_back_spec(live: Bool, b: CS.Back) -> Bool:
  match live:
    case True{}:
      True{}
    case False{}:
      match b:
        case CS.Kept{}:
          True{}
        case CS.Interrupted{st, next}:
          False{}
        case CS.Refire{}:
          False{}

def recover_spares_js_spec(js: List<&2, CF.Slot>, bs: List<&2, CS.Back>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case j <> t:
      match j:
        case CF.Slot{key, f}:
          match bs:
            case Nil{}:
              True{}
            case b <> u:
              Bool.and(kept_back_spec(live_spec(f), b), recover_spares_js_spec(t, u))

def recover_spares_spec(js: List<&2, CF.Slot>, s: CF.Swept) -> Bool:
  match s:
    case CF.Swept{keep, bs}:
      recover_spares_js_spec(js, bs)

def kept_fin_spec(live: Bool, e: CS.Fin) -> Bool:
  match live:
    case True{}:
      True{}
    case False{}:
      match e:
        case CS.Untouched{}:
          True{}
        case CS.Ran{st, n, k}:
          False{}
        case CS.Skipped{st, n, k}:
          False{}

def finish_spares_js_spec(js: List<&2, CF.Slot>, es: List<&2, CS.Fin>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case j <> t:
      match j:
        case CF.Slot{key, f}:
          match es:
            case Nil{}:
              True{}
            case e <> u:
              Bool.and(kept_fin_spec(live_spec(f), e), finish_spares_js_spec(t, u))

def finish_spares_spec(js: List<&2, CF.Slot>, c: CF.Closed) -> Bool:
  match c:
    case CF.Closed{keep, es}:
      finish_spares_js_spec(js, es)

def once_took_spec(named: Bool, a: CS.Took) -> Bool:
  match named:
    case False{}:
      True{}
    case True{}:
      match a:
        case CS.Keep{}:
          True{}
        case CS.Roll{n}:
          True{}
        case CS.Claimed{n}:
          False{}

def take_once_spec(js: List<&2, CF.Slot>, +cs: List<&2, Maybe<&2, Nat>>, ts: List<&2, CS.Took>) -> Bool:
  match js:
    case Nil{}:
      True{}
    case j <> t:
      match j:
        case CF.Slot{key, f}:
          match ts:
            case Nil{}:
              True{}
            case a <> u:
              Bool.and(once_took_spec(claimed_spec(key, cs), a), take_once_spec(t, cs, u))

law cron_file_finish_exact:
  for +u: Nat
  for +js: List<&2, CF.Slot>
  for +cs: List<&2, CF.Pin>
  for +r: Bool
  for +b: Bool
  for +n: Nat
  {CF.finish(u, js, cs, r, b, n) == finish_all_spec(u, js, cs, r, b, n) : CF.Closed}

law cron_file_take_spares_held:
  for +js: List<&2, CF.Slot>
  for +cs: List<&2, Maybe<&2, Nat>>
  for +d: Nat
  for +n: Nat
  {take_spares_spec(js, CF.take(js, cs, d, n)) == True{} : Bool}

law cron_file_recover_spares_held:
  for +js: List<&2, CF.Slot>
  for +cs: List<&2, CF.Hold>
  {recover_spares_spec(js, CF.recover(js, cs)) == True{} : Bool}

law cron_file_finish_spares_held:
  for +u: Nat
  for +js: List<&2, CF.Slot>
  for +cs: List<&2, CF.Pin>
  for +r: Bool
  for +b: Bool
  for +n: Nat
  {finish_spares_spec(js, CF.finish(u, js, cs, r, b, n)) == True{} : Bool}

law cron_file_take_claims_once:
  for +js: List<&2, CF.Slot>
  for +cs: List<&2, Maybe<&2, Nat>>
  for +d: Nat
  for +n: Nat
  {take_once_spec(js, cs, CF.take(js, cs, d, n)) == True{} : Bool}
