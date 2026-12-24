import Base
import ../bend/director.bend as Dr
import ../bend/ffi_tree.bend as Ft
import ../bend/tree.bend as Tr
import ../bend/wire.bend as Wr
import ../spec/durable/tree.bend as TS
import ./base.bend as LawsBase

law tree_apply_sound:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for r: Tr.Rec
  {Tr.sound(Tr.apply(t, r)) == True{} : Bool}

law tree_replay_sound:
  for rs: List<&2, Tr.Rec>
  {Tr.sound(Tr.replay(rs)) == True{} : Bool}

law tree_rewind_reaches:
  for +a: List<&2, Tr.Ent>
  for +b: List<&2, Tr.Ent>
  for ga: {Tr.sound(a) == True{} : Bool}
  for gb: {Tr.sound(b) == True{} : Bool}
  {Tr.apply(a, Tr.Rewind{Tr.diff(a, b)}) == b : List<&2, Tr.Ent>}

law tree_rewind_still:
  for +a: List<&2, Tr.Ent>
  for ga: {Tr.sorted(a) == True{} : Bool}
  {Tr.diff(a, a) == Nil{} : List<&2, Tr.Op>}

law tree_rewind_minimal:
  for +a: List<&2, Tr.Ent>
  for +b: List<&2, Tr.Ent>
  for ga: {Tr.sorted(a) == True{} : Bool}
  for gb: {Tr.sorted(b) == True{} : Bool}
  {Tr.changed(a, b, Tr.diff(a, b)) == True{} : Bool}

law tree_delete_removes:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for +x: Nat
  {Tr.has(Tr.apply(t, Tr.Do{Tr.Del{x}}), x) == False{} : Bool}

law tree_delete_only_below:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for +x: Nat
  {Tr.only_below(t, x, Tr.apply(t, Tr.Do{Tr.Del{x}})) == True{} : Bool}

law tree_delete_within:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for +x: Nat
  {Tr.within(Tr.apply(t, Tr.Do{Tr.Del{x}}), t) == True{} : Bool}

law tree_put_sets:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for +k: Nat
  for +p: Nat
  for +v: Nat
  for fits: {Tr.ok(t, k, p) == True{} : Bool}
  {Tr.get(Tr.apply(t, Tr.Do{Tr.Put{k, p, v}}), k) == Some{Tr.Ent{k, p, v}} : Maybe<&2, Tr.Ent>}

law tree_put_keeps_others:
  for +t: List<&2, Tr.Ent>
  for good: {Tr.sound(t) == True{} : Bool}
  for +k: Nat
  for +p: Nat
  for +v: Nat
  for +x: Nat
  for other: {Nat.is_eq(x, k) == False{} : Bool}
  {Tr.get(Tr.apply(t, Tr.Do{Tr.Put{k, p, v}}), x) == Tr.get(t, x) : Maybe<&2, Tr.Ent>}

