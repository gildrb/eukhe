import Base
import ../../bend/command.bend as Cmd

def cmd_eq(a: List<&2, Nat>, b: List<&2, Nat>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, ys}:
      False{}
    case Con{x, xs} Nil{}:
      False{}
    case Con{x, xs} Con{y, ys}:
      Bool.and(Nat.is_eq(x, y), cmd_eq(xs, ys))

def cmd_path_eq(a: List<&2, List<&2, Nat>>, b: List<&2, List<&2, Nat>>) -> Bool:
  match a b:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, ys}:
      False{}
    case Con{x, xs} Nil{}:
      False{}
    case Con{x, xs} Con{y, ys}:
      Bool.and(cmd_eq(x, y), cmd_path_eq(xs, ys))

def cmd_in(+x: List<&2, Nat>, xs: List<&2, List<&2, Nat>>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{y, rest}:
      Bool.or(cmd_eq(x, y), cmd_in(x, rest))

def cmd_prefix(x: List<&2, Nat>, n: List<&2, Nat>) -> Bool:
  match x n:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{y, ys}:
      True{}
    case Con{a, as} Nil{}:
      False{}
    case Con{a, as} Con{y, ys}:
      Bool.and(Nat.is_eq(a, y), cmd_prefix(as, ys))

def cmd_prefix_in(+x: List<&2, Nat>, xs: List<&2, List<&2, Nat>>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{y, rest}:
      Bool.or(cmd_prefix(x, y), cmd_prefix_in(x, rest))

def cmd_lower.up(b: Bool, c: Nat) -> Nat:
  match b:
    case True{}:
      Nat.add(c, 32n)
    case False{}:
      c

def cmd_lower.c(+c: Nat) -> Nat:
  cmd_lower.up(Bool.and(Bool.not(Nat.is_lt(c, 65n)), Nat.is_lt(c, 91n)), c)

def cmd_lower(w: List<&2, Nat>) -> List<&2, Nat>:
  match w:
    case Nil{}:
      Nil{}
    case Con{+c, rest}:
      cmd_lower.c(c) <> cmd_lower(rest)

def cmd_spaceless(w: List<&2, Nat>) -> Bool:
  match w:
    case Nil{}:
      True{}
    case Con{+c, rest}:
      Bool.and(Bool.not(Nat.is_eq(c, 32n)), cmd_spaceless(rest))

def cmd_all_spaceless(ws: List<&2, List<&2, Nat>>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case Con{w, rest}:
      Bool.and(cmd_spaceless(w), cmd_all_spaceless(rest))

def cmd_typed(w: List<&2, Nat>) -> Bool:
  match w:
    case Nil{}:
      False{}
    case Con{c, rest}:
      cmd_spaceless(c <> rest)

def cmd_name_ok(+w: List<&2, Nat>) -> Bool:
  Bool.and(cmd_typed(w), cmd_eq(cmd_lower(w), w))

def cmd_names_ok(ws: List<&2, List<&2, Nat>>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case Con{+w, rest}:
      Bool.and(cmd_name_ok(w), cmd_names_ok(rest))

def cmd_wf(t: List<&2, Cmd.Ent>) -> Bool:
  match t:
    case Nil{}:
      True{}
    case Con{Cmd.Ent{p, a, r, f, g}, rest}:
      Bool.and(Bool.and(cmd_names_ok(p), cmd_names_ok(a)), cmd_wf(rest))

def cmd_sep(ws: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match ws:
    case Nil{}:
      Nil{}
    case Con{w, rest}:
      32n <> List.append(&2, Nat, w, cmd_sep(rest))

def cmd_render(ws: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match ws:
    case Nil{}:
      Nil{}
    case Con{w, rest}:
      List.append(&2, Nat, w, cmd_sep(rest))

def cmd_ent_path(e: Cmd.Ent) -> List<&2, List<&2, Nat>>:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      p

def cmd_first.at(hit: Bool, e: Cmd.Ent, rest: Maybe<&2, Cmd.Ent>) -> Maybe<&2, Cmd.Ent>:
  match hit:
    case True{}:
      Some{e}
    case False{}:
      rest

def cmd_lookup(t: List<&2, Cmd.Ent>, +p: List<&2, List<&2, Nat>>) -> Maybe<&2, Cmd.Ent>:
  match t:
    case Nil{}:
      None{}
    case Con{+e, rest}:
      cmd_first.at(cmd_path_eq(cmd_ent_path(e), p), e, cmd_lookup(rest, p))

def cmd_some(m: Maybe<&2, Cmd.Ent>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{e}:
      True{}

def cmd_declared(+t: List<&2, Cmd.Ent>, +p: List<&2, List<&2, Nat>>) -> Bool:
  cmd_some(cmd_lookup(t, p))

def cmd_walks.go(rest: List<&2, List<&2, Nat>>, +t: List<&2, Cmd.Ent>, acc: List<&2, List<&2, Nat>>) -> Bool:
  match rest:
    case Nil{}:
      True{}
    case Con{r, more}:
      +a = List.append(&2, List<&2, Nat>, acc, [r])
      Bool.and(cmd_declared(t, a), cmd_walks.go(more, t, a))

def cmd_walks(+t: List<&2, Cmd.Ent>, p: List<&2, List<&2, Nat>>) -> Bool:
  cmd_walks.go(p, t, Nil{})

def cmd_path(+t: List<&2, Cmd.Ent>, p: List<&2, List<&2, Nat>>) -> Bool:
  match p:
    case Nil{}:
      False{}
    case Con{x, rest}:
      cmd_walks(t, x <> rest)

def cmd_init.go(rest: List<&2, List<&2, Nat>>, x: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  match rest:
    case Nil{}:
      Nil{}
    case Con{y, more}:
      x <> cmd_init.go(more, y)

def cmd_init(p: List<&2, List<&2, Nat>>) -> List<&2, List<&2, Nat>>:
  match p:
    case Nil{}:
      Nil{}
    case Con{x, rest}:
      cmd_init.go(rest, x)

def cmd_last.go(rest: List<&2, List<&2, Nat>>, x: List<&2, Nat>) -> List<&2, Nat>:
  match rest:
    case Nil{}:
      x
    case Con{y, more}:
      cmd_last.go(more, y)

def cmd_last(p: List<&2, List<&2, Nat>>) -> List<&2, Nat>:
  match p:
    case Nil{}:
      Nil{}
    case Con{x, rest}:
      cmd_last.go(rest, x)

def cmd_is_kid(q: List<&2, List<&2, Nat>>, p: List<&2, List<&2, Nat>>) -> Bool:
  match p:
    case Nil{}:
      False{}
    case Con{x, rest}:
      cmd_path_eq(cmd_init(x <> rest), q)

def cmd_has_kid(t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>) -> Bool:
  match t:
    case Nil{}:
      False{}
    case Con{Cmd.Ent{p, a, r, f, g}, rest}:
      Bool.or(cmd_is_kid(q, p), cmd_has_kid(rest, q))

def cmd_alias_kid(t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Bool:
  match t:
    case Nil{}:
      False{}
    case Con{Cmd.Ent{p, a, r, f, g}, rest}:
      Bool.or(Bool.and(cmd_is_kid(q, p), cmd_in(x, a)), cmd_alias_kid(rest, q, x))

def cmd_takes(+t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Bool:
  Bool.or(cmd_declared(t, List.append(&2, List<&2, Nat>, q, [x])), cmd_alias_kid(t, q, x))

def cmd_free.of(m: Maybe<&2, Cmd.Ent>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{Cmd.Ent{p, a, r, f, g}}:
      f

def cmd_free(+t: List<&2, Cmd.Ent>, +p: List<&2, List<&2, Nat>>) -> Bool:
  cmd_free.of(cmd_lookup(t, p))

def cmd_ended.at(b: Bool, p: List<&2, List<&2, Nat>>) -> Cmd.Res:
  match b:
    case True{}:
      Cmd.Runs{p, Nil{}}
    case False{}:
      Cmd.Opens{p}

def cmd_ended.of(m: Maybe<&2, Cmd.Ent>, +t: List<&2, Cmd.Ent>, +p: List<&2, List<&2, Nat>>) -> Cmd.Res:
  match m:
    case None{}:
      Cmd.NoCmd{}
    case Some{Cmd.Ent{q, a, r, f, g}}:
      cmd_ended.at(Bool.or(r, Bool.not(cmd_has_kid(t, p))), p)

def cmd_ended(+t: List<&2, Cmd.Ent>, +p: List<&2, List<&2, Nat>>) -> Cmd.Res:
  cmd_ended.of(cmd_lookup(t, p), t, p)

def cmd_nat_in(+n: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Con{x, rest}:
      Bool.or(Nat.is_eq(x, n), cmd_nat_in(n, rest))

def cmd_listed.of(m: Maybe<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{Cmd.Ent{+p, a, r, f, g}}:
      Bool.and(cmd_is_kid(q, p), Bool.or(cmd_prefix(x, cmd_last(p)), cmd_prefix_in(x, a)))

def cmd_listed(t: List<&2, Cmd.Ent>, i: Nat, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Bool:
  cmd_listed.of(List.get(&2, Cmd.Ent, t, i), q, x)

def cmd_rising(xs: List<&2, Nat>, +lo: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, rest}:
      Bool.and(Nat.is_le(lo, x), cmd_rising(rest, 1n+x))

def cmd_lists_kids(m: Cmd.Menu, +q: List<&2, List<&2, Nat>>) -> Bool:
  match m:
    case Cmd.Names{}:
      False{}
    case Cmd.Kids{x, xs}:
      cmd_path_eq(x, q)
    case Cmd.Shut{}:
      False{}

def cmd_opens(r: Cmd.Res) -> Bool:
  match r:
    case Cmd.Runs{q, a}:
      False{}
    case Cmd.Opens{q}:
      True{}
    case Cmd.Unknown{q, w}:
      False{}
    case Cmd.NoCmd{}:
      False{}

def cmd_row.of(m: Maybe<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{e}:
      cmd_is_kid(q, cmd_ent_path(e))

def cmd_row(t: List<&2, Cmd.Ent>, i: Nat, +q: List<&2, List<&2, Nat>>) -> Bool:
  cmd_row.of(List.get(&2, Cmd.Ent, t, i), q)

def cmd_example_memory() -> List<&2, Nat>:
  [109n, 101n, 109n, 111n, 114n, 121n]

def cmd_example_view() -> List<&2, Nat>:
  [118n, 105n, 101n, 119n]

def cmd_example_model() -> List<&2, Nat>:
  [109n, 111n, 100n, 101n, 108n]

def cmd_example_goal() -> List<&2, Nat>:
  [103n, 111n, 97n, 108n]

def cmd_example_table() -> List<&2, Cmd.Ent>:
  [Cmd.Ent{[cmd_example_memory()], [], True{}, False{}, False{}}, Cmd.Ent{[cmd_example_memory(), cmd_example_view()], [], True{}, True{}, False{}}, Cmd.Ent{[cmd_example_memory(), cmd_example_model()], [], True{}, True{}, False{}}, Cmd.Ent{[cmd_example_goal()], [], True{}, True{}, True{}}]

def cmd_spaces(n: Nat) -> List<&2, Nat>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      32n <> cmd_spaces(m)

def cmd_loose.sep(ws: List<&2, List<&2, Nat>>, gs: List<&2, Nat>) -> List<&2, Nat>:
  match ws gs:
    case Nil{} Nil{}:
      Nil{}
    case Nil{} Con{g, more}:
      Nil{}
    case Con{w, rest} Nil{}:
      32n <> List.append(&2, Nat, w, cmd_loose.sep(rest, Nil{}))
    case Con{w, rest} Con{g, more}:
      32n <> List.append(&2, Nat, cmd_spaces(g), List.append(&2, Nat, w, cmd_loose.sep(rest, more)))

def cmd_loose(ws: List<&2, List<&2, Nat>>, gs: List<&2, Nat>) -> List<&2, Nat>:
  match ws gs:
    case Nil{} Nil{}:
      Nil{}
    case Nil{} Con{g, more}:
      cmd_spaces(g)
    case Con{w, rest} Nil{}:
      List.append(&2, Nat, w, cmd_loose.sep(rest, Nil{}))
    case Con{w, rest} Con{g, more}:
      List.append(&2, Nat, cmd_spaces(g), List.append(&2, Nat, w, cmd_loose.sep(rest, more)))

law command_path_runs_itself:
  for +t: List<&2, Cmd.Ent>
  for +p: List<&2, List<&2, Nat>>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, p) == True{} : Bool}
  {Cmd.resolve(t, cmd_render(p)) == cmd_ended(t, p) : Cmd.Res}

law command_unknown_runs_nothing:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +more: List<&2, List<&2, Nat>>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  for shut: {cmd_free(t, q) == False{} : Bool}
  for word: {cmd_typed(w) == True{} : Bool}
  for after: {cmd_all_spaceless(more) == True{} : Bool}
  for miss: {cmd_takes(t, q, cmd_lower(w)) == False{} : Bool}
  {Cmd.resolve(t, cmd_render(List.append(&2, List<&2, Nat>, q, w <> more))) == Cmd.Unknown{q, w} : Cmd.Res}

law command_free_takes_rest:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +more: List<&2, List<&2, Nat>>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  for open: {cmd_free(t, q) == True{} : Bool}
  for word: {cmd_typed(w) == True{} : Bool}
  for after: {cmd_all_spaceless(more) == True{} : Bool}
  for miss: {cmd_takes(t, q, cmd_lower(w)) == False{} : Bool}
  {Cmd.resolve(t, cmd_render(List.append(&2, List<&2, Nat>, q, w <> more))) == Cmd.Runs{q, cmd_render(w <> more)} : Cmd.Res}

law command_stray_is_not_a_command:
  for +t: List<&2, Cmd.Ent>
  for +w: List<&2, Nat>
  for +more: List<&2, List<&2, Nat>>
  for word: {cmd_typed(w) == True{} : Bool}
  for after: {cmd_all_spaceless(more) == True{} : Bool}
  for miss: {cmd_takes(t, Nil{}, cmd_lower(w)) == False{} : Bool}
  {Cmd.resolve(t, cmd_render(w <> more)) == Cmd.NoCmd{} : Cmd.Res}

law command_memory_model_example:
  {[Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model())), Cmd.resolve(cmd_example_table(), cmd_example_memory()), Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n, 120n])), Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_goal(), 32n <> List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model())))] == [Cmd.Runs{[cmd_example_memory(), cmd_example_model()], Nil{}}, Cmd.Runs{[cmd_example_memory()], Nil{}}, Cmd.Unknown{[cmd_example_memory()], [120n]}, Cmd.Runs{[cmd_example_goal()], List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model())}] : List<&2, Cmd.Res>}

law command_memory_model_keys_example:
  {(Cmd.key(cmd_example_table(), [109n, 101n, 109n], Cmd.Row{0n}, Cmd.Tab{}), (Cmd.menu(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n])), (Cmd.menu(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n, 109n, 111n])), Cmd.key(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n, 109n, 111n]), Cmd.Row{2n}, Cmd.Enter{})))) == (Cmd.Out{List.append(&2, Nat, cmd_example_memory(), [32n]), True{}, False{}}, (Cmd.Kids{[cmd_example_memory()], [1n, 2n]}, (Cmd.Kids{[cmd_example_memory()], [2n]}, Cmd.Out{List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model()), False{}, True{}}))) : Cmd.Out & (Cmd.Menu & (Cmd.Menu & Cmd.Out))}

