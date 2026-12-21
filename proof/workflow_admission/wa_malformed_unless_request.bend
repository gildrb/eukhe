# eukhe: proof that a non-malformed reply requires a valid prefix.

import Base
import ../../bend/ffi_workflow_admission.bend as F
import ../../bend/wire.bend as Wr
import ../../laws/workflow_admission.bend as Laws
import ../wire/base/spell.bend as WireProof
import ./wa_reader_exact.bend as Exact

def malformed.goal(+s: String) -> Type:
  &q: F.Req -> &rest: String -> {(s, Laws.wa_req_fits(q)) == (Laws.wa_spell_req(q, rest), True{}) : String & Bool}

def malformed.go(+s: String, d: Wr.Dec<F.Req>, inv: Laws.wa_decoded(s, d),
  other: {String.eq(F.ffi.go(d), Wr.err("workflow_admission: malformed request")) == False{} : Bool}) -> malformed.goal(s):
  match d:
    case Wr.Got{+q, +rest}:
      (q, (rest, inv))
    case Wr.Bad{}:
      WireProof.ws_absurd(malformed.goal(s), other)

def Laws.wa_malformed_unless_request(input, other):
  malformed.go(input, F.get_req(input), Laws.wa_reader_exact(input), other)
