# eukhe: the proof of LAW scan_ffi_answers

import Base
import ../../bend/scan.bend as Sc
import ../../bend/ffi_scan.bend as FSc
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../wire/wire_nat_exact.bend as PWireNatExact
import ../base/logic/logic.bend as LLogicLogic
import ../../laws/scan.bend as Scan
import ./base.bend as LAScan
def sc_start(x: Sc.Start) -> {FSc.put_start(x) == Scan.spell_start(x) : String}:
  match x:
    case Sc.Begin{o, a}:
      match o:
        case Sc.Asc{}:
          {==}
        case Sc.Desc{}:
          {==}
    case Sc.Refuse{t}:
      {==}

def sc_id(x: Sc.Id) -> {FSc.put_id(x) == Scan.spell_id(x) : String}:
  match x:
    case Sc.NoId{}:
      {==}
    case Sc.UseId{}:
      {==}
    case Sc.RefuseId{t}:
      {==}

def sc_reply(q: FSc.Req) -> {FSc.answer(q) == Scan.spell_reply(q) : String}:
  match q:
    case FSc.QStart{a, c, f}:
      sc_start(Sc.start(a, c, f))
    case FSc.QId{c}:
      sc_id(Sc.cursor_id(c))

def Scan.scan_ffi_answers(q):
  %LAScan.sc_read(q, "") : {FSc.ffi.got(_) == Scan.spell_reply(q) : String}
  sc_reply(q)
