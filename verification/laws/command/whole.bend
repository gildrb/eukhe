import Base
import ../../bend/command.bend as Cmd
import ./paths.bend as Paths
import ./named.bend as Named

def cmd_answer_declared(+t: List<&2, Cmd.Ent>, r: Cmd.Res) -> Bool:
  match r:
    case Cmd.Runs{q, a}:
      Paths.cmd_declared(t, q)
    case Cmd.Opens{q}:
      Paths.cmd_declared(t, q)
    case Cmd.Unknown{q, w}:
      Paths.cmd_declared(t, q)
    case Cmd.NoCmd{}:
      True{}

law command_words_exact:
  for +line: List<&2, Nat>
  {(Paths.cmd_render(Cmd.words(line)), (Paths.cmd_all_spaceless(Cmd.words(line)), List.is_empty(&2, List<&2, Nat>, Cmd.words(line)))) == (line, (True{}, False{})) : List<&2, Nat> & (Bool & Bool)}

law command_answers_declared_path:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {cmd_answer_declared(t, Cmd.resolve(t, line)) == True{} : Bool}

law command_whole_example:
  {(Cmd.resolve([Cmd.Ent{[[77n, 69n, 77n]], [], True{}, False{}, False{}}], [77n, 69n, 77n]), (Cmd.resolve([Cmd.Ent{[[77n, 69n, 77n]], [], True{}, False{}, False{}}], [109n, 101n, 109n]), (Cmd.key([], [32n, 32n], Cmd.NoRow{}, Cmd.Enter{}), Cmd.words([97n, 32n, 32n, 98n, 32n])))) == (Cmd.NoCmd{}, (Cmd.NoCmd{}, (Cmd.Out{[32n, 32n], False{}, True{}}, [[97n], [], [98n], []]))) : Cmd.Res & (Cmd.Res & (Cmd.Out & List<&2, List<&2, Nat>>))}

def cmd_sp_finish(s: Cmd.St, +t: List<&2, Cmd.Ent>) -> Cmd.Res:
  match s:
    case Cmd.Top{}:
      Cmd.NoCmd{}
    case Cmd.Walk{q, e}:
      match e:
        case Cmd.Ent{+p, a, r, f, g}:
          Paths.cmd_ended.at(Bool.or(r, Bool.not(Paths.cmd_has_kid(t, p))), q)
    case Cmd.Rest{q, ws}:
      Cmd.Runs{q, Paths.cmd_render(ws)}
    case Cmd.OffPath{q, w}:
      Cmd.Unknown{q, w}
    case Cmd.Stray{}:
      Cmd.NoCmd{}

def cmd_sp_gap(s: Cmd.St) -> Cmd.St:
  match s:
    case Cmd.Top{}:
      Cmd.Top{}
    case Cmd.Walk{q, e}:
      Cmd.Walk{q, e}
    case Cmd.Rest{q, ws}:
      Cmd.Rest{q, List.append(&2, List<&2, Nat>, ws, [Nil{}])}
    case Cmd.OffPath{q, x}:
      Cmd.OffPath{q, x}
    case Cmd.Stray{}:
      Cmd.Stray{}

def cmd_sp_free(e: Cmd.Ent) -> Bool:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      f

def cmd_sp_path(e: Cmd.Ent) -> List<&2, List<&2, Nat>>:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      p

def cmd_sp_next(m: Maybe<&2, Cmd.Ent>, q: List<&2, List<&2, Nat>>, free: Bool, w: List<&2, Nat>) -> Cmd.St:
  match m:
    case Some{+e}:
      Cmd.Walk{cmd_sp_path(e), e}
    case None{}:
      match free:
        case True{}:
          Cmd.Rest{q, [w]}
        case False{}:
          Cmd.OffPath{q, w}

def cmd_sp_top(m: Maybe<&2, Cmd.Ent>) -> Cmd.St:
  match m:
    case Some{+e}:
      Cmd.Walk{cmd_sp_path(e), e}
    case None{}:
      Cmd.Stray{}

