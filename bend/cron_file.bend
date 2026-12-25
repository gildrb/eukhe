import Base
import ./cron.bend as Cr
import ./cron_store.bend as CS

type Slot is Data:
  Slot{key: Nat, f: CS.Fact}

type Hold is Data:
  Held{key: Maybe<&2, Nat>, w: CS.Who}
  Unheld{}

type Pin is Data:
  Pinned{key: Maybe<&2, Nat>, hit: Bool}
  Unpinned{}

type Pass is Data:
  PassTake{js: List<&2, Slot>, cs: List<&2, Maybe<&2, Nat>>, due: Nat, now: Nat}
  PassRecover{js: List<&2, Slot>, cs: List<&2, Hold>}
  PassFinish{js: List<&2, Slot>, cs: List<&2, Pin>, ran: Bool, failed: Bool, now: Nat}

type Swept is Data:
  Swept{keep: List<&2, Bool>, js: List<&2, CS.Back>}

type Closed is Data:
  Closed{keep: List<&2, Bool>, js: List<&2, CS.Fin>}

def names(+k: Nat, m: Maybe<&2, Nat>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      Nat.is_eq(x, k)

def claimed(+k: Nat, cs: List<&2, Maybe<&2, Nat>>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case m <> t:
      Bool.or(names(k, m), claimed(k, t))

def take(js: List<&2, Slot>, +cs: List<&2, Maybe<&2, Nat>>, +due: Nat, +now: Nat) -> List<&2, CS.Took>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      match j:
        case Slot{+key, f}:
          CS.take(f, claimed(key, cs), due, now) <> take(t, cs, due, now)

def keeps(cs: List<&2, Hold>) -> List<&2, Bool>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      match c:
        case Held{m, w}:
          Bool.not(CS.clear(w)) <> keeps(t)
        case Unheld{}:
          True{} <> keeps(t)

def cleared.one(+k: Nat, c: Hold) -> Bool:
  match c:
    case Held{m, w}:
      Bool.and(names(k, m), CS.clear(w))
    case Unheld{}:
      False{}

def cleared(+k: Nat, cs: List<&2, Hold>) -> Bool:
  match cs:
    case Nil{}:
      False{}
    case c <> t:
      Bool.or(cleared.one(k, c), cleared(k, t))

def recover.js(js: List<&2, Slot>, +cs: List<&2, Hold>) -> List<&2, CS.Back>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      match j:
        case Slot{+key, f}:
          CS.recover(f, cleared(key, cs)) <> recover.js(t, cs)

def recover(js: List<&2, Slot>, +cs: List<&2, Hold>) -> Swept:
  Swept{keeps(cs), recover.js(js, cs)}

def hit.pick(h: Bool, k: Maybe<&2, Nat>, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match h:
    case True{}:
      k
    case False{}:
      rest

def hit(cs: List<&2, Pin>) -> Maybe<&2, Nat>:
  match cs:
    case Nil{}:
      None{}
    case c <> t:
      match c:
        case Pinned{k, h}:
          hit.pick(h, k, hit(t))
        case Unpinned{}:
          hit(t)

def drops(cs: List<&2, Pin>, +found: Bool) -> List<&2, Bool>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      match c:
        case Pinned{k, h}:
          +d = Bool.and(h, Bool.not(found))
          Bool.not(d) <> drops(t, Bool.or(found, d))
        case Unpinned{}:
          True{} <> drops(t, found)

def finish.one(go: Bool, f: CS.Fact, +u: Nat, ran: Bool, failed: Bool, +now: Nat) -> CS.Fin:
  match go:
    case True{}:
      CS.finish(u, f, ran, failed, now)
    case False{}:
      CS.Untouched{}

def finish.rest(go: Bool, k: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match go:
    case True{}:
      None{}
    case False{}:
      k

def finish.js(js: List<&2, Slot>, +k: Maybe<&2, Nat>, +u: Nat, +ran: Bool, +failed: Bool, +now: Nat) -> List<&2, CS.Fin>:
  match js:
    case Nil{}:
      Nil{}
    case j <> t:
      match j:
        case Slot{+key, f}:
          +go = names(key, k)
          finish.one(go, f, u, ran, failed, now) <> finish.js(t, finish.rest(go, k), u, ran, failed, now)

def finish(+u: Nat, js: List<&2, Slot>, +cs: List<&2, Pin>, +ran: Bool, +failed: Bool, +now: Nat) -> Closed:
  Closed{drops(cs, False{}), finish.js(js, hit(cs), u, ran, failed, now)}
