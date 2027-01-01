import Base
import ../bend/ffi_trial_gate.bend as Ft
import ../bend/wire.bend as W

def trial.expected.stable(stable: Bool, batch: Bool, pinned: Bool) -> String:
  match stable:
    case False{}:
      "3,"
    case True{}:
      match batch:
        case False{}:
          "0,"
        case True{}:
          Bool.pick(String, pinned, "1,", "2,")

def trial.expected(batch: Bool, pinned: Bool, source: Bool, rules: Bool) -> String:
  trial.expected.stable(Bool.and(source, rules), batch, pinned)

law trial_gate_entry_refines:
  for +batch: Bool
  for +pinned: Bool
  for +source: Bool
  for +rules: Bool
  {Ft.ffi(W.put_bool(batch, W.put_bool(pinned, W.put_bool(source, W.put_bool(rules, ""))))) == trial.expected(batch, pinned, source, rules) : String}

def trial.wire.error() -> String:
  "E trial_gate: malformed request"

def trial.wire.field(input: String, next: Bool -> String -> String) -> String:
  match input:
    case SNil{}:
      trial.wire.error()
    case SCon{+c, rest}:
      +value = Char.is_eq(c, 'T')
      Bool.pick(String, value || Char.is_eq(c, 'F'), next(value, rest), trial.wire.error())

def trial.wire.end(batch: Bool, pinned: Bool, source: Bool, rules: Bool, rest: String) -> String:
  Bool.pick(String, String.is_empty(rest), trial.expected(batch, pinned, source, rules), trial.wire.error())

def trial.wire.rules(batch: Bool, pinned: Bool, source: Bool, input: String) -> String:
  trial.wire.field(input, trial.wire.end(batch, pinned, source))

def trial.wire.source(batch: Bool, pinned: Bool, input: String) -> String:
  trial.wire.field(input, trial.wire.rules(batch, pinned))

def trial.wire.pinned(batch: Bool, input: String) -> String:
  trial.wire.field(input, trial.wire.source(batch))

law trial_gate_wire_domain:
  for +input: String
  {Ft.ffi(input) == trial.wire.field(input, trial.wire.pinned) : String}