def tree.lost.at(held: Bool, k: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match held:
    case True{}:
      rest
    case False{}:
      k <> rest

def tree.lost(a: List<&2, Tr.Ent>, +b: List<&2, Tr.Ent>) -> List<&2, Nat>:
  match a:
    case Nil{}:
      Nil{}
    case +e <> rest:
      tree.lost.at(Tr.has(b, Tr.Ent.k(e)), Tr.Ent.k(e), tree.lost(rest, b))

def tree.took(good: Bool) -> Tr.Ans:
  match good:
    case True{}:
      Tr.Took{}
    case False{}:
      Tr.Kept{}

def tree.answer(+t: List<&2, Tr.Ent>, r: Tr.Rec) -> Tr.Ans:
  match r:
    case Tr.Do{o}:
      match o:
        case Tr.Put{+k, +p, v}:
          tree.took(Tr.ok(t, k, p))
        case Tr.Del{x}:
          match x:
            case 0n:
              Tr.Kept{}
            case 1n++y:
              Tr.Cut{tree.lost(t, Tr.prune(t, 1n+y))}
    case Tr.Rewind{ops}:
      tree.took(Tr.sound(Tr.patch(ops, t)))

def tree.stop.at(held: Bool, k: Nat, rest: List<&2, Tr.Eff>) -> List<&2, Tr.Eff>:
  match held:
    case True{}:
      rest
    case False{}:
      Tr.Stop{k} <> rest

def tree.stops(now: List<&2, Tr.Ent>, +tgt: List<&2, Tr.Ent>) -> List<&2, Tr.Eff>:
  match now:
    case Nil{}:
      Nil{}
    case +e <> rest:
      tree.stop.at(TS.has(tgt, TS.key(e)), TS.key(e), tree.stops(rest, tgt))

def tree.start.at(same: Bool, held: Bool, k: Nat, rest: List<&2, Tr.Eff>) -> List<&2, Tr.Eff>:
  match same:
    case True{}:
      rest
    case False{}:
      match held:
        case True{}:
          Tr.Restore{k} <> rest
        case False{}:
          Tr.Start{k} <> rest

def tree.starts(+now: List<&2, Tr.Ent>, tgt: List<&2, Tr.Ent>) -> List<&2, Tr.Eff>:
  match tgt:
    case Nil{}:
      Nil{}
    case +e <> rest:
      tree.start.at(TS.same(TS.get(now, TS.key(e)), e), TS.has(now, TS.key(e)), TS.key(e), tree.starts(now, rest))

def tree.plan(+now: List<&2, Tr.Ent>, +tgt: List<&2, Tr.Ent>) -> List<&2, Tr.Eff>:
  List.append(&2, Tr.Eff, tree.stops(now, tgt), tree.starts(now, tgt))

def tree.asks(qs: List<&2, Tr.Ask>, s: Tr.St) -> Tr.St:
  match qs:
    case Nil{}:
      s
    case q <> rest:
      tree.asks(rest, Pair.fst(Tr.St, Tr.Ans, Tr.core.step(s, q)))

def tree.notes(qs: List<&2, Tr.Ask>) -> List<&2, Tr.Rec>:
  match qs:
    case Nil{}:
      Nil{}
    case q <> rest:
      match q:
        case Tr.Note{r}:
          r <> tree.notes(rest)
        case Tr.Plan{n}:
          tree.notes(rest)
        case Tr.Snap{n}:
          tree.notes(rest)

def tree.catch_up(a: Tr.Ans, post: List<&2, Tr.Rec>) -> Maybe<&2, List<&2, Tr.Ent>>:
  match a:
    case Tr.Kept{}:
      None{}
    case Tr.Took{}:
      None{}
    case Tr.Cut{ks}:
      None{}
    case Tr.Effects{es}:
      None{}
    case Tr.Nodes{es}:
      Some{Tr.go(post, es)}

law tree_core_tree:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  {Tr.KMap.read(Tr.St.m(Tr.core.feed(hs, rs))) == Tr.replay(rs) : List<&2, Tr.Ent>}

law tree_core_answer:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +r: Tr.Rec
  {Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, rs), Tr.Note{r})) == tree.answer(Tr.replay(rs), r) : Tr.Ans}

law tree_core_questions_keep:
  for +hs: List<&2, Nat>
  for +qs: List<&2, Tr.Ask>
  for +q: Tr.Ask
  {Pair.snd(Tr.St, Tr.Ans, Tr.core.step(tree.asks(qs, Tr.core.start(hs)), q)) == Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, tree.notes(qs)), q)) : Tr.Ans}

law tree_core_plan:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +n: Nat
  {Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, rs), Tr.Plan{n})) == Tr.Effects{tree.plan(Tr.replay(rs), Tr.replay(List.take(&2, Tr.Rec, rs, n)))} : Tr.Ans}

law tree_core_snap:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +n: Nat
  {Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, rs), Tr.Snap{n})) == Tr.Nodes{Tr.replay(List.take(&2, Tr.Rec, rs, n))} : Tr.Ans}

law tree_snapshot_catches_up:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +n: Nat
  {tree.catch_up(Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, rs), Tr.Snap{n})), List.drop(&2, Tr.Rec, rs, n)) == Some{Tr.KMap.read(Tr.St.m(Tr.core.feed(hs, rs)))} : Maybe<&2, List<&2, Tr.Ent>>}

law dir_encode_sound:
  for +s: List<&2, Dr.Layer>
  {Tr.sound(Dr.encode(s)) == True{} : Bool}

law dir_rewind_restores:
  for +a: List<&2, Tr.Ent>
  for +s: List<&2, Dr.Layer>
  for good: {Tr.sound(a) == True{} : Bool}
  {Dr.decode(Tr.apply(a, Tr.Rewind{Tr.diff(a, Dr.encode(s))})) == s : List<&2, Dr.Layer>}

