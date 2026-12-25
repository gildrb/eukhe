import Base
import ../../bend/command.bend as Cmd
import ./paths.bend as Paths

def cmd_alias_hit(+q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>, e: Cmd.Ent) -> Bool:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      Bool.and(Paths.cmd_is_kid(q, p), Paths.cmd_in(x, a))

def cmd_alias_ent(t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Maybe<&2, Cmd.Ent>:
  match t:
    case Nil{}:
      None{}
    case Con{+e, rest}:
      Paths.cmd_first.at(cmd_alias_hit(q, x, e), e, cmd_alias_ent(rest, q, x))

def cmd_named.at(m: Maybe<&2, Cmd.Ent>, t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +x: List<&2, Nat>) -> Maybe<&2, Cmd.Ent>:
  match m:
    case None{}:
      cmd_alias_ent(t, q, x)
    case Some{e}:
      Some{e}

def cmd_named(+t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, w: List<&2, Nat>) -> Maybe<&2, Cmd.Ent>:
  +x = Paths.cmd_lower(w)
  cmd_named.at(Paths.cmd_lookup(t, List.append(&2, List<&2, Nat>, q, [x])), t, q, x)

def cmd_ent_ended(+t: List<&2, Cmd.Ent>, e: Cmd.Ent) -> Cmd.Res:
  match e:
    case Cmd.Ent{+p, a, r, f, g}:
      Paths.cmd_ended.at(Bool.or(r, Bool.not(Paths.cmd_has_kid(t, p))), p)

def cmd_flag_eq(a: Bool, b: Bool) -> Bool:
  match a b:
    case True{} True{}:
      True{}
    case True{} False{}:
      False{}
    case False{} True{}:
      False{}
    case False{} False{}:
      True{}

def cmd_alike(a: Cmd.Ent, b: Cmd.Ent) -> Bool:
  match a b:
    case Cmd.Ent{p, x, r, f, g} Cmd.Ent{p2, x2, r2, f2, g2}:
      Bool.and(cmd_flag_eq(r, r2), cmd_flag_eq(f, f2))

def cmd_named_miss.at(f: Bool, p: List<&2, List<&2, Nat>>, x: List<&2, Nat>, s: List<&2, Nat>) -> Cmd.Res:
  match f:
    case True{}:
      Cmd.Runs{p, List.append(&2, Nat, x, s)}
    case False{}:
      Cmd.Unknown{p, x}

def cmd_named_miss(e: Cmd.Ent, x: List<&2, Nat>, s: List<&2, Nat>) -> Cmd.Res:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      cmd_named_miss.at(f, p, x, s)

def cmd_cuts(s: List<&2, Nat>) -> Bool:
  match s:
    case Nil{}:
      True{}
    case Con{c, r}:
      Nat.is_eq(c, 32n)

def cmd_blank(s: List<&2, Nat>) -> Bool:
  match s:
    case Nil{}:
      True{}
    case Con{+c, r}:
      Bool.and(Nat.is_eq(c, 32n), cmd_blank(r))

def cmd_ends_space.go(rest: List<&2, Nat>, c: Nat) -> Bool:
  match rest:
    case Nil{}:
      Nat.is_eq(c, 32n)
    case Con{d, more}:
      cmd_ends_space.go(more, d)

def cmd_ends_space(l: List<&2, Nat>) -> Bool:
  match l:
    case Nil{}:
      False{}
    case Con{c, rest}:
      cmd_ends_space.go(rest, c)

def cmd_below.at(b: Bool, +t: List<&2, Cmd.Ent>, +pre: List<&2, Nat>, +p: List<&2, Nat>, +q: List<&2, List<&2, Nat>>) -> Bool:
  match b:
    case True{}:
      Paths.cmd_path_eq(q, Nil{})
    case False{}:
      Bool.and(cmd_ends_space(pre), Paths.cmd_lists_kids(Cmd.menu(t, List.append(&2, Nat, pre, p)), q))

def cmd_below(+t: List<&2, Cmd.Ent>, +pre: List<&2, Nat>, +p: List<&2, Nat>, +q: List<&2, List<&2, Nat>>) -> Bool:
  cmd_below.at(cmd_blank(pre), t, pre, p, q)

def cmd_names(+x: List<&2, Nat>, e: Cmd.Ent) -> Bool:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      Bool.or(Paths.cmd_eq(x, Paths.cmd_last(p)), Paths.cmd_in(x, a))

def cmd_ent_arg(e: Cmd.Ent) -> Bool:
  match e:
    case Cmd.Ent{p, a, r, f, g}:
      g

def cmd_closed.at(b: Bool, l: List<&2, Nat>) -> List<&2, Nat>:
  match b:
    case True{}:
      l
    case False{}:
      List.append(&2, Nat, l, [32n])

def cmd_closed(+l: List<&2, Nat>) -> List<&2, Nat>:
  cmd_closed.at(cmd_ends_space(l), l)

def cmd_out_shape(o: Cmd.Out) -> List<&2, Nat> & (Bool & (Bool & Bool)):
  match o:
    case Cmd.Out{+l, a, b}:
      (cmd_closed(l), (cmd_ends_space(l), (a, b)))

def cmd_resubmit(o: Cmd.Out, s: Bool) -> Cmd.Out:
  match o:
    case Cmd.Out{l, a, b}:
      Cmd.Out{l, a, s}

def cmd_example_alias_table() -> List<&2, Cmd.Ent>:
  [Cmd.Ent{[Paths.cmd_example_memory()], [], True{}, False{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_view()], [], True{}, True{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}, Cmd.Ent{[Paths.cmd_example_goal()], [], True{}, True{}, True{}}]

law command_named_word_resolves:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for first: {Paths.cmd_lookup(t, Paths.cmd_ent_path(e)) == Some{e} : Maybe<&2, Cmd.Ent>}
  for gap: {cmd_cuts(s) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), s)) == Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(Paths.cmd_ent_path(e), gs), s)) : Cmd.Res}

