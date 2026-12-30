import Base
import ../../bend/ffi_verify_defaults.bend as F
import ../../bend/wire.bend as W
import ../../laws/base.bend as B
import ../../laws/wire.bend as Wire
import ../../laws/verify_defaults.bend as Laws
import ../../spec/verified/verify_defaults.bend as S
import ../wire/wire_bool_exact.bend as WireBoolExact
import ../wire/base/dec.bend as Dec

def goal(s: String) -> Type:
  &a: Bool -> &c: Bool -> &t: Bool -> &d: Bool -> {s == S.request(a, c, t, d) : String}

def bit(b: Bool, rest: String) -> String:
  SCon{B.wire_bool_char(b), rest}

def exact(+s: String, +b: Bool, +r: String, e: {W.get_bool(s) == W.Got{b, r} : W.Dec<Bool>}) -> {bit(b, r) == s : String}:
  Equal.sym(String, s, bit(b, r), Equal.trans(String, s, W.put_bool(b, r), bit(b, r), Wire.wire_bool_exact(s, b, r, e), Dec.wdec.bool(b, r)))

def discovered(+a: Bool, +c: Bool, +t: Bool, +s: String, x: W.Dec<Bool>, e: {W.get_bool(s) == x : W.Dec<Bool>},
  ok: {F.ffi.discovered(a, c, t, x) != F.malformed() : String}) -> goal(bit(a, bit(c, bit(t, s)))):
  match x:
    case W.Got{+d, SNil{}}:
      %exact(s, d, "", e) : goal(bit(a, bit(c, bit(t, _))))
      (a, (c, (t, (d, {==}))))
    case W.Got{d, SCon{h, r}}:
      Empty.absurd(goal(bit(a, bit(c, bit(t, s)))), ok({==}))
    case W.Bad{}:
      Empty.absurd(goal(bit(a, bit(c, bit(t, s)))), ok({==}))

def trusted(+a: Bool, +c: Bool, +s: String, x: W.Dec<Bool>, e: {W.get_bool(s) == x : W.Dec<Bool>},
  ok: {F.ffi.trusted(a, c, x) != F.malformed() : String}) -> goal(bit(a, bit(c, s))):
  match x:
    case W.Got{+t, +r}:
      %exact(s, t, r, e) : goal(bit(a, bit(c, _)))
      discovered(a, c, t, r, W.get_bool(r), {==}, ok)
    case W.Bad{}:
      Empty.absurd(goal(bit(a, bit(c, s))), ok({==}))

def changed(+a: Bool, +s: String, x: W.Dec<Bool>, e: {W.get_bool(s) == x : W.Dec<Bool>},
  ok: {F.ffi.changed(a, x) != F.malformed() : String}) -> goal(bit(a, s)):
  match x:
    case W.Got{+c, +r}:
      %exact(s, c, r, e) : goal(bit(a, _))
      trusted(a, c, r, W.get_bool(r), {==}, ok)
    case W.Bad{}:
      Empty.absurd(goal(bit(a, s)), ok({==}))

def assigned(+s: String, x: W.Dec<Bool>, e: {W.get_bool(s) == x : W.Dec<Bool>},
  ok: {F.ffi.assigned(x) != F.malformed() : String}) -> goal(s):
  match x:
    case W.Got{+a, +r}:
      %exact(s, a, r, e) : goal(_)
      changed(a, r, W.get_bool(r), {==}, ok)
    case W.Bad{}:
      Empty.absurd(goal(s), ok({==}))

def Laws.defaults_entry_exact(input, other):
  assigned(input, W.get_bool(input), {==}, other)