law command_menu_opens_below_path:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  {cmd_lists_kids(Cmd.menu(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p]))), q) == True{} : Bool}

law command_menu_rows_listed:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +xs: List<&2, Nat>
  for +i: Nat
  for word: {cmd_spaceless(p) == True{} : Bool}
  for kids: {Cmd.menu(t, List.append(&2, Nat, pre, 32n <> p)) == Cmd.Kids{q, xs} : Cmd.Menu}
  {(cmd_nat_in(i, xs), cmd_rising(xs, 0n)) == (cmd_listed(t, i, q, cmd_lower(p)), True{}) : Bool & Bool}

law command_menu_names_first_word:
  for +t: List<&2, Cmd.Ent>
  for +p: List<&2, Nat>
  for word: {cmd_spaceless(p) == True{} : Bool}
  {Cmd.menu(t, p) == Cmd.Names{} : Cmd.Menu}

law command_menu_shut_off_path:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +more: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_typed(w) == True{} : Bool}
  for after: {cmd_all_spaceless(more) == True{} : Bool}
  for last: {cmd_spaceless(p) == True{} : Bool}
  for miss: {cmd_takes(t, q, cmd_lower(w)) == False{} : Bool}
  {Cmd.menu(t, cmd_render(List.append(&2, List<&2, Nat>, q, w <> List.append(&2, List<&2, Nat>, more, [p])))) == Cmd.Shut{} : Cmd.Menu}