law command_named_word_menu:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for first: {Paths.cmd_lookup(t, Paths.cmd_ent_path(e)) == Some{e} : Maybe<&2, Cmd.Ent>}
  {Cmd.menu(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), 32n <> s)) == Cmd.menu(t, List.append(&2, Nat, Paths.cmd_loose(Paths.cmd_ent_path(e), gs), 32n <> s)) : Cmd.Menu}

law command_blank_runs_nothing:
  for +t: List<&2, Cmd.Ent>
  for +line: List<&2, Nat>
  for blank: {cmd_blank(line) == True{} : Bool}
  {Cmd.resolve(t, line) == Cmd.NoCmd{} : Cmd.Res}

law command_named_word_ends:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  {Cmd.resolve(t, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs)) == cmd_ent_ended(t, e) : Cmd.Res}

law command_named_word_menu_any:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  {Cmd.menu(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), 32n <> s)) == Cmd.menu(t, List.append(&2, Nat, Paths.cmd_loose(Paths.cmd_ent_path(e), gs), 32n <> s)) : Cmd.Menu}

law command_named_word_resolves_alike:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +e1: Cmd.Ent
  for +gs: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for first: {Paths.cmd_lookup(t, Paths.cmd_ent_path(e)) == Some{e1} : Maybe<&2, Cmd.Ent>}
  for alike: {cmd_alike(e1, e) == True{} : Bool}
  for gap: {cmd_cuts(s) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), s)) == Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(Paths.cmd_ent_path(e), gs), s)) : Cmd.Res}

law command_named_word_then_blank:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for blank: {cmd_blank(s) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), 32n <> s)) == cmd_ent_ended(t, e) : Cmd.Res}

