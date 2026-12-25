import Base
import ../../bend/ffi_shell.bend as FSh
import ../../bend/wire.bend as Wr
import ../../laws/shell.bend as Shell
import ./shell_ffi_reads_only_requests.bend as PShx

def Shell.shell_ffi_req_exact(s, q, rest, h):
  %h : PShx.shx.Q(s, _)
  PShx.shx.tag(s, Wr.get_nat(s), {==})
