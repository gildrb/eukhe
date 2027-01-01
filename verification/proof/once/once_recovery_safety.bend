import Base
import ../../bend/once.bend as O
import ../../bend/ffi_once.bend as FO
import ../../bend/wire.bend as Wr
import ../../laws/once.bend as Once
import ../../spec/once/life.bend as S
import ./base.bend as LA
import ./base/entry.bend as LE
import ./once_life_is_spec.bend as POnceLifeIsSpec
import ./once_life_step_is_spec.bend as POnceLifeStepIsSpec
import ./once_ended_stays.bend as POnceEndedStays
import ./once_recover_ended_settled.bend as POnceRecoverEndedSettled

def ors.replay(j: List<&2, O.Rec>, l: O.Life) -> {Once.on_replay(j, FO.Eff{l}) == FO.Eff{O.life.go(j, l)} : FO.St}:
  match j:
    case Nil{}:
      {==}
    case +r <> rest:
      %Equal.sym(FO.St & String, FO.step(FO.Eff{l}, Once.on_spell(FO.Note{r})), FO.step.ev(FO.Note{r}, l), LE.oe.spelled(l, FO.Note{r}, {==})) : {Once.on_replay(rest, Once.on_state(_)) == FO.Eff{O.life.go(rest, O.life.step(l, r))} : FO.St}
      ors.replay(rest, O.life.step(l, r))

def ors.reply(l: O.Life, ev: Maybe<&2, FO.Ev>) -> FO.St & String:
  match ev:
    case None{}:
      (FO.Eff{l}, FO.fail())
    case Some{x}:
      FO.step.ev(x, l)

def ors.got(-l: O.Life, d: Wr.Dec<FO.Ev>) -> {FO.step.got(d, l) == ors.reply(l, Once.on_read.whole(d)) : FO.St & String}:
  match d:
    case Wr.Bad{}:
      {==}
    case Wr.Got{x, s}:
      match s:
        case SNil{}:
          {==}
        case SCon{h, t}:
          {==}

def ors.raw(-l: O.Life, +i: String) -> {FO.step(FO.Eff{l}, i) == ors.reply(l, Once.on_read(i)) : FO.St & String}:
  %LE.oe.read(Wr.get_nat(i)) : {FO.step.got(_, l) == ors.reply(l, Once.on_read(i)) : FO.St & String}
  ors.got(l, Once.on_read.go(Wr.get_nat(i)))

def ors.model(+j: List<&2, O.Rec>, ev: Maybe<&2, FO.Ev>) -> {ors.reply(S.life_spec(j), ev) == Once.on_next(j, ev) : FO.St & String}:
  match ev:
    case None{}:
      {==}
    case Some{FO.Note{+r}}:
      %LE.oe.put_life(S.life_spec(List.append(&2, O.Rec, j, [r]))) : {FO.step.note(O.life.step(S.life_spec(j), r)) == (FO.Eff{S.life_spec(List.append(&2, O.Rec, j, [r]))}, _) : FO.St & String}
      %Once.once_life_step_is_spec(j, r) : {FO.step.note(O.life.step(S.life_spec(j), r)) == FO.step.note(_) : FO.St & String}
      {==}
    case Some{FO.Ask{+m, +p, +s}}:
      %LE.oe.put_verdict(S.verdict_spec(S.life_spec(j), s, m, p)) : {FO.step.ev(FO.Ask{m, p, s}, S.life_spec(j)) == (FO.Eff{S.life_spec(j)}, _) : FO.St & String}
      %LA.ob.recover_spec(S.life_spec(j), s, m, p) : {FO.step.ev(FO.Ask{m, p, s}, S.life_spec(j)) == (FO.Eff{S.life_spec(j)}, FO.put_verdict(_)) : FO.St & String}
      {==}

def ors.next(+j: List<&2, O.Rec>, +i: String) -> {FO.step(Once.on_replay(j, Once.on_opened()), i) == Once.on_next(j, Once.on_read(i)) : FO.St & String}:
  %Equal.sym(FO.St, Once.on_replay(j, Once.on_opened()), FO.Eff{O.life(j)}, ors.replay(j, O.Absent{})) : {FO.step(_, i) == Once.on_next(j, Once.on_read(i)) : FO.St & String}
  %Equal.sym(O.Life, O.life(j), S.life_spec(j), Once.once_life_is_spec(j)) : {FO.step(FO.Eff{_}, i) == Once.on_next(j, Once.on_read(i)) : FO.St & String}
  Equal.trans(FO.St & String, FO.step(FO.Eff{S.life_spec(j)}, i), ors.reply(S.life_spec(j), Once.on_read(i)), Once.on_next(j, Once.on_read(i)), ors.raw(S.life_spec(j), i), ors.model(j, Once.on_read(i)))