law command_enter_without_row_submits:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  for runs: {cmd_opens(Cmd.resolve(t, line)) == False{} : Bool}
  {Cmd.key(t, line, Cmd.NoRow{}, Cmd.Enter{}) == Cmd.Out{line, False{}, True{}} : Cmd.Out}

law command_enter_without_row_opens:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for opens: {Cmd.resolve(t, line) == Cmd.Opens{q} : Cmd.Res}
  {Cmd.key(t, line, Cmd.NoRow{}, Cmd.Enter{}) == Cmd.Out{List.append(&2, Nat, cmd_render(q), [32n]), True{}, False{}} : Cmd.Out}

law command_tab_without_row:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {Cmd.key(t, line, Cmd.NoRow{}, Cmd.Tab{}) == Cmd.Out{line, True{}, False{}} : Cmd.Out}

law command_stale_row_ignored:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +i: Nat
  for +k: Cmd.Press
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  for stale: {cmd_row(t, i, q) == False{} : Bool}
  {Cmd.key(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p])), Cmd.Row{i}, k) == Cmd.key(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p])), Cmd.NoRow{}, k) : Cmd.Out}

law command_row_ignored_off_path:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +more: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +gs: List<&2, Nat>
  for +i: Nat
  for +k: Cmd.Press
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_typed(w) == True{} : Bool}
  for after: {cmd_all_spaceless(more) == True{} : Bool}
  for last: {cmd_spaceless(p) == True{} : Bool}
  for miss: {cmd_takes(t, q, cmd_lower(w)) == False{} : Bool}
  {Cmd.key(t, List.append(&2, Nat, cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), cmd_sep(List.append(&2, List<&2, Nat>, more, [p]))), Cmd.Row{i}, k) == Cmd.key(t, List.append(&2, Nat, cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), cmd_sep(List.append(&2, List<&2, Nat>, more, [p]))), Cmd.NoRow{}, k) : Cmd.Out}

