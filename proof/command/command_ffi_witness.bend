import Base
import ../../bend/ffi_command.bend as FCmd
import ../../laws/command/entry.bend as Command

def Command.command_ffi_witness():
  (FCmd.Req{[], FCmd.QResolve{""}}, ("", ("x", {==})))