def cmd_sp_word(s: Cmd.St, +t: List<&2, Cmd.Ent>, +w: List<&2, Nat>) -> Cmd.St:
  match s:
    case Cmd.Top{}:
      cmd_sp_top(Named.cmd_named(t, Nil{}, w))
    case Cmd.Walk{+q, e}:
      cmd_sp_next(Named.cmd_named(t, q, w), q, cmd_sp_free(e), w)
    case Cmd.Rest{q, ws}:
      Cmd.Rest{q, List.append(&2, List<&2, Nat>, ws, [w])}
    case Cmd.OffPath{q, x}:
      Cmd.OffPath{q, x}
    case Cmd.Stray{}:
      Cmd.Stray{}

def cmd_sp_step(s: Cmd.St, +t: List<&2, Cmd.Ent>, w: List<&2, Nat>) -> Cmd.St:
  match w:
    case Nil{}:
      cmd_sp_gap(s)
    case Con{c, r}:
      cmd_sp_word(s, t, c <> r)

def cmd_sp_walk(ws: List<&2, List<&2, Nat>>, +t: List<&2, Cmd.Ent>, s: Cmd.St) -> Cmd.St:
  match ws:
    case Nil{}:
      s
    case Con{w, rest}:
      cmd_sp_walk(rest, t, cmd_sp_step(s, t, w))

def cmd_sp_resolve(+t: List<&2, Cmd.Ent>, line: List<&2, Nat>) -> Cmd.Res:
  cmd_sp_finish(cmd_sp_walk(Cmd.words(line), t, Cmd.Top{}), t)

law command_resolve_spec:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {Cmd.resolve(t, line) == cmd_sp_resolve(t, line) : Cmd.Res}

def cmd_sp_key.at(s: Cmd.St, +t: List<&2, Cmd.Ent>, +line: List<&2, Nat>, p: List<&2, Nat>, sel: Cmd.Sel, k: Cmd.Press) -> Cmd.Out:
  match s:
    case Cmd.Top{}:
      Named.cmd_key_at(t, Nil{}, line, p, sel, k)
    case Cmd.Walk{q, e}:
      Named.cmd_key_at(t, q, line, p, sel, k)
    case Cmd.Rest{q, ws}:
      Named.cmd_key_bare(t, line, k)
    case Cmd.OffPath{q, w}:
      Named.cmd_key_bare(t, line, k)
    case Cmd.Stray{}:
      Named.cmd_key_bare(t, line, k)

def cmd_sp_key(+t: List<&2, Cmd.Ent>, +line: List<&2, Nat>, sel: Cmd.Sel, k: Cmd.Press) -> Cmd.Out:
  +ws = Cmd.words(line)
  cmd_sp_key.at(cmd_sp_walk(Paths.cmd_init(ws), t, Cmd.Top{}), t, line, Paths.cmd_last(ws), sel, k)

def cmd_sp_menu.at(s: Cmd.St, +t: List<&2, Cmd.Ent>, p: List<&2, Nat>) -> Cmd.Menu:
  match s:
    case Cmd.Top{}:
      Cmd.Shut{}
    case Cmd.Walk{+q, e}:
      Cmd.Kids{q, Paths.cmd_rows(t, 0n, q, Paths.cmd_lower(p))}
    case Cmd.Rest{q, ws}:
      Cmd.Shut{}
    case Cmd.OffPath{q, w}:
      Cmd.Shut{}
    case Cmd.Stray{}:
      Cmd.Shut{}

def cmd_sp_menu.go(d: List<&2, List<&2, Nat>>, p: List<&2, Nat>, +t: List<&2, Cmd.Ent>) -> Cmd.Menu:
  match d:
    case Nil{}:
      Cmd.Names{}
    case Con{w, rest}:
      cmd_sp_menu.at(cmd_sp_walk(w <> rest, t, Cmd.Top{}), t, p)

def cmd_sp_menu(+t: List<&2, Cmd.Ent>, line: List<&2, Nat>) -> Cmd.Menu:
  +ws = Cmd.words(line)
  cmd_sp_menu.go(Paths.cmd_init(ws), Paths.cmd_last(ws), t)

law command_menu_spec:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {Cmd.menu(t, line) == cmd_sp_menu(t, line) : Cmd.Menu}

law command_key_spec:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  for +sel: Cmd.Sel
  for +k: Cmd.Press
  {Cmd.key(t, line, sel, k) == cmd_sp_key(t, line, sel, k) : Cmd.Out}