law command_space_lead:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {Cmd.resolve(t, 32n <> line) == Cmd.resolve(t, line) : Cmd.Res}

law command_space_gap:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +line: List<&2, Nat>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, cmd_render(q), 32n <> 32n <> line)) == Cmd.resolve(t, List.append(&2, Nat, cmd_render(q), 32n <> line)) : Cmd.Res}

law command_space_trailing:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, cmd_render(q), [32n])) == Cmd.resolve(t, cmd_render(q)) : Cmd.Res}

law command_menu_space_lead:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  for two: {cmd_spaceless(line) == False{} : Bool}
  {Cmd.menu(t, 32n <> line) == Cmd.menu(t, line) : Cmd.Menu}

law command_menu_space_lead_word:
  for +t: List<&2, Cmd.Ent>
  for +p: List<&2, Nat>
  for word: {cmd_spaceless(p) == True{} : Bool}
  {Cmd.menu(t, 32n <> p) == Cmd.Shut{} : Cmd.Menu}

law command_menu_space_gap:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +line: List<&2, Nat>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  {Cmd.menu(t, List.append(&2, Nat, cmd_render(q), 32n <> 32n <> line)) == Cmd.menu(t, List.append(&2, Nat, cmd_render(q), 32n <> line)) : Cmd.Menu}

