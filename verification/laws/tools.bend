import Base
import ../bend/ffi_tools.bend as FTl
import ../bend/tools.bend as Tl
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law roster_fixed:
  for es: List<&2, Tl.Ev>
  for +s: Tl.Sess
  {Tl.Sess.roster(Tl.run(es, s)) == Tl.Sess.roster(s) : List<&2, Nat>}

law roster_sent_fixed:
  for es: List<&2, Tl.Ev>
  for +r: List<&2, Nat>
  for d: List<&2, Nat>
  {Tl.all_eq(Tl.Sess.sent(Tl.run(es, Tl.Sess{r, d, Nil{}})), r) == True{} : Bool}

law dyn_reaches_joined:
  for +s: Tl.Sess
  for +t: Nat
  {Tl.dyn_call(Tl.step(s, Tl.Join{t}), t) == True{} : Bool}

law dyn_drops_quit:
  for +s: Tl.Sess
  for +t: Nat
  {Tl.dyn_call(Tl.step(s, Tl.Quit{t}), t) == False{} : Bool}

def tr_turns(es: List<&2, Tl.Ev>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Tl.Join{t}:
          tr_turns(rest)
        case Tl.Quit{t}:
          tr_turns(rest)
        case Tl.Turn{}:
          1n+tr_turns(rest)

def tr_copies(n: Nat, +r: List<&2, Nat>) -> List<&2, List<&2, Nat>>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      r <> tr_copies(m, r)

def tr_hit(b: Bool, v: Bool) -> Maybe<&2, Bool>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      None{}

def tr_says(e: Tl.Ev, +t: Nat) -> Maybe<&2, Bool>:
  match e:
    case Tl.Join{u}:
      tr_hit(Nat.is_eq(u, t), True{})
    case Tl.Quit{u}:
      tr_hit(Nat.is_eq(u, t), False{})
    case Tl.Turn{}:
      None{}

def tr_later(later: Maybe<&2, Bool>, here: Maybe<&2, Bool>) -> Maybe<&2, Bool>:
  match later:
    case Some{v}:
      Some{v}
    case None{}:
      here

def tr_last(es: List<&2, Tl.Ev>, +t: Nat) -> Maybe<&2, Bool>:
  match es:
    case Nil{}:
      None{}
    case e <> rest:
      tr_later(tr_last(rest, t), tr_says(e, t))

def tr_or(m: Maybe<&2, Bool>, b: Bool) -> Bool:
  match m:
    case Some{v}:
      v
    case None{}:
      b

law roster_sent_per_request:
  for es: List<&2, Tl.Ev>
  for +s: Tl.Sess
  {Tl.Sess.sent(Tl.run(es, s)) == List.append(&2, List<&2, Nat>, tr_copies(tr_turns(es), Tl.Sess.roster(s)), Tl.Sess.sent(s)) : List<&2, List<&2, Nat>>}

law dyn_reach_follows_last_event:
  for es: List<&2, Tl.Ev>
  for +s: Tl.Sess
  for +t: Nat
  {Tl.dyn_call(Tl.run(es, s), t) == tr_or(tr_last(es, t), Tl.dyn_call(s, t)) : Bool}

law schema_has_intent:
  for s: Tl.Schema
  {Tl.elem(Tl.Schema.params(Tl.build(s)), Tl.intent()) == True{} : Bool}

law schema_versioned:
  for s: Tl.Schema
  {Nat.is_le(1n, Tl.Schema.version(Tl.build(s))) == True{} : Bool}

law schema_keeps_params:
  for +s: Tl.Schema
  for +x: Nat
  for has: {Tl.elem(Tl.Schema.params(s), x) == True{} : Bool}
  {Tl.elem(Tl.Schema.params(Tl.build(s)), x) == True{} : Bool}

law schema_build_idempotent:
  for +s: Tl.Schema
  {Tl.build(Tl.build(s)) == Tl.build(s) : Tl.Schema}

law path_rejects_escape:
  for +segs: List<&2, Tl.Seg>
  for out: {Tl.stays(segs, 0n) == False{} : Bool}
  {Tl.resolve(segs) == None{} : Maybe<&2, List<&2, Nat>>}

law path_resolves_inside:
  for +segs: List<&2, Tl.Seg>
  for inside: {Tl.stays(segs, 0n) == True{} : Bool}
  {Maybe.is_some(&2, List<&2, Nat>, Tl.resolve(segs)) == True{} : Bool}

def tools_name_path(ns: List<&2, Nat>) -> List<&2, Tl.Seg>:
  match ns:
    case Nil{}:
      Nil{}
    case n <> rest:
      Tl.Name{n} <> tools_name_path(rest)

law path_up_cancels:
  for +pre: List<&2, Tl.Seg>
  for +n: Nat
  for +post: List<&2, Tl.Seg>
  {Tl.resolve(List.append(&2, Tl.Seg, pre, Tl.Name{n} <> Tl.Up{} <> post)) == Tl.resolve(List.append(&2, Tl.Seg, pre, post)) : Maybe<&2, List<&2, Nat>>}

law path_here_drops:
  for +pre: List<&2, Tl.Seg>
  for +post: List<&2, Tl.Seg>
  {Tl.resolve(List.append(&2, Tl.Seg, pre, Tl.Here{} <> post)) == Tl.resolve(List.append(&2, Tl.Seg, pre, post)) : Maybe<&2, List<&2, Nat>>}

law path_names_plain:
  for +ns: List<&2, Nat>
  {Tl.resolve(tools_name_path(ns)) == Some{List.reverse(&2, Nat, ns)} : Maybe<&2, List<&2, Nat>>}

law path_up_at_root:
  for +pre: List<&2, Tl.Seg>
  for +post: List<&2, Tl.Seg>
  for root: {Tl.resolve(pre) == Some{Nil{}} : Maybe<&2, List<&2, Nat>>}
  {Tl.resolve(List.append(&2, Tl.Seg, pre, Tl.Up{} <> post)) == None{} : Maybe<&2, List<&2, Nat>>}

law tools_ffi_request_round_trip:
  for +gs: List<&2, Tl.Seg>
  for +rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, FTl.codes(gs))), LawsBase.wire_nats_fit(FTl.codes(gs))) == True{} : Bool}
  {FTl.get_req(FTl.put_req(gs, rest)) == Wr.Got{gs, rest} : Wr.Dec<List<&2, Tl.Seg>>}

