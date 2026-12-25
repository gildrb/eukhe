import Base
import ../../bend/wire.bend as Wr
import ../../laws/stop/entry.bend as StopEntry
import ./base/entry.bend as LAE

def StopEntry.stop_entry_reads_only_spelled(s, a, rest, h):
  %h : LAE.sre.Q(_, s)
  LAE.sre.tag(s, Wr.get_nat(s), {==})