law command_stale_row_any_spacing:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +gs: List<&2, Nat>
  for +i: Nat
  for +k: Cmd.Press
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  for stale: {cmd_row(t, i, q) == False{} : Bool}
  {Cmd.key(t, cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs), Cmd.Row{i}, k) == Cmd.key(t, cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs), Cmd.NoRow{}, k) : Cmd.Out}

law command_spacing_example:
  {[Cmd.resolve(cmd_example_table(), 32n <> List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model())), Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), 32n <> 32n <> cmd_example_model())), Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n])), Cmd.resolve(cmd_example_table(), List.append(&2, Nat, cmd_example_goal(), [32n, 32n, 97n, 32n, 32n, 98n]))] == [Cmd.Runs{[cmd_example_memory(), cmd_example_model()], Nil{}}, Cmd.Runs{[cmd_example_memory(), cmd_example_model()], Nil{}}, Cmd.Runs{[cmd_example_memory()], Nil{}}, Cmd.Runs{[cmd_example_goal()], [97n, 32n, 32n, 98n]}] : List<&2, Cmd.Res>} & {(Cmd.menu(cmd_example_table(), [32n, 109n, 101n, 109n]), Cmd.key(cmd_example_table(), List.append(&2, Nat, cmd_example_memory(), [32n, 32n, 109n, 111n]), Cmd.Row{2n}, Cmd.Enter{})) == (Cmd.Shut{}, Cmd.Out{List.append(&2, Nat, cmd_example_memory(), 32n <> cmd_example_model()), False{}, True{}}) : Cmd.Menu & Cmd.Out}

