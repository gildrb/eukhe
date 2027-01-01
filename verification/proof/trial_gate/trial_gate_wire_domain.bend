import Base
import ../../laws/trial_gate.bend as TrialGate
import ../../bend/ffi_trial_gate.bend as Ft
import ../../bend/wire.bend as W

def flag(+t: Bool, f: Bool, rest: String,
  -stage: W.Dec<Bool> -> String, -next: Bool -> String -> String,
  bad: {stage(W.Bad{}) == TrialGate.trial.wire.error() : String},
  good: @b: Bool -> @s: String -> {stage(W.Got{b, s}) == next(b, s) : String}) ->
  {stage(W.get_bool.pick(t, f, rest)) == Bool.pick(String, t || f, next(t, rest), TrialGate.trial.wire.error()) : String}:
  match t f:
    case True{} _:
      good(True{}, rest)
    case False{} True{}:
      good(False{}, rest)
    case False{} False{}:
      bad

def field(input: String,
  -stage: W.Dec<Bool> -> String, -next: Bool -> String -> String,
  bad: {stage(W.Bad{}) == TrialGate.trial.wire.error() : String},
  good: @b: Bool -> @s: String -> {stage(W.Got{b, s}) == next(b, s) : String}) ->
  {stage(W.get_bool(input)) == TrialGate.trial.wire.field(input, next) : String}:
  match input:
    case SNil{}:
      bad
    case SCon{Chr{+x}, rest}:
      flag(Char.is_eq(Chr{x}, 'T'), Char.is_eq(Chr{x}, 'F'), rest, stage, next, bad, good)

def finish(rest: String, rules: Bool, source: Bool, batch: Bool, pinned: Bool) ->
  {Ft.rules(batch, pinned, source, W.Got{rules, rest}) == TrialGate.trial.wire.end(batch, pinned, source, rules, rest) : String}:
  match rest rules source batch pinned:
    case SCon{_, _} _ _ _ _:
      {==}
    case SNil{} False{} False{} _ _:
      {==}
    case SNil{} False{} True{} _ _:
      {==}
    case SNil{} True{} False{} _ _:
      {==}
    case SNil{} True{} True{} False{} _:
      {==}
    case SNil{} True{} True{} True{} False{}:
      {==}
    case SNil{} True{} True{} True{} True{}:
      {==}

def TrialGate.trial_gate_wire_domain(input):
  field(input, Ft.batch, TrialGate.trial.wire.pinned, {==}, batch => s =>
    field(s, Ft.pinned(batch), TrialGate.trial.wire.source(batch), {==}, pinned => t =>
      field(t, Ft.source(batch, pinned), TrialGate.trial.wire.rules(batch, pinned), {==}, source => u =>
        field(u, Ft.rules(batch, pinned, source), TrialGate.trial.wire.end(batch, pinned, source), {==}, rules => rest =>
          finish(rest, rules, source, batch, pinned)))))
