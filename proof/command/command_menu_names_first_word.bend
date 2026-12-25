import Base
import ../../bend/command.bend as Cmd
import ../../laws/command/paths.bend as Command
import ../base/bool.bend as LBool
import ./base.bend as LA

def cb_words_one(+p: List<&2, Nat>, h: {Command.cmd_spaceless(p) == True{} : Bool}) -> {Cmd.words(p) == [p] : List<&2, List<&2, Nat>>}:
  %LA.cb_app_nil(Nat, p) : {Cmd.words(_) == [p] : List<&2, List<&2, Nat>>}
  LA.cb_words_render(p, Nil{}, LBool.cb_and_intro(Command.cmd_spaceless(p), True{}, h, {==}))

def Command.command_menu_names_first_word(t, p, word):
  %Equal.sym(List<&2, List<&2, Nat>>, Cmd.words(p), [p], cb_words_one(p, word)) : {Cmd.menu.cut(Cmd.cut(_), t) == Cmd.Names{} : Cmd.Menu}
  {==}