law command_premises_witness:
  {Bool.and(cmd_wf(cmd_example_table()), Bool.and(cmd_path(cmd_example_table(), [cmd_example_memory()]), cmd_walks(cmd_example_table(), [cmd_example_memory()]))) == True{} : Bool} & {(cmd_free(cmd_example_table(), [cmd_example_memory()]), cmd_free(cmd_example_table(), [cmd_example_goal()])) == (False{}, True{}) : Bool & Bool} & {Bool.and(cmd_typed([120n]), Bool.and(cmd_all_spaceless([[120n], []]), cmd_spaceless([109n]))) == True{} : Bool} & {cmd_spaceless([109n, 32n]) == False{} : Bool} & {cmd_takes(cmd_example_table(), [cmd_example_memory()], cmd_lower([88n])) == False{} : Bool} & {cmd_is_kid([cmd_example_memory()], cmd_ent_path(Cmd.Ent{[cmd_example_memory(), cmd_example_view()], [], True{}, True{}, False{}})) == True{} : Bool} & {cmd_row(cmd_example_table(), 9n, [cmd_example_memory()]) == False{} : Bool}

def cmd_enter_bare(r: Cmd.Res, line: List<&2, Nat>) -> Cmd.Out:
  match r:
    case Cmd.Runs{q, x}:
      Cmd.Out{line, False{}, True{}}
    case Cmd.Opens{q}:
      Cmd.Out{List.append(&2, Nat, cmd_render(q), [32n]), True{}, False{}}
    case Cmd.Unknown{q, w}:
      Cmd.Out{line, False{}, True{}}
    case Cmd.NoCmd{}:
      Cmd.Out{line, False{}, True{}}

def cmd_enter.fresh(k: Bool, g: Bool, l: List<&2, Nat>) -> Cmd.Out:
  match k:
    case True{}:
      Cmd.Out{List.append(&2, Nat, l, [32n]), True{}, False{}}
    case False{}:
      match g:
        case True{}:
          Cmd.Out{List.append(&2, Nat, l, [32n]), False{}, False{}}
        case False{}:
          Cmd.Out{l, False{}, True{}}