law command_named_word_then_child:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +n: Nat
  for +x: List<&2, Nat>
  for +e2: Cmd.Ent
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for next: {Paths.cmd_typed(x) == True{} : Bool}
  for kid: {cmd_named(t, Paths.cmd_ent_path(e), x) == Some{e2} : Maybe<&2, Cmd.Ent>}
  for gap: {cmd_cuts(s) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), 32n <> List.append(&2, Nat, Paths.cmd_spaces(n), List.append(&2, Nat, x, s)))) == Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(Paths.cmd_ent_path(e), gs), 32n <> List.append(&2, Nat, Paths.cmd_spaces(n), List.append(&2, Nat, x, s)))) : Cmd.Res}

law command_named_word_then_other:
  for +t: List<&2, Cmd.Ent>
  for +q: List<&2, List<&2, Nat>>
  for +w: List<&2, Nat>
  for +e: Cmd.Ent
  for +gs: List<&2, Nat>
  for +n: Nat
  for +x: List<&2, Nat>
  for +s: List<&2, Nat>
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for on: {Paths.cmd_walks(t, q) == True{} : Bool}
  for word: {Paths.cmd_typed(w) == True{} : Bool}
  for hit: {cmd_named(t, q, w) == Some{e} : Maybe<&2, Cmd.Ent>}
  for next: {Paths.cmd_typed(x) == True{} : Bool}
  for miss: {Paths.cmd_takes(t, Paths.cmd_ent_path(e), Paths.cmd_lower(x)) == False{} : Bool}
  for gap: {cmd_cuts(s) == True{} : Bool}
  {Cmd.resolve(t, List.append(&2, Nat, Paths.cmd_loose(List.append(&2, List<&2, Nat>, q, [w]), gs), 32n <> List.append(&2, Nat, Paths.cmd_spaces(n), List.append(&2, Nat, x, s)))) == cmd_named_miss(e, x, s) : Cmd.Res}

law command_tab_row_completes:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +i: Nat
  for +e: Cmd.Ent
  for ok: {Paths.cmd_wf(t) == True{} : Bool}
  for word: {Paths.cmd_spaceless(p) == True{} : Bool}
  for below: {cmd_below(t, pre, p, q) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for child: {Paths.cmd_is_kid(q, Paths.cmd_ent_path(e)) == True{} : Bool}
  {cmd_out_shape(Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.Row{i}, Cmd.Tab{})) == (List.append(&2, Nat, Paths.cmd_render(Paths.cmd_ent_path(e)), [32n]), (Bool.or(Paths.cmd_has_kid(t, Paths.cmd_ent_path(e)), cmd_ent_arg(e)), (Paths.cmd_has_kid(t, Paths.cmd_ent_path(e)), False{}))) : List<&2, Nat> & (Bool & (Bool & Bool))}

law command_enter_row_typed_in_part:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +i: Nat
  for +e: Cmd.Ent
  for word: {Paths.cmd_spaceless(p) == True{} : Bool}
  for below: {cmd_below(t, pre, p, q) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for child: {Paths.cmd_is_kid(q, Paths.cmd_ent_path(e)) == True{} : Bool}
  for part: {cmd_names(Paths.cmd_lower(p), e) == False{} : Bool}
  {Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.Row{i}, Cmd.Enter{}) == cmd_resubmit(Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.Row{i}, Cmd.Tab{}), Bool.not(Bool.or(Paths.cmd_has_kid(t, Paths.cmd_ent_path(e)), cmd_ent_arg(e)))) : Cmd.Out}

law command_enter_row_typed_in_full:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +i: Nat
  for +e: Cmd.Ent
  for word: {Paths.cmd_typed(p) == True{} : Bool}
  for below: {cmd_below(t, pre, p, q) == True{} : Bool}
  for at: {List.get(&2, Cmd.Ent, t, i) == Some{e} : Maybe<&2, Cmd.Ent>}
  for hit: {cmd_named(t, q, p) == Some{e} : Maybe<&2, Cmd.Ent>}
  {Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.Row{i}, Cmd.Enter{}) == Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.NoRow{}, Cmd.Enter{}) : Cmd.Out}

