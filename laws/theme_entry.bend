import Base
import ../bend/ffi_theme.bend as FTh
import ../bend/wire.bend as Wr
import ../spec/theme/wire.bend as Tw
import ./base.bend as LawsBase

law theme_ffi_spelled:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTh.ffi(s)) == False{} : Bool}
  exs r: FTh.Req
  {s == Tw.req(r, "") : String} & {Tw.fits(r) == True{} : Bool}

law theme_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FTh.ffi(s)) == True{} : Bool}
  {FTh.ffi(s) == Wr.err("theme: malformed request") : String}
