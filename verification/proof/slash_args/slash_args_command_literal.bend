import Base
import ../../bend/slash_args.bend as Sa
import ../../laws/slash_args/model.bend as SlashArgs
import ./base.bend as LA

def SlashArgs.slash_args_command_literal(s, w, x, t, ws, on):
  %Equal.sym(List<&2, String>, Sa.words(s), w <> "--" <> x <> t, ws) : {Sa.command.words(_, s) == Sa.ATask{SlashArgs.sa_tail(SlashArgs.sa_tail(s))} : Sa.Auto}
  %Equal.sym(Bool, SlashArgs.sa_on(String.to_lower(w)), True{}, on) : {Sa.command.pick(_, True{}, True{}, w <> "--" <> x <> t, s) == Sa.ATask{SlashArgs.sa_tail(SlashArgs.sa_tail(s))} : Sa.Auto}
  %LA.sab.tail(SlashArgs.sa_tail(s)) : {Sa.ATask{Sa.command.tail(Sa.command.tail(s))} == Sa.ATask{_} : Sa.Auto}
  %LA.sab.tail(s) : {Sa.ATask{Sa.command.tail(Sa.command.tail(s))} == Sa.ATask{Sa.command.tail(_)} : Sa.Auto}
  {==}
