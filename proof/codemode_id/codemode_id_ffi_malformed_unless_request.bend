import Base
import ../../bend/codemode_id.bend as Ci
import ../../bend/ffi_codemode_id.bend as FCi
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../base/logic/logic.bend as LLogicLogic
import ../../laws/codemode_id.bend as CodemodeId
import ./base.bend as LACodemodeId

def CodemodeId.codemode_id_ffi_malformed_unless_request(s, other):
  LACodemodeId.ci_mu_top(s, Wr.get_nat(s), {==}, other)