def tools_seg_code(g: Tl.Seg) -> Nat:
  match g:
    case Tl.Up{}:
      0n
    case Tl.Here{}:
      1n
    case Tl.Name{n}:
      2n+n

def tools_seg_codes(gs: List<&2, Tl.Seg>) -> List<&2, Nat>:
  match gs:
    case Nil{}:
      Nil{}
    case g <> rest:
      tools_seg_code(g) <> tools_seg_codes(rest)

def tools_spell_req(gs: List<&2, Tl.Seg>, rest: String) -> String:
  LawsBase.wire_spell_nats(tools_seg_codes(gs), rest)

def tools_req_fits(gs: List<&2, Tl.Seg>) -> Bool:
  +cs = tools_seg_codes(gs)
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, cs)), LawsBase.wire_nats_fit(cs))

def tools_spell_names(m: Maybe<&2, List<&2, Nat>>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{xs}:
      Wr.put_nat(1n, LawsBase.wire_spell_nats(xs, ""))

def tools_spell_answer(gs: List<&2, Tl.Seg>) -> String:
  tools_spell_names(Tl.resolve(gs))

law tools_ffi_answers_spelled:
  for +gs: List<&2, Tl.Seg>
  for fits: {tools_req_fits(gs) == True{} : Bool}
  {FTl.ffi(tools_spell_req(gs, "")) == tools_spell_answer(gs) : String}

law tools_ffi_left_over_spelled:
  for +gs: List<&2, Tl.Seg>
  for fits: {tools_req_fits(gs) == True{} : Bool}
  for +c: Char
  for +t: String
  {FTl.ffi(tools_spell_req(gs, SCon{c, t})) == Wr.err("tools: input left over") : String}

law tools_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTl.ffi(s)) == False{} : Bool}
  exs gs: List<&2, Tl.Seg>
  {(s, (tools_req_fits(gs), FTl.ffi(s))) == (tools_spell_req(gs, ""), (True{}, tools_spell_answer(gs))) : String & (Bool & String)}

