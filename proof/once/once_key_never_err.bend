import Base
import ../../bend/once.bend as O
import ../../bend/ffi_once.bend as FO
import ../../bend/wire.bend as Wr
import ../../laws/once.bend as Once
import ../../laws/base.bend as LawsBase
import ../base/wire_dec.bend as DW
import ./base/entry.bend as LE

def Once.once_key_never_err(a, b, fa, fb):
  %Equal.sym(String, FO.ffi(Once.on_spell_key(a, b)), O.key(a, b), LE.oe.key_answers(a, b, fa, fb)) : {LawsBase.wire_opens_err(_) == False{} : Bool}
  DW.dcw.sfin_ok(Wr.put_str.go(a, SNil{}, 0n), Wr.put_str(b, ""))
