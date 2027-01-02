import Base
import ../../laws/probe_schedule.bend as L
import ../../bend/ffi_probe_schedule.bend as F
import ../../bend/ffi_strength.bend as FS
import ../../bend/probe_schedule.bend as P
import ../../bend/verify.bend as V
import ../../bend/wire.bend as W

def flag(+yes: Bool, no: Bool, rest: String,
  -stage: W.Dec<Bool> -> String, -next: Bool -> String -> String,
  bad: {stage(W.Bad{}) == L.malformed() : String},
  good: @b: Bool -> @s: String -> {stage(W.Got{b, s}) == next(b, s) : String}) ->
  {stage(W.get_bool.pick(yes, no, rest)) == Bool.pick(String, yes || no, next(yes, rest), L.malformed()) : String}:
  match yes no:
    case True{} _:
      good(True{}, rest)
    case False{} True{}:
      good(False{}, rest)
    case False{} False{}:
      bad

def field(input: String, -stage: W.Dec<Bool> -> String, -next: Bool -> String -> String,
  bad: {stage(W.Bad{}) == L.malformed() : String},
  good: @b: Bool -> @s: String -> {stage(W.Got{b, s}) == next(b, s) : String}) ->
  {stage(W.get_bool(input)) == L.flag(input, next) : String}:
  match input:
    case SNil{}:
      bad
    case SCon{Chr{+x}, rest}:
      flag(Char.is_eq(Chr{x}, 'T'), Char.is_eq(Chr{x}, 'F'), rest, stage, next, bad, good)

def emit(+b: Bool) -> {W.put_bool(b, "") == Bool.pick(String, b, "T", "F") : String}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def answer(+ended: V.Label, +r: Bool, +a: Bool, +c: Bool, +d: W.Dec<Nat>) ->
  {F.attempted(ended, r, a, c, d) == L.answer(L.passed(ended), r, a, c, d) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{n, SCon{_, _}}:
      {==}
    case W.Got{n, SNil{}}:
      %L.probe_schedule_eligible_iff(ended, r, a, c, n) : {W.put_bool(P.launch(ended, r, a, c, n), "") == Bool.pick(String, _, "T", "F") : String}
      emit(P.launch(ended, r, a, c, n))

def fields(+ended: V.Label, +s: String) ->
  {F.refutation(ended, W.get_bool(s)) == L.fields(L.passed(ended), s) : String}:
  field(s, F.refutation(ended), r => t => L.flag(t, a => u => L.flag(u, c => v => L.answer(L.passed(ended), r, a, c, W.get_nat(v)))), {==}, r => t =>
    field(t, F.project(ended, r), a => u => L.flag(u, c => v => L.answer(L.passed(ended), r, a, c, W.get_nat(v))), {==}, a => u =>
      field(u, F.command(ended, r, a), c => v => L.answer(L.passed(ended), r, a, c, W.get_nat(v)), {==}, c => v =>
        answer(ended, r, a, c, W.get_nat(v)))))

def outcome(+d: W.Dec<Nat>) -> {F.outcome(FS.get_vlabel(d)) == L.wire(d) : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{tag, rest}:
      match tag:
        case 0n:
          fields(V.Verified{}, rest)
        case 1n:
          fields(V.Failed{}, rest)
        case 2n:
          fields(V.Unverified{}, rest)
        case 3n:
          fields(V.Passed{}, rest)
        case 4n+more:
          {==}

def L.probe_schedule_wire_domain(input):
  outcome(W.get_nat(input))
