import Base
import ../../laws/compact_deadline.bend as L
import ../../bend/compact_deadline.bend as D
import ../../bend/ffi_compact_deadline.bend as F
import ../../bend/wire.bend as W

def answer(+result: D.Decision) -> {F.answer(result) == L.tag(result) : String}:
  match result:
    case D.Cancel{}:
      {==}
    case D.Proceed{}:
      {==}
    case D.Recover{}:
      {==}
    case D.DeadlineFailure{}:
      {==}

def marks(+c: Bool, +e: Bool, +a: Bool, +o: Nat, +r: Nat, +n: Nat, +preserves: Bool, +d: W.Dec<Bool>) ->
    {F.omissions(c, e, a, o, r, n, preserves, d) == L.reply(c, e, a, L.retention(o, r, n, preserves, d)) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{marked, SNil{}}:
      answer(D.decide(c, e, a, Some{D.Checkpoint{o, r, n, preserves, marked}}))
    case W.Got{marked, SCon{ch, rest}}:
      {==}

def preserved(+c: Bool, +e: Bool, +a: Bool, +o: Nat, +r: Nat, +n: Nat, +d: W.Dec<Bool>) ->
    {F.preserves(c, e, a, o, r, n, d) == L.reply(c, e, a, L.retained(o, r, n, d)) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{preserves, rest}:
      marks(c, e, a, o, r, n, preserves, W.get_bool(rest))

def allowance(+c: Bool, +e: Bool, +a: Bool, +o: Nat, +r: Nat, +d: W.Dec<Nat>) ->
    {F.allowance(c, e, a, o, r, d) == L.reply(c, e, a, L.triple(W.get_list.cons(Nat, o, W.get_list.cons(Nat, r, W.get_list.go(~Nat, ~W.get_nat, 0n, d))))) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{n, rest}:
      preserved(c, e, a, o, r, n, W.get_bool(rest))

def replacement(+c: Bool, +e: Bool, +a: Bool, +o: Nat, +d: W.Dec<Nat>) ->
    {F.replacement(c, e, a, o, d) == L.reply(c, e, a, L.triple(W.get_list.cons(Nat, o, W.get_list.go(~Nat, ~W.get_nat, 1n, d)))) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{r, rest}:
      allowance(c, e, a, o, r, W.get_nat(rest))

def original(+c: Bool, +e: Bool, +a: Bool, +d: W.Dec<Nat>) ->
    {F.original(c, e, a, d) == L.reply(c, e, a, L.triple(W.get_list.go(~Nat, ~W.get_nat, 2n, d))) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{o, rest}:
      replacement(c, e, a, o, W.get_nat(rest))

def checkpoint(+c: Bool, +e: Bool, +a: Bool, +d: W.Dec<Nat>) ->
    {F.checkpoint(c, e, a, d) == L.reply(c, e, a, L.frame(d)) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{0n, SNil{}}:
      answer(D.decide(c, e, a, None{}))
    case W.Got{0n, SCon{ch, rest}}:
      {==}
    case W.Got{1n, rest}:
      original(c, e, a, W.get_nat(rest))
    case W.Got{2n+n, rest}:
      {==}

def automatic(+c: Bool, +e: Bool, +a: Bool, +tail: String) ->
    {F.automatic(c, e, W.get_bool(L.flag(a, tail))) == L.reply(c, e, a, L.frame(W.get_nat(tail))) : String}:
  match a:
    case True{}:
      checkpoint(c, e, True{}, W.get_nat(tail))
    case False{}:
      checkpoint(c, e, False{}, W.get_nat(tail))

def expired(+c: Bool, +e: Bool, +a: Bool, +tail: String) ->
    {F.expired(c, W.get_bool(L.flag(e, L.flag(a, tail)))) == L.reply(c, e, a, L.frame(W.get_nat(tail))) : String}:
  match e:
    case True{}:
      automatic(c, True{}, a, tail)
    case False{}:
      automatic(c, False{}, a, tail)

def L.compact_deadline_wire(c, e, a, tail):
  match c:
    case True{}:
      expired(True{}, e, a, tail)
    case False{}:
      expired(False{}, e, a, tail)