def tree.op_fits(o: Tr.Op) -> Bool:
  match o:
    case Tr.Put{k, p, v}:
      Bool.and(LawsBase.wire_fits(k), Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(v)))
    case Tr.Del{k}:
      LawsBase.wire_fits(k)

def tree.ops_fit(ops: List<&2, Tr.Op>) -> Bool:
  match ops:
    case Nil{}:
      True{}
    case o <> rest:
      Bool.and(tree.op_fits(o), tree.ops_fit(rest))

def tree.ask_fits(q: Tr.Ask) -> Bool:
  match q:
    case Tr.Note{r}:
      match r:
        case Tr.Do{o}:
          tree.op_fits(o)
        case Tr.Rewind{+ops}:
          Bool.and(LawsBase.wire_fits(List.length(&2, Tr.Op, ops)), tree.ops_fit(ops))
    case Tr.Plan{n}:
      LawsBase.wire_fits(n)
    case Tr.Snap{n}:
      LawsBase.wire_fits(n)

law tree_ffi_ask_round_trip:
  for q: Tr.Ask
  for +rest: String
  for h: {tree.ask_fits(q) == True{} : Bool}
  {Ft.get_ask(Ft.put_ask(q, rest)) == Wr.Got{q, rest} : Wr.Dec<Tr.Ask>}

law tree_ffi_open:
  for +hs: List<&2, Nat>
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs)) == True{} : Bool}
  {Ft.open(Wr.put_list(~Nat, ~Wr.put_nat, hs, "")) == (Ft.Live{Tr.core.start(hs)}, "") : Ft.St & String}

law tree_ffi_open_left_over:
  for +hs: List<&2, Nat>
  for fits: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs)) == True{} : Bool}
  for +c: Char
  for +t: String
  {Ft.open(Wr.put_list(~Nat, ~Wr.put_nat, hs, SCon{c, t})) == (Ft.Shut{}, Wr.err("tree: input left after the halves")) : Ft.St & String}

law tree_ffi_open_reads_only_halves:
  for +input: String
  for ok: {LawsBase.wire_opens_err(Pair.snd(Ft.St, String, Ft.open(input))) == False{} : Bool}
  exs hs: List<&2, Nat>
  {(input, (Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs)), Ft.open(input))) == (Wr.put_list(~Nat, ~Wr.put_nat, hs, ""), (True{}, (Ft.Live{Tr.core.start(hs)}, ""))) : String & (Bool & (Ft.St & String))}

law tree_ffi_open_malformed_unless_halves:
  for +input: String
  for other: {String.eq(Pair.snd(Ft.St, String, Ft.open(input)), Wr.err("tree: malformed halves")) == False{} : Bool}
  exs hs: List<&2, Nat>
  exs rest: String
  {(input, Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs))) == (Wr.put_list(~Nat, ~Wr.put_nat, hs, rest), True{}) : String & Bool}

def tree.trace(ins: List<&2, String>, p: Ft.St & String) -> List<&2, String>:
  match ins:
    case Nil{}:
      [Pair.snd(Ft.St, String, p)]
    case i <> rest:
      (s, a) = p
      a <> tree.trace(rest, Ft.step(s, i))

def tree.refusals(ins: List<&2, String>) -> List<&2, String>:
  match ins:
    case Nil{}:
      Nil{}
    case i <> rest:
      Wr.err("tree: the open was refused") <> tree.refusals(rest)

law tree_ffi_refused_stays:
  for +input: String
  for bad: {LawsBase.wire_opens_err(Pair.snd(Ft.St, String, Ft.open(input))) == True{} : Bool}
  for +ins: List<&2, String>
  {tree.trace(ins, Ft.open(input)) == Pair.snd(Ft.St, String, Ft.open(input)) <> tree.refusals(ins) : List<&2, String>}

law tree_ffi_fits_exists:
  exs q: Tr.Ask
  exs hs: List<&2, Nat>
  {Bool.and(tree.ask_fits(q), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, hs)), LawsBase.wire_nats_fit(hs))) == True{} : Bool}

