import Base
import ../../laws/compact_deadline.bend as L
import ../../bend/ffi_compact_deadline.bend as F
import ../../bend/wire.bend as W
import ./compact_deadline_wire.bend as Wire

def reject(c: Bool, e: Bool, a: Bool, +frame: L.Frame, bad: {L.invalid(frame) == True{} : Bool}) ->
    {L.reply(c, e, a, frame) == "E compact_deadline: malformed request" : String}:
  match frame:
    case L.InvalidFrame{}:
      {==}
    case L.ValidFrame{checkpoint}:
      %bad : Bool.pick(Type, _, {L.reply(c, e, a, L.ValidFrame{checkpoint}) == "E compact_deadline: malformed request" : String}, Unit)
      Unit{}

def automatic(+c: Bool, +e: Bool, +d: W.Dec<Bool>, bad: {L.malformed(0n, d) == True{} : Bool}) ->
    {F.automatic(c, e, d) == "E compact_deadline: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{+a, +tail}:
      Equal.trans(String, F.automatic(c, e, W.Got{a, tail}), L.reply(c, e, a, L.frame(W.get_nat(tail))),
        "E compact_deadline: malformed request", Wire.checkpoint(c, e, a, W.get_nat(tail)),
        reject(c, e, a, L.frame(W.get_nat(tail)), bad))

def expired(c: Bool, +d: W.Dec<Bool>, bad: {L.malformed(1n, d) == True{} : Bool}) ->
    {F.expired(c, d) == "E compact_deadline: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{e, rest}:
      automatic(c, e, W.get_bool(rest), bad)

def cancelled(+d: W.Dec<Bool>, bad: {L.malformed(2n, d) == True{} : Bool}) ->
    {F.cancelled(d) == "E compact_deadline: malformed request" : String}:
  match d:
    case W.Bad{}:
      {==}
    case W.Got{c, rest}:
      expired(c, W.get_bool(rest), bad)

def L.compact_deadline_malformed(input, bad):
  cancelled(W.get_bool(input), bad)
