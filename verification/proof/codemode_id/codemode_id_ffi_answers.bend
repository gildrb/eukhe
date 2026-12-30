import Base
import ../../bend/codemode_id.bend as Ci
import ../../bend/ffi_codemode_id.bend as FCi
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../base/logic/logic.bend as LLogicLogic
import ../../laws/codemode_id.bend as CodemodeId
import ./base.bend as LACodemodeId

def CodemodeId.codemode_id_ffi_answers(name, fit):
  %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(name, "")), Wr.Got{name, ""}, Wire.wire_str_round_trip(name, "", fit)) : {FCi.ffi.got(FCi.get_id(_)) == Wr.put_str(Ci.of(name), "") : String}
  {==}