law command_row_not_child_ignored:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +i: Nat
  for +k: Cmd.Press
  for word: {Paths.cmd_spaceless(p) == True{} : Bool}
  for below: {cmd_below(t, pre, p, q) == True{} : Bool}
  for stale: {Paths.cmd_row(t, i, q) == False{} : Bool}
  {Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.Row{i}, k) == Cmd.key(t, List.append(&2, Nat, pre, p), Cmd.NoRow{}, k) : Cmd.Out}

law command_row_ignored_shut_menu:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +i: Nat
  for +k: Cmd.Press
  for word: {Paths.cmd_spaceless(p) == True{} : Bool}
  for typed: {cmd_blank(pre) == False{} : Bool}
  for shut: {Cmd.menu(t, List.append(&2, Nat, pre, 32n <> p)) == Cmd.Shut{} : Cmd.Menu}
  {Cmd.key(t, List.append(&2, Nat, pre, 32n <> p), Cmd.Row{i}, k) == Cmd.key(t, List.append(&2, Nat, pre, 32n <> p), Cmd.NoRow{}, k) : Cmd.Out}

law command_named_example:
  {(Cmd.resolve(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n])), (Cmd.resolve(cmd_example_alias_table(), [77n, 69n, 77n, 79n, 82n, 89n, 32n, 32n, 77n]), (Cmd.menu(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n, 32n])), Cmd.key(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n]), Cmd.NoRow{}, Cmd.Enter{})))) == (Cmd.Runs{[Paths.cmd_example_memory(), Paths.cmd_example_model()], Nil{}}, (Cmd.Runs{[Paths.cmd_example_memory(), Paths.cmd_example_model()], Nil{}}, (Cmd.Kids{[Paths.cmd_example_memory(), Paths.cmd_example_model()], Nil{}}, Cmd.Out{List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n]), False{}, True{}}))) : Cmd.Res & (Cmd.Res & (Cmd.Menu & Cmd.Out))}

law command_named_dup_example:
  {(Cmd.resolve([Cmd.Ent{[Paths.cmd_example_memory()], [], True{}, False{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [], True{}, True{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}], List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n])), Cmd.menu([Cmd.Ent{[Paths.cmd_example_memory()], [], True{}, False{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [], True{}, True{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}], List.append(&2, Nat, Paths.cmd_example_memory(), [32n, 109n, 32n]))) == (Cmd.Runs{[Paths.cmd_example_memory(), Paths.cmd_example_model()], Nil{}}, Cmd.Kids{[Paths.cmd_example_memory(), Paths.cmd_example_model()], Nil{}}) : Cmd.Res & Cmd.Menu}

law command_named_premises_witness:
  {(cmd_named(cmd_example_alias_table(), [Paths.cmd_example_memory()], [109n]), Paths.cmd_lookup(cmd_example_alias_table(), [Paths.cmd_example_memory(), Paths.cmd_example_model()])) == (Some{Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}}, Some{Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}}) : Maybe<&2, Cmd.Ent> & Maybe<&2, Cmd.Ent>} & {(Bool.and(Paths.cmd_wf(cmd_example_alias_table()), Bool.and(cmd_cuts(Nil{}), Bool.and(cmd_cuts([32n]), cmd_blank([32n, 32n])))), cmd_blank(Paths.cmd_example_goal())) == (True{}, False{}) : Bool & Bool} & {(Cmd.menu(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n])), Cmd.menu(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_goal(), [32n, 120n, 32n]))) == (Cmd.Kids{[Paths.cmd_example_memory()], [1n, 2n]}, Cmd.Shut{}) : Cmd.Menu & Cmd.Menu}

