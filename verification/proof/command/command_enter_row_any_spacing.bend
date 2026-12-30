import Base
import ../../bend/command.bend as Cmd
import ../../laws/command/paths.bend as Command
import ./base.bend as LA
import ./base/space.bend as LSp
import ./command_enter_on_row.bend as PCommandEnterOnRow

def Command.command_enter_row_any_spacing(t, q, p, gs, i, e, ok, on, word, at, child):
  +l = Command.cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs)
  %LSp.sp_key(t, q, p, gs, Cmd.Row{i}, Cmd.Enter{}, ok, on, word) : {_ == Command.cmd_enter(t, e, p, l) : Cmd.Out}
  %LA.kr_hit(t, q, i, e, at, child) : {Cmd.key.row(_, Cmd.Enter{}, t, l, p) == Command.cmd_enter(t, e, p, l) : Cmd.Out}
  PCommandEnterOnRow.eor_pick(e, t, l, p)