law tree_ffi_journal_example:
  {tree.trace(["0,0,0,1,0,0,", "0,0,0,2,1,1,", "0,0,0,3,2,2,", "0,0,0,4,9,3,", "0,0,0,2,1,4,", "0,0,0,2,1,1,", "1,2,", "0,0,1,2,", "0,1,2,1,1,0,5,0,5,", "2,3,", "1,3,", "2,8,"], Ft.open("3,4,2,1,")) == ["", "1,", "1,", "1,", "0,", "1,", "1,", "3,1,1,3,", "2,2,2,3,", "1,", "4,3,1,0,0,2,1,1,3,2,2,", "3,4,1,5,0,1,0,2,0,3,", "4,1,5,0,5,"] : List<&2, String>}

def tree.spell_op(o: Tr.Op, rest: String) -> String:
  match o:
    case Tr.Put{k, p, v}:
      Wr.put_nat(0n, Wr.put_nat(k, Wr.put_nat(p, Wr.put_nat(v, rest))))
    case Tr.Del{k}:
      Wr.put_nat(1n, Wr.put_nat(k, rest))

def tree.spell_ops(ops: List<&2, Tr.Op>, rest: String) -> String:
  match ops:
    case Nil{}:
      rest
    case o <> more:
      tree.spell_op(o, tree.spell_ops(more, rest))

def tree.spell_ask(q: Tr.Ask, rest: String) -> String:
  match q:
    case Tr.Note{r}:
      match r:
        case Tr.Do{o}:
          Wr.put_nat(0n, Wr.put_nat(0n, tree.spell_op(o, rest)))
        case Tr.Rewind{+ops}:
          Wr.put_nat(0n, Wr.put_nat(1n, Wr.put_nat(List.length(&2, Tr.Op, ops), tree.spell_ops(ops, rest))))
    case Tr.Plan{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))
    case Tr.Snap{n}:
      Wr.put_nat(2n, Wr.put_nat(n, rest))

def tree.spell_eff(e: Tr.Eff, rest: String) -> String:
  match e:
    case Tr.Start{k}:
      Wr.put_nat(0n, Wr.put_nat(k, rest))
    case Tr.Stop{k}:
      Wr.put_nat(1n, Wr.put_nat(k, rest))
    case Tr.Restore{k}:
      Wr.put_nat(2n, Wr.put_nat(k, rest))

def tree.spell_effs(es: List<&2, Tr.Eff>, rest: String) -> String:
  match es:
    case Nil{}:
      rest
    case e <> more:
      tree.spell_eff(e, tree.spell_effs(more, rest))

def tree.spell_ent(e: Tr.Ent, rest: String) -> String:
  match e:
    case Tr.Ent{k, p, v}:
      Wr.put_nat(k, Wr.put_nat(p, Wr.put_nat(v, rest)))

def tree.spell_ents(es: List<&2, Tr.Ent>, rest: String) -> String:
  match es:
    case Nil{}:
      rest
    case e <> more:
      tree.spell_ent(e, tree.spell_ents(more, rest))

def tree.spell_ans(a: Tr.Ans, rest: String) -> String:
  match a:
    case Tr.Kept{}:
      Wr.put_nat(0n, rest)
    case Tr.Took{}:
      Wr.put_nat(1n, rest)
    case Tr.Cut{ks}:
      Wr.put_nat(2n, LawsBase.wire_spell_nats(ks, rest))
    case Tr.Effects{+es}:
      Wr.put_nat(3n, Wr.put_nat(List.length(&2, Tr.Eff, es), tree.spell_effs(es, rest)))
    case Tr.Nodes{+es}:
      Wr.put_nat(4n, Wr.put_nat(List.length(&2, Tr.Ent, es), tree.spell_ents(es, rest)))

law tree_ffi_answers_spelled:
  for +s: Tr.St
  for +q: Tr.Ask
  for fits: {tree.ask_fits(q) == True{} : Bool}
  {Ft.step(Ft.Live{s}, tree.spell_ask(q, "")) == (Ft.Live{Pair.fst(Tr.St, Tr.Ans, Tr.core.step(s, q))}, tree.spell_ans(Pair.snd(Tr.St, Tr.Ans, Tr.core.step(s, q)), "")) : Ft.St & String}