law tools_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FTl.ffi(s), Wr.err("tools: malformed request")) == False{} : Bool}
  exs gs: List<&2, Tl.Seg>
  exs rest: String
  {(s, tools_req_fits(gs)) == (tools_spell_req(gs, rest), True{}) : String & Bool}

law tools_ffi_tags_example:
  {[FTl.ffi("3,2,0,4,"), FTl.ffi("1,0,"), FTl.ffi("1,1,"), FTl.ffi("0,"), FTl.ffi("2,2,3,"), FTl.ffi("3,2,0,0,"), FTl.ffi("2,2,"), FTl.ffi(""), FTl.ffi("1,1,x")] == ["1,1,2,", "0,", "1,0,", "1,0,", "1,2,1,0,", "0,", Wr.err("tools: malformed request"), Wr.err("tools: malformed request"), Wr.err("tools: input left over")] : List<&2, String>}

def tp_ups.name(u: Nat) -> Nat:
  match u:
    case 0n:
      0n
    case 1n+v:
      v

def tp_ups(segs: List<&2, Tl.Seg>) -> Nat:
  match segs:
    case Nil{}:
      0n
    case g <> rest:
      match g:
        case Tl.Name{n}:
          tp_ups.name(tp_ups(rest))
        case Tl.Up{}:
          1n+tp_ups(rest)
        case Tl.Here{}:
          tp_ups(rest)

def tp_names.name(n: Nat, u: Nat, ns: List<&2, Nat>) -> List<&2, Nat>:
  match u:
    case 0n:
      List.append(&2, Nat, ns, [n])
    case 1n+v:
      ns

def tp_names(segs: List<&2, Tl.Seg>) -> List<&2, Nat>:
  match segs:
    case Nil{}:
      Nil{}
    case g <> +rest:
      match g:
        case Tl.Name{n}:
          tp_names.name(n, tp_ups(rest), tp_names(rest))
        case Tl.Up{}:
          tp_names(rest)
        case Tl.Here{}:
          tp_names(rest)

def tp_resolve.at(u: Nat, ns: List<&2, Nat>) -> Maybe<&2, List<&2, Nat>>:
  match u:
    case 0n:
      Some{ns}
    case 1n+v:
      None{}

def tp_resolve(+segs: List<&2, Tl.Seg>) -> Maybe<&2, List<&2, Nat>>:
  tp_resolve.at(tp_ups(segs), tp_names(segs))

def tp_seg(c: Nat) -> Tl.Seg:
  match c:
    case 0n:
      Tl.Up{}
    case 1n:
      Tl.Here{}
    case 2n+n:
      Tl.Name{n}

def tp_segs(cs: List<&2, Nat>) -> List<&2, Tl.Seg>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> rest:
      tp_seg(c) <> tp_segs(rest)

def tp_reply(m: Maybe<&2, List<&2, Nat>>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{ns}:
      Wr.put_nat(1n, Wr.put_list(~Nat, ~Wr.put_nat, ns, ""))

def tp_malformed() -> String:
  SCon{'E', SCon{' ', "tools: malformed request"}}

def tp_left_over() -> String:
  SCon{'E', SCon{' ', "tools: input left over"}}

def tp_entry.end(whole: Bool, cs: List<&2, Nat>) -> String:
  match whole:
    case True{}:
      tp_reply(tp_resolve(tp_segs(cs)))
    case False{}:
      tp_left_over()

def tp_entry.read(r: Wr.Dec<List<&2, Nat>>) -> String:
  match r:
    case Wr.Got{cs, s}:
      tp_entry.end(Wr.end(s), cs)
    case Wr.Bad{}:
      tp_malformed()

def tp_entry(s: String) -> String:
  tp_entry.read(Wr.get_list(~Nat, ~Wr.get_nat, s))

law path_resolve_spec:
  for +segs: List<&2, Tl.Seg>
  {Tl.resolve(segs) == tp_resolve(segs) : Maybe<&2, List<&2, Nat>>}

law tools_ffi_exact:
  for +s: String
  {FTl.ffi(s) == tp_entry(s) : String}

law tools_ffi_example:
  {[FTl.ffi("4,2,3,0,4,"), FTl.ffi("2,0,2,"), FTl.ffi("0,"), FTl.ffi("1,1,x"), FTl.ffi("1,")] == ["1,2,2,0,", "0,", "1,0,", tp_left_over(), tp_malformed()] : List<&2, String>}

law elem_finds_a_member:
  for +pre: List<&2, Nat>
  for +c: Nat
  for +post: List<&2, Nat>
  {Tl.elem(List.append(&2, Nat, pre, c <> post), c) == True{} : Bool}

law elem_only_members:
  for +xs: List<&2, Nat>
  for +c: Nat
  for has: {Tl.elem(xs, c) == True{} : Bool}
  exs pre: List<&2, Nat>
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, c <> post) : List<&2, Nat>}

