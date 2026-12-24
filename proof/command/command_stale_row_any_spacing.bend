import Base
import ../../bend/command.bend as Cmd
import ../../laws/command/paths.bend as Command
import ./base/space.bend as LSp
import ./command_stale_row_ignored.bend as PCommandStaleRowIgnored

def Command.command_stale_row_any_spacing(t, q, p, gs, i, k, ok, on, word, stale):
  +o = ok
  +n = on
  +w = word
  +l = Command.cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs)
  %LSp.sp_key(t, q, p, gs, Cmd.Row{i}, k, o, n, w) : {_ == Cmd.key(t, l, Cmd.NoRow{}, k) : Cmd.Out}
  %LSp.sp_key(t, q, p, gs, Cmd.NoRow{}, k, o, n, w) : {Cmd.key.row(Cmd.row(Cmd.Row{i}, t, q), k, t, l, p) == _ : Cmd.Out}
  %PCommandStaleRowIgnored.kr_miss_of(List.get(&2, Cmd.Ent, t, i), q, stale) : {Cmd.key.row(_, k, t, l, p) == Cmd.key.row(None{}, k, t, l, p) : Cmd.Out}
  {==}
