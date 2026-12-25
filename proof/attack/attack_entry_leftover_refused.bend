import Base
import ../../bend/verify.bend as V
import ../../bend/strength.bend as St
import ../../bend/attack.bend as At
import ../../bend/ffi_attack.bend as FA
import ../../bend/wire.bend as Wr
import ../../spec/verified/attack_wire.bend as SAW
import ../../laws/attack.bend as Attack
import ./base/entry.bend as LE

def Attack.attack_entry_leftover_refused(q, c, r, fit):
  %LE.ae.req(q, SCon{c, r}, fit) : {FA.ffi.got(_) == Wr.err("attack: malformed request") : String}
  {==}