def cmd_enter.typed(d: Bool, l: List<&2, Nat>, line: List<&2, Nat>) -> Cmd.Out:
  match d:
    case True{}:
      Cmd.Out{line, False{}, True{}}
    case False{}:
      Cmd.Out{List.append(&2, Nat, l, [32n]), True{}, False{}}

def cmd_enter.at(full: Bool, +k: Bool, r: Bool, g: Bool, l: List<&2, Nat>, line: List<&2, Nat>) -> Cmd.Out:
  match full:
    case True{}:
      cmd_enter.typed(Bool.or(r, Bool.not(k)), l, line)
    case False{}:
      cmd_enter.fresh(k, g, l)

def cmd_enter(+t: List<&2, Cmd.Ent>, e: Cmd.Ent, +w: List<&2, Nat>, line: List<&2, Nat>) -> Cmd.Out:
  match e:
    case Cmd.Ent{+p, +a, r, f, g}:
      cmd_enter.at(Bool.or(cmd_eq(cmd_lower(w), cmd_last(p)), cmd_in(cmd_lower(w), a)), cmd_has_kid(t, p), r, g, cmd_render(p), line)

def cmd_space_if(b: Bool, l: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      List.append(&2, Nat, l, [32n])
    case False{}:
      l

def cmd_tab.at(+k: Bool, g: Bool, l: List<&2, Nat>) -> Cmd.Out:
  Cmd.Out{cmd_space_if(Bool.or(k, g), l), k, False{}}

def cmd_tab(+t: List<&2, Cmd.Ent>, e: Cmd.Ent) -> Cmd.Out:
  match e:
    case Cmd.Ent{+p, a, r, f, g}:
      cmd_tab.at(cmd_has_kid(t, p), g, cmd_render(p))

law command_enter_without_row:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  {Cmd.key(t, line, Cmd.NoRow{}, Cmd.Enter{}) == cmd_enter_bare(Cmd.resolve(t, line), line) : Cmd.Out}

law command_tab_completes_row:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +i: Nat
  for +e: Cmd.Ent
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for child: {cmd_is_kid(q, cmd_ent_path(e)) == True{} : Bool}
  {Cmd.key(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p])), Cmd.Row{i}, Cmd.Tab{}) == cmd_tab(t, e) : Cmd.Out}

law command_enter_on_row:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +i: Nat
  for +e: Cmd.Ent
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for child: {cmd_is_kid(q, cmd_ent_path(e)) == True{} : Bool}
  {Cmd.key(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p])), Cmd.Row{i}, Cmd.Enter{}) == cmd_enter(t, e, p, cmd_render(List.append(&2, List<&2, Nat>, q, [p]))) : Cmd.Out}

law command_enter_row_any_spacing:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +gs: List<&2, Nat>
  for +i: Nat
  for +e: Cmd.Ent
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_walks(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for child: {cmd_is_kid(q, cmd_ent_path(e)) == True{} : Bool}
  {Cmd.key(t, cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs), Cmd.Row{i}, Cmd.Enter{}) == cmd_enter(t, e, p, cmd_loose(List.append(&2, List<&2, Nat>, q, [p]), gs)) : Cmd.Out}

def cmd_rows.at(b: Bool, i: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      i <> rest
    case False{}:
      rest

def cmd_rows(t: List<&2, Cmd.Ent>, +i: Nat, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> List<&2, Nat>:
  match t:
    case Nil{}:
      Nil{}
    case Con{Cmd.Ent{+p, a, r, f, g}, rest}:
      cmd_rows.at(Bool.and(cmd_is_kid(q, p), Bool.or(cmd_prefix(x, cmd_last(p)), cmd_prefix_in(x, a))), i, cmd_rows(rest, 1n+i, q, x))

law command_menu_lists_children:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for ok: {cmd_wf(t) == True{} : Bool}
  for on: {cmd_path(t, q) == True{} : Bool}
  for word: {cmd_spaceless(p) == True{} : Bool}
  {Cmd.menu(t, cmd_render(List.append(&2, List<&2, Nat>, q, [p]))) == Cmd.Kids{q, cmd_rows(t, 0n, q, cmd_lower(p))} : Cmd.Menu}
