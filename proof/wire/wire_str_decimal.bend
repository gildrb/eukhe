import Base
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../base/wire.bend as LWire
import ../base/logic/string.bend as LLogicString
import ./base/dec.bend as LAWireDec

def wsd_app(a: String, -rest: String) -> {LLogicString.wr_app(a, rest) == String.append(a, rest) : String}:
  match a:
    case SNil{}:
      {==}
    case SCon{c, t}:
      %wsd_app(t, rest) : {SCon{c, LLogicString.wr_app(t, rest)} == SCon{c, _} : String}
      {==}

def Wire.wire_str_decimal(a, rest):
  +r = rest
  +l = String.length(a)
  %wsd_app(a, r) : {Wr.put_str(a, r) == LawsBase.wire_dec(l, _) : String}
  %LAWireDec.wdec.nat(l, LLogicString.wr_app(a, r)) : {Wr.put_str(a, r) == _ : String}
  LWire.wr_put_str(a, r)
