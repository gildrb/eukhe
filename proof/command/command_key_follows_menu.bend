import Base
import ../../bend/command.bend as Cmd
import ../../laws/command/named.bend as CommandNamed
import ./base/named.bend as LACommandNamed

def CommandNamed.command_key_follows_menu(t, pre, p, q, xs, sel, k, word, kids):
  +w2 = word
  +L = List.append(&2, Nat, pre, 32n <> p)
  +S = Cmd.walk(Cmd.words(pre), t, Cmd.Top{})
  +hk = Equal.trans(Cmd.Menu, Cmd.menu.at(S, t, p), Cmd.menu(t, L), Cmd.Kids{q, xs}, Equal.sym(Cmd.Menu, Cmd.menu(t, L), Cmd.menu.at(S, t, p), LACommandNamed.nm_menu_pre(t, pre, p, w2)), kids)
  %Equal.sym(Cmd.Out, Cmd.key(t, L, sel, k), Cmd.key.at(S, t, L, p, sel, k), LACommandNamed.nm_key_pre(t, pre, p, sel, k, w2)) : {_ == CommandNamed.cmd_key_at(t, q, L, p, sel, k) : Cmd.Out}
  LACommandNamed.nm_key_kids(S, t, L, p, sel, k, q, xs, hk)