def ors.closed(ev: Maybe<&2, FO.Ev>, e: S.End) -> {ors.reply(S.life_spec.ended(e), ev) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, ev)) : FO.St & String}:
  match ev:
    case None{}:
      {==}
    case Some{FO.Note{r}}:
      match e:
        case S.Returned{}:
          {==}
        case S.Untold{}:
          {==}
        case S.Unrun{}:
          {==}
    case Some{FO.Ask{m, p, s}}:
      match e:
        case S.Returned{}:
          {==}
        case S.Untold{}:
          {==}
        case S.Unrun{}:
          {==}

def ors.frame(e: S.End, +i: String) -> {FO.step(FO.Eff{S.life_spec.ended(e)}, i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String}:
  Equal.trans(FO.St & String, FO.step(FO.Eff{S.life_spec.ended(e)}, i), ors.reply(S.life_spec.ended(e), Once.on_read(i)), (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))), ors.raw(S.life_spec.ended(e), i), ors.closed(Once.on_read(i), e))

def ors.tail(xs: List<&2, String>, +e: S.End, i: String) -> {FO.step(Once.on_feed(xs, FO.Eff{S.life_spec.ended(e)}), i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String}:
  match xs:
    case Nil{}:
      ors.frame(e, i)
    case x <> rest:
      %Equal.sym(FO.St & String, FO.step(FO.Eff{S.life_spec.ended(e)}, x), (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(x))), ors.frame(e, x)) : {FO.step(Once.on_feed(rest, Once.on_state(_)), i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String}
      ors.tail(rest, e, i)

def ors.settled(e: S.End) -> {S.settled(S.life_spec.ended(e)) == True{} : Bool}:
  match e:
    case S.Returned{}:
      {==}
    case S.Untold{}:
      {==}
    case S.Unrun{}:
      {==}

def ors.prefix(+j: List<&2, O.Rec>, -e: S.End, first: {S.first_end(j) == Some{e} : Maybe<&2, S.End>}) -> {O.life(j) == S.life_spec.ended(e) : O.Life}:
  %first : {O.life(j) == S.life_spec.of(_, S.starts(j), S.any(j)) : O.Life}
  Once.once_life_is_spec(j)

def ors.first(+j: List<&2, O.Rec>, +rest: List<&2, O.Rec>, e: S.End, first: {S.first_end(j) == Some{e} : Maybe<&2, S.End>}) -> {O.life(List.append(&2, O.Rec, j, rest)) == S.life_spec.ended(e) : O.Life}:
  +prefix = ors.prefix(j, e, first)
  %prefix : {O.life(List.append(&2, O.Rec, j, rest)) == _ : O.Life}
  Once.once_ended_stays(j, rest, Equal.trans(Bool, S.settled(O.life(j)), S.settled(S.life_spec.ended(e)), True{}, Equal.cong(O.Life, Bool, S.settled, O.life(j), S.life_spec.ended(e), prefix), ors.settled(e)))

def ors.safe(+j: List<&2, O.Rec>, +e: S.End, s: O.Seen, m: O.Mode, p: O.Policy, xs: List<&2, String>, i: String, life: {O.life(j) == S.life_spec.ended(e) : O.Life}) -> ({O.recover(O.life(j), s, m, p) == O.Settled{} : O.Verdict} & {FO.step(Once.on_feed(xs, Once.on_replay(j, Once.on_opened())), i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String}):
  %Equal.sym(FO.St, Once.on_replay(j, Once.on_opened()), FO.Eff{O.life(j)}, ors.replay(j, O.Absent{})) : ({O.recover(O.life(j), s, m, p) == O.Settled{} : O.Verdict} & {FO.step(Once.on_feed(xs, _), i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String})
  %Equal.sym(O.Life, O.life(j), S.life_spec.ended(e), life) : ({O.recover(_, s, m, p) == O.Settled{} : O.Verdict} & {FO.step(Once.on_feed(xs, FO.Eff{_}), i) == (FO.Eff{S.life_spec.ended(e)}, Once.on_closed_reply(e, Once.on_read(i))) : FO.St & String})
  (Once.once_recover_ended_settled(S.life_spec.ended(e), s, m, p, ors.settled(e)), ors.tail(xs, e, i))

def Once.once_recovery_safety(j, rest, e, s, m, p, xs, i):
  (ors.next(j, i), first => (
    +life = ors.first(j, rest, e, first)
    (life, ors.safe(List.append(&2, O.Rec, j, rest), e, s, m, p, xs, i, life))
  ))
