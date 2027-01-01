import Base
import ../../bend/slash_args.bend as Sa
import ../../laws/slash_args/model.bend as SlashArgs
import ./base.bend as LA

def SlashArgs.slash_args_command_prompt(s, w, x, t, ws, on, plain):
  %Equal.sym(List<&2, String>, Sa.words(s), w <> x <> t, ws) : {Sa.command.words(_, s) == Sa.ATask{SlashArgs.sa_tail(s)} : Sa.Auto}
  +literal = Bool.and(String.eq(x, "--"), Bool.not(List.is_empty(&2, String, t)))
  %Equal.sym(Bool, SlashArgs.sa_on(String.to_lower(w)), True{}, on) : {Sa.command.pick(_, String.starts_with(x, "-"), literal, w <> x <> t, s) == Sa.ATask{SlashArgs.sa_tail(s)} : Sa.Auto}
  %Equal.sym(Bool, String.starts_with(x, "-"), False{}, plain) : {Sa.command.pick(True{}, _, literal, w <> x <> t, s) == Sa.ATask{SlashArgs.sa_tail(s)} : Sa.Auto}
  %LA.sab.tail(s) : {Sa.ATask{Sa.command.tail(s)} == Sa.ATask{_} : Sa.Auto}
  {==}
