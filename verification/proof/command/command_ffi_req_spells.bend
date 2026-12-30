import Base
import ../../laws/command/entry.bend as Command
import ./base/entry.bend as LACommandEntry

def Command.command_ffi_req_spells(r, rest):
  LACommandEntry.ce_req(r, rest)
