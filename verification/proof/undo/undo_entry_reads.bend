import Base
import ../../laws/undo.bend as Undo
import ./base/reads.bend as LAR

def Undo.undo_entry_reads(q, rest, h):
  LAR.unq.req(q, rest, h)