law step_holds_every_part:
  for +pre: List<&2, List<&2, Nat>>
  for +p: List<&2, Nat>
  for +post: List<&2, List<&2, Nat>>
  for +c: Nat
  for has: {Tl.elem(p, c) == True{} : Bool}
  {Tl.elem(Tl.join(List.append(&2, List<&2, Nat>, pre, p <> post)), c) == True{} : Bool}

def tools_some_has(xs: List<&2, List<&2, Nat>>, +c: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Tl.elem(x, c), tools_some_has(rest, c))

law step_holds_only_its_parts:
  for +xs: List<&2, List<&2, Nat>>
  for +c: Nat
  for has: {Tl.elem(Tl.join(xs), c) == True{} : Bool}
  {tools_some_has(xs, c) == True{} : Bool}

def tools_some_secret(ps: List<&2, Tl.Part>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> rest:
      match p:
        case Tl.Part{o, s}:
          Bool.or(s, tools_some_secret(rest))

law secret_needs_a_secret_path:
  for +ps: List<&2, Tl.Part>
  for has: {Tl.elem(Tl.join(Tl.parts.effs(ps)), 6n) == True{} : Bool}
  {tools_some_secret(ps) == True{} : Bool}

law secret_path_gives_secret:
  for +pre: List<&2, Tl.Part>
  for +o: List<&2, Nat>
  for +post: List<&2, Tl.Part>
  {Tl.elem(Tl.join(Tl.parts.effs(List.append(&2, Tl.Part, pre, Tl.Part{o, True{}} <> post))), 6n) == True{} : Bool}

def tr_keep(hit: Bool, y: Nat, ys: List<&2, Nat>) -> List<&2, Nat>:
  match hit:
    case True{}:
      ys
    case False{}:
      y <> ys

def tr_drop(ds: List<&2, Nat>, +t: Nat) -> List<&2, Nat>:
  match ds:
    case Nil{}:
      Nil{}
    case +y <> rest:
      tr_keep(Nat.is_eq(y, t), y, tr_drop(rest, t))

def tr_step(s: Tl.Sess, e: Tl.Ev) -> Tl.Sess:
  match s:
    case Tl.Sess{+r, d, x}:
      match e:
        case Tl.Join{t}:
          Tl.Sess{r, t <> d, x}
        case Tl.Quit{t}:
          Tl.Sess{r, tr_drop(d, t), x}
        case Tl.Turn{}:
          Tl.Sess{r, d, r <> x}

law roster_step_spec:
  for +s: Tl.Sess
  for +e: Tl.Ev
  {Tl.step(s, e) == tr_step(s, e) : Tl.Sess}

def tr_run(es: List<&2, Tl.Ev>, s: Tl.Sess) -> Tl.Sess:
  match es:
    case Nil{}:
      s
    case e <> rest:
      tr_run(rest, tr_step(s, e))

law roster_run_spec:
  for +es: List<&2, Tl.Ev>
  for +s: Tl.Sess
  {Tl.run(es, s) == tr_run(es, s) : Tl.Sess}