law command_keys_premises_witness:
  {(cmd_below(cmd_example_alias_table(), Nil{}, [109n, 101n, 109n], Nil{}), (cmd_below(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n]), [109n, 111n], [Paths.cmd_example_memory()]), (cmd_below(cmd_example_alias_table(), List.append(&2, Nat, Paths.cmd_example_memory(), [32n]), [109n], [Paths.cmd_example_memory()]), (cmd_names(Paths.cmd_lower([109n, 111n]), Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}), (Paths.cmd_row(cmd_example_alias_table(), 0n, [Paths.cmd_example_memory()]), Paths.cmd_opens(Cmd.resolve(cmd_example_alias_table(), [103n, 111n, 97n, 108n, 32n, 120n]))))))) == (True{}, (True{}, (True{}, (False{}, (False{}, False{}))))) : Bool & (Bool & (Bool & (Bool & (Bool & Bool))))} & {(List.get(&2, Cmd.Ent, cmd_example_alias_table(), 2n), cmd_named(cmd_example_alias_table(), [Paths.cmd_example_memory()], [109n])) == (Some{Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}}, Some{Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_model()], [[109n]], True{}, True{}, False{}}}) : Maybe<&2, Cmd.Ent> & Maybe<&2, Cmd.Ent>} & {Cmd.resolve([Cmd.Ent{[Paths.cmd_example_memory()], [], False{}, False{}, False{}}, Cmd.Ent{[Paths.cmd_example_memory(), Paths.cmd_example_view()], [], True{}, True{}, False{}}], Paths.cmd_example_memory()) == Cmd.Opens{[Paths.cmd_example_memory()]} : Cmd.Res}

def cmd_key_bare(+t: List<&2, Cmd.Ent>, +line: List<&2, Nat>, k: Cmd.Press) -> Cmd.Out:
  match k:
    case Cmd.Tab{}:
      Cmd.Out{line, True{}, False{}}
    case Cmd.Enter{}:
      Paths.cmd_enter_bare(Cmd.resolve(t, line), line)

def cmd_key_kid(b: Bool, c: Cmd.Ent, +t: List<&2, Cmd.Ent>, +line: List<&2, Nat>, p: List<&2, Nat>, k: Cmd.Press) -> Cmd.Out:
  match b:
    case True{}:
      match k:
        case Cmd.Tab{}:
          Paths.cmd_tab(t, c)
        case Cmd.Enter{}:
          Paths.cmd_enter(t, c, p, line)
    case False{}:
      cmd_key_bare(t, line, k)

def cmd_key_row(m: Maybe<&2, Cmd.Ent>, +t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +line: List<&2, Nat>, p: List<&2, Nat>, k: Cmd.Press) -> Cmd.Out:
  match m:
    case None{}:
      cmd_key_bare(t, line, k)
    case Some{+c}:
      cmd_key_kid(Paths.cmd_is_kid(q, Paths.cmd_ent_path(c)), c, t, line, p, k)

def cmd_key_at(+t: List<&2, Cmd.Ent>, +q: List<&2, List<&2, Nat>>, +line: List<&2, Nat>, p: List<&2, Nat>, sel: Cmd.Sel, k: Cmd.Press) -> Cmd.Out:
  match sel:
    case Cmd.NoRow{}:
      cmd_key_bare(t, line, k)
    case Cmd.Row{i}:
      cmd_key_row(List.get(&2, Cmd.Ent, t, i), t, q, line, p, k)

law command_key_follows_menu:
  for +t: List<&2, Cmd.Ent>
  for +pre: List<&2, Nat>
  for +p: List<&2, Nat>
  for +q: List<&2, List<&2, Nat>>
  for +xs: List<&2, Nat>
  for +sel: Cmd.Sel
  for +k: Cmd.Press
  for word: {Paths.cmd_spaceless(p) == True{} : Bool}
  for kids: {Cmd.menu(t, List.append(&2, Nat, pre, 32n <> p)) == Cmd.Kids{q, xs} : Cmd.Menu}
  {Cmd.key(t, List.append(&2, Nat, pre, 32n <> p), sel, k) == cmd_key_at(t, q, List.append(&2, Nat, pre, 32n <> p), p, sel, k) : Cmd.Out}