law tree_ffi_left_over_spelled:
  for +s: Tr.St
  for +q: Tr.Ask
  for fits: {tree.ask_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {Ft.step(Ft.Live{s}, tree.spell_ask(q, SCon{c, t})) == (Ft.Live{s}, Wr.err("tree: input left after the ask")) : Ft.St & String}

law tree_ffi_unknown_ask:
  for +s: Tr.St
  for +n: Nat
  for +rest: String
  {Ft.step(Ft.Live{s}, Wr.put_nat(3n+n, rest)) == (Ft.Live{s}, Wr.err("tree: malformed ask")) : Ft.St & String}

law tree_ffi_unknown_record:
  for +s: Tr.St
  for +n: Nat
  for +rest: String
  {Ft.step(Ft.Live{s}, Wr.put_nat(0n, Wr.put_nat(2n+n, rest))) == (Ft.Live{s}, Wr.err("tree: malformed ask")) : Ft.St & String}

law tree_ffi_unknown_op:
  for +s: Tr.St
  for +n: Nat
  for +rest: String
  {Ft.step(Ft.Live{s}, Wr.put_nat(0n, Wr.put_nat(0n, Wr.put_nat(2n+n, rest)))) == (Ft.Live{s}, Wr.err("tree: malformed ask")) : Ft.St & String}

law tree_ffi_unknown_rewind_op:
  for +s: Tr.St
  for +m: Nat
  for +n: Nat
  for +rest: String
  {Ft.step(Ft.Live{s}, Wr.put_nat(0n, Wr.put_nat(1n, Wr.put_nat(1n+m, Wr.put_nat(2n+n, rest))))) == (Ft.Live{s}, Wr.err("tree: malformed ask")) : Ft.St & String}

law tree_ffi_reads_only_asks:
  for +s: Tr.St
  for +input: String
  for ok: {LawsBase.wire_opens_err(Pair.snd(Ft.St, String, Ft.step(Ft.Live{s}, input))) == False{} : Bool}
  exs q: Tr.Ask
  {(input, (tree.ask_fits(q), Ft.step(Ft.Live{s}, input))) == (tree.spell_ask(q, ""), (True{}, (Ft.Live{Pair.fst(Tr.St, Tr.Ans, Tr.core.step(s, q))}, tree.spell_ans(Pair.snd(Tr.St, Tr.Ans, Tr.core.step(s, q)), "")))) : String & (Bool & (Ft.St & String))}

law tree_ffi_malformed_unless_ask:
  for +s: Tr.St
  for +input: String
  for other: {String.eq(Pair.snd(Ft.St, String, Ft.step(Ft.Live{s}, input)), Wr.err("tree: malformed ask")) == False{} : Bool}
  exs q: Tr.Ask
  exs rest: String
  {(input, tree.ask_fits(q)) == (tree.spell_ask(q, rest), True{}) : String & Bool}

law tree_ffi_error_keeps:
  for +s: Tr.St
  for +input: String
  for bad: {LawsBase.wire_opens_err(Pair.snd(Ft.St, String, Ft.step(Ft.Live{s}, input))) == True{} : Bool}
  {Pair.fst(Ft.St, String, Ft.step(Ft.Live{s}, input)) == Ft.Live{s} : Ft.St}

law tree_ffi_tags_example:
  {[Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "0,0,0,1,0,7,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "0,0,1,0,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "0,0,1,1,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "0,0,0,2,0,3,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "0,0,0,2,5,3,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "0,1,1,1,1,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "1,0,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.feed([1n], [Tr.Do{Tr.Put{1n, 0n, 7n}}])}, "2,1,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "3,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "0,2,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "0,0,2,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "0,1,1,2,")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "")), Pair.snd(Ft.St, String, Ft.step(Ft.Live{Tr.core.start([1n])}, "1,4,x")), Pair.snd(Ft.St, String, Ft.open("2,2,1,")), Pair.snd(Ft.St, String, Ft.open("2,2,")), Pair.snd(Ft.St, String, Ft.open("0,x"))] == ["1,", "0,", "2,1,1,", "1,", "0,", "1,", "3,1,1,1,", "4,1,1,0,7,", Wr.err("tree: malformed ask"), Wr.err("tree: malformed ask"), Wr.err("tree: malformed ask"), Wr.err("tree: malformed ask"), Wr.err("tree: malformed ask"), Wr.err("tree: input left after the ask"), "", Wr.err("tree: malformed halves"), Wr.err("tree: input left after the halves")] : List<&2, String>}

law tree_replay_spec:
  for +rs: List<&2, Tr.Rec>
  {Tr.replay(rs) == TS.replay(rs) : List<&2, Tr.Ent>}

law tree_spec_example:
  {TS.replay([Tr.Do{Tr.Put{2n, 0n, 7n}}, Tr.Do{Tr.Put{5n, 2n, 1n}}, Tr.Do{Tr.Put{3n, 0n, 4n}}, Tr.Do{Tr.Put{9n, 5n, 4n}}, Tr.Do{Tr.Del{2n}}, Tr.Do{Tr.Put{4n, 9n, 1n}}, Tr.Rewind{[Tr.Put{6n, 3n, 2n}, Tr.Del{3n}]}, Tr.Rewind{[Tr.Put{6n, 3n, 2n}]}]) == [Tr.Ent{3n, 0n, 4n}, Tr.Ent{6n, 3n, 2n}] : List<&2, Tr.Ent>} &
  {TS.answer(TS.replay([Tr.Do{Tr.Put{2n, 0n, 7n}}, Tr.Do{Tr.Put{5n, 2n, 1n}}, Tr.Do{Tr.Put{3n, 0n, 4n}}, Tr.Do{Tr.Put{9n, 5n, 4n}}]), Tr.Do{Tr.Del{2n}}) == Tr.Cut{[2n, 5n, 9n]} : Tr.Ans} &
  {TS.diff([Tr.Ent{2n, 0n, 1n}, Tr.Ent{3n, 0n, 1n}], [Tr.Ent{3n, 0n, 2n}, Tr.Ent{4n, 3n, 1n}]) == [Tr.Del{2n}, Tr.Put{3n, 0n, 2n}, Tr.Put{4n, 3n, 1n}] : List<&2, Tr.Op>}

def ts_step(+hs: List<&2, Nat>, +rs: List<&2, Tr.Rec>, q: Tr.Ask) -> Ft.St & String:
  match q:
    case Tr.Note{+r}:
      (Ft.Live{Tr.core.feed(hs, List.append(&2, Tr.Rec, rs, [r]))}, tree.spell_ans(TS.answer(TS.replay(rs), r), ""))
    case Tr.Plan{+n}:
      +now = TS.replay(rs)
      (Ft.Live{Tr.core.feed(hs, rs)}, tree.spell_ans(Tr.Effects{TS.effects(TS.diff(now, TS.replay(List.take(&2, Tr.Rec, rs, n))), now)}, ""))
    case Tr.Snap{+n}:
      (Ft.Live{Tr.core.feed(hs, rs)}, tree.spell_ans(Tr.Nodes{TS.replay(List.take(&2, Tr.Rec, rs, n))}, ""))

law tree_ffi_step_spec:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +q: Tr.Ask
  for fits: {tree.ask_fits(q) == True{} : Bool}
  {Ft.step(Ft.Live{Tr.core.feed(hs, rs)}, tree.spell_ask(q, "")) == ts_step(hs, rs, q) : Ft.St & String}

law tree_diff_spec:
  for +a: List<&2, Tr.Ent>
  for +b: List<&2, Tr.Ent>
  {Tr.diff(a, b) == TS.diff(a, b) : List<&2, Tr.Op>}

def tree.effect(held: Bool, k: Nat) -> Tr.Eff:
  match held:
    case True{}:
      Tr.Restore{k}
    case False{}:
      Tr.Start{k}

def tree.effects(ops: List<&2, Tr.Op>, +t: List<&2, Tr.Ent>) -> List<&2, Tr.Eff>:
  match ops:
    case Nil{}:
      Nil{}
    case o <> rest:
      match o:
        case Tr.Del{k}:
          Tr.Stop{k} <> tree.effects(rest, t)
        case Tr.Put{+k, p, v}:
          tree.effect(Tr.has(t, k), k) <> tree.effects(rest, t)

law tree_core_plan_orig:
  for +hs: List<&2, Nat>
  for +rs: List<&2, Tr.Rec>
  for +n: Nat
  {Pair.snd(Tr.St, Tr.Ans, Tr.core.step(Tr.core.feed(hs, rs), Tr.Plan{n})) == Tr.Effects{tree.effects(Tr.diff(Tr.replay(rs), Tr.replay(List.take(&2, Tr.Rec, rs, n))), Tr.replay(rs))} : Tr.Ans}
