import Base
import ../../bend/verify_defaults.bend as D
import ../../bend/ffi_verify_defaults.bend as F
import ../../bend/wire.bend as W
import ../../laws/base.bend as B
import ../../laws/verify_defaults.bend as Laws
import ../../spec/verified/verify_defaults.bend as S
import ../wire/base/dec.bend as Dec

def read(b: Bool, rest: String) -> {W.Got{b, rest} == W.get_bool(SCon{B.wire_bool_char(b), rest}) : W.Dec<Bool>}:
  Equal.sym(W.Dec<Bool>, W.get_bool(SCon{B.wire_bool_char(b), rest}), W.Got{b, rest}, Dec.wdec.reads_bool(b, rest))

def answer(plan: D.Defaults) -> {F.answer(plan) == S.reply(plan) : String}:
  match plan:
    case D.Keep{}:
      {==}
    case D.Intent{}:
      {==}
    case D.Test{}:
      {==}

def Laws.defaults_entry_answers(a, c, t, d):
  +r3 = {SCon{B.wire_bool_char(d), ""} : String}
  +r2 = {SCon{B.wire_bool_char(t), r3} : String}
  +r1 = {SCon{B.wire_bool_char(c), r2} : String}
  +plan = D.defaults(a, c, t, d)
  %read(a, r1) : {F.ffi.assigned(_) == S.reply(plan) : String}
  %read(c, r2) : {F.ffi.changed(a, _) == S.reply(plan) : String}
  %read(t, r3) : {F.ffi.trusted(a, c, _) == S.reply(plan) : String}
  %read(d, "") : {F.ffi.discovered(a, c, t, _) == S.reply(plan) : String}
  answer(plan)
