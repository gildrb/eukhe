import Base
import ../../bend/ffi_stop.bend as FS
import ../../bend/wire.bend as Wr
import ../stop.bend as LawsStop

law stop_entry_reads:
  for +a: FS.Ask
  for +rest: String
  for h: {LawsStop.sp_fit(a) == True{} : Bool}
  {FS.get_ask(LawsStop.sp_w_ask(a, rest)) == Wr.Got{a, rest} : Wr.Dec<FS.Ask>}

law stop_entry_reads_only_spelled:
  for +s: String
  for +a: FS.Ask
  for +rest: String
  for h: {FS.get_ask(s) == Wr.Got{a, rest} : Wr.Dec<FS.Ask>}
  {s == LawsStop.sp_w_ask(a, rest) : String}

law stop_entry_malformed_example:
  {[FS.ffi("0,FTF"), FS.ffi("0,FTFX"), FS.ffi("0,TTFF"), FS.ffi("0,TTFFx,0,0,0,F"), FS.ffi("1,250,1")] == [Wr.err("stop: malformed request"), Wr.err("stop: malformed request"), Wr.err("stop: malformed request"), Wr.err("stop: malformed request"), Wr.err("stop: malformed request")] : List<&2, String>}
