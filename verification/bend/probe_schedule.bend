import Base
import ./verify.bend as V
import ./strength.bend as St

def launch(ended: V.Label, refuted: Bool, automatic: Bool, has_command: Bool, attempted: Nat) -> Bool:
  St.passes(ended) && Bool.not(refuted) && (Bool.not(automatic) || has_command) && Nat.is_lt(attempted, 2n)
