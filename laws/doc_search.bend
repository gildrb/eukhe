import Base
import ../bend/doc_search.bend as Sr
import ../bend/ffi_doc_search.bend as FDs
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law grep_accounts_every_file:
  for +es: List<&2, Sr.Ent>
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  {Sr.Count.total(Sr.account(Sr.run(es, p, s, k, rem, n))) == List.length(&2, Sr.Ent, es) : Nat}

law grep_notes_every_gap:
  for +os: List<&2, Sr.Out>
  for +t: Sr.Note
  {Sr.noted(t, os) == Bool.not(Nat.is_eq(Sr.Note.count(Sr.account(os), t), 0n)) : Bool}

law grep_notes_every_cut:
  for +pre: List<&2, Sr.Out>
  for +i: Nat
  for +pa: Bool
  for +post: List<&2, Sr.Out>
  {Sr.mem(i, Sr.cuts(List.append(&2, Sr.Out, pre, Sr.Out{i, Sr.Shown{}, True{}, pa} <> post))) == True{} : Bool}

law continuation_progresses:
  for +ps: List<&2, Nat>
  for +s: Nat
  for +k: Nat
  for +c: Nat
  for h: {Sr.next(ps, s, k) == Some{c} : Maybe<&2, Nat>}
  {List.is_empty(&2, Nat, Sr.page(ps, c, k)) == False{} : Bool}

law continuation_contiguous:
  for +ps: List<&2, Nat>
  for +s: Nat
  for +k: Nat
  for +c: Nat
  for h: {Sr.next(ps, s, k) == Some{c} : Maybe<&2, Nat>}
  exs rest: List<&2, Nat>
  {List.append(&2, Nat, Sr.page(ps, s, k), List.append(&2, Nat, Sr.page(ps, c, k), rest)) == List.drop(&2, Nat, ps, s) : List<&2, Nat>}

law continuation_disjoint:
  for +ps: List<&2, Nat>
  for +s: Nat
  for +k: Nat
  for +c: Nat
  for +x: Nat
  for h: {Sr.next(ps, s, k) == Some{c} : Maybe<&2, Nat>}
  for nd: {Sr.nodup(ps) == True{} : Bool}
  {Bool.and(Sr.mem(x, Sr.page(ps, s, k)), Sr.mem(x, Sr.page(ps, c, k))) == False{} : Bool}

def ds_some_if(b: Bool, c: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{c}
    case False{}:
      None{}

def ds_more(+n: Nat, +s: Nat, +k: Nat) -> Maybe<&2, Nat>:
  ds_some_if(Bool.and(Nat.is_lt(0n, k), Nat.is_lt(Nat.add(s, k), n)), Nat.add(s, k))

law page_window:
  for +ps: List<&2, Nat>
  for +s: Nat
  for +k: Nat
  {List.append(&2, Nat, List.take(&2, Nat, ps, s), List.append(&2, Nat, Sr.page(ps, s, k), List.drop(&2, Nat, ps, Nat.add(s, k)))) == ps : List<&2, Nat>} & {List.length(&2, Nat, Sr.page(ps, s, k)) == Nat.min(k, Nat.sub(List.length(&2, Nat, ps), s)) : Nat}

law next_is_more:
  for +ps: List<&2, Nat>
  for +s: Nat
  for +k: Nat
  {Sr.next(ps, s, k) == ds_more(List.length(&2, Nat, ps), s, k) : Maybe<&2, Nat>}

law past_is_beyond:
  for +ps: List<&2, Nat>
  for +s: Nat
  {Sr.past(ps, s) == Bool.and(Nat.is_lt(0n, List.length(&2, Nat, ps)), Nat.is_le(List.length(&2, Nat, ps), s)) : Bool}

law upto_numbers:
  for +t: Nat
  for +j: Nat
  for h: {Nat.is_lt(j, t) == True{} : Bool}
  {(List.length(&2, Nat, Sr.upto(t)), List.get(&2, Nat, Sr.upto(t), j)) == (t, Some{j}) : Nat & Maybe<&2, Nat>}

def ds_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def ds_sum(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      Nat.add(x, ds_sum(t))

def ds_on_page(b: Bool) -> Sr.Class:
  match b:
    case True{}:
      Sr.Shown{}
    case False{}:
      Sr.PagedOut{}

def ds_matching(c: Sr.Class) -> Bool:
  match c:
    case Sr.NoMatch{}:
      False{}
    case Sr.Shown{}:
      True{}
    case Sr.PagedOut{}:
      True{}
    case Sr.Unsearched{}:
      False{}
    case Sr.Skipped{w}:
      False{}

def ds_matched(os: List<&2, Sr.Out>) -> Nat:
  match os:
    case Nil{}:
      0n
    case o <> t:
      match o:
        case Sr.Out{i, c, cut, pa}:
          Nat.add(ds_bit(ds_matching(c)), ds_matched(t))

law grep_kept_caps:
  for +i: Nat
  for +h: Nat
  for +big: Bool
  for +w: Sr.Reason
  for +f: Sr.Form
  for +p: Nat
  for +rem: Nat
  {Bool.and(Nat.is_le(Sr.kept(Sr.Ent{i, Sr.Opened{h, big}}, p, rem), h), Bool.and(Nat.is_le(Sr.kept(Sr.Ent{i, Sr.Opened{h, big}}, p, rem), p), Nat.is_le(Sr.kept(Sr.Ent{i, Sr.Opened{h, big}}, p, rem), rem))) == True{} : Bool} & {(Sr.kept(Sr.Ent{i, Sr.Skip{w}}, p, rem), Nat.add(Sr.kept(Sr.Ent{i, f}, p, rem), Sr.left(Sr.Ent{i, f}, p, rem))) == (0n, rem) : Nat & Nat}

law grep_kept_most:
  for +i: Nat
  for +h: Nat
  for +big: Bool
  for +p: Nat
  for +rem: Nat
  for +x: Nat
  for hx: {Bool.and(Nat.is_le(x, h), Bool.and(Nat.is_le(x, p), Nat.is_le(x, rem))) == True{} : Bool}
  {Nat.is_le(x, Sr.kept(Sr.Ent{i, Sr.Opened{h, big}}, p, rem)) == True{} : Bool}

law grep_opened_class:
  for +i: Nat
  for +h: Nat
  for +g: Nat
  for +big: Bool
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +r: Nat
  for +n: Nat
  {Sr.out(Sr.Ent{i, Sr.Opened{h, big}}, p, s, k, 0n, n) == Sr.Out{i, Sr.Unsearched{}, False{}, False{}} : Sr.Out} & {Sr.out(Sr.Ent{i, Sr.Opened{0n, big}}, p, s, k, 1n+r, n) == Sr.Out{i, Sr.NoMatch{}, False{}, big} : Sr.Out} & {Sr.out(Sr.Ent{i, Sr.Opened{1n+g, big}}, p, s, k, 1n+r, n) == Sr.Out{i, ds_on_page(Bool.and(Nat.is_le(s, n), Nat.is_lt(n, Nat.add(s, k)))), Nat.is_lt(Sr.kept(Sr.Ent{i, Sr.Opened{1n+g, big}}, p, 1n+r), 1n+g), big} : Sr.Out}

law grep_skip_class:
  for +i: Nat
  for +w: Sr.Reason
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +r: Nat
  for +n: Nat
  {Sr.out(Sr.Ent{i, Sr.Skip{w}}, p, s, k, 1n+r, n) == Sr.Out{i, Sr.Skipped{w}, False{}, False{}} : Sr.Out} & {[Sr.out(Sr.Ent{i, Sr.Skip{Sr.Binary{}}}, p, s, k, 0n, n), Sr.out(Sr.Ent{i, Sr.Skip{Sr.Unreadable{}}}, p, s, k, 0n, n), Sr.out(Sr.Ent{i, Sr.Skip{Sr.Excluded{}}}, p, s, k, 0n, n), Sr.out(Sr.Ent{i, Sr.Skip{Sr.Link{}}}, p, s, k, 0n, n), Sr.out(Sr.Ent{i, Sr.Skip{Sr.Broken{}}}, p, s, k, 0n, n)] == [Sr.Out{i, Sr.Unsearched{}, False{}, False{}}, Sr.Out{i, Sr.Unsearched{}, False{}, False{}}, Sr.Out{i, Sr.Skipped{Sr.Excluded{}}, False{}, False{}}, Sr.Out{i, Sr.Skipped{Sr.Link{}}, False{}, False{}}, Sr.Out{i, Sr.Skipped{Sr.Broken{}}, False{}, False{}}] : List<&2, Sr.Out>}

law grep_seen_counts:
  for +e: Sr.Ent
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  {Sr.seen(e, rem, n) == Nat.add(ds_matched([Sr.out(e, p, s, k, rem, n)]), n) : Nat}

law grep_run_pieces:
  for +es: List<&2, Sr.Ent>
  for +fs: List<&2, Sr.Ent>
  for +e: Sr.Ent
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  {Sr.run(List.append(&2, Sr.Ent, es, fs), p, s, k, rem, n) == List.append(&2, Sr.Out, Sr.run(es, p, s, k, rem, n), Sr.run(fs, p, s, k, Nat.sub(rem, ds_sum(Sr.keeps(es, p, rem))), Nat.add(ds_matched(Sr.run(es, p, s, k, rem, n)), n))) : List<&2, Sr.Out>} & {(Sr.run(Nil{}, p, s, k, rem, n), Sr.run([e], p, s, k, rem, n)) == (Nil{}, [Sr.out(e, p, s, k, rem, n)]) : List<&2, Sr.Out> & List<&2, Sr.Out>}

law grep_keeps_pieces:
  for +es: List<&2, Sr.Ent>
  for +fs: List<&2, Sr.Ent>
  for +e: Sr.Ent
  for +p: Nat
  for +rem: Nat
  {Sr.keeps(List.append(&2, Sr.Ent, es, fs), p, rem) == List.append(&2, Nat, Sr.keeps(es, p, rem), Sr.keeps(fs, p, Nat.sub(rem, ds_sum(Sr.keeps(es, p, rem))))) : List<&2, Nat>} & {(Sr.keeps(Nil{}, p, rem), Sr.keeps([e], p, rem)) == (Nil{}, [Sr.kept(e, p, rem)]) : List<&2, Nat> & List<&2, Nat>}

def ds_need(r: Sr.Range, +base: Nat) -> Nat:
  match r:
    case Sr.Range{a, z}:
      match z:
        case Some{e}:
          e
        case None{}:
          Nat.add(Nat.sub(a, 1n), base)

def ds_covers(rs: List<&2, Sr.Range>, +x: Nat, +base: Nat, +maxb: Nat) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> t:
      Bool.and(Bool.or(Nat.is_le(ds_need(r, base), x), Nat.is_le(1n+maxb, x)), ds_covers(t, x, base, maxb))

law fetch_one_more:
  for +h: Nat
  for +big: Bool
  for +p: Nat
  for +rem: Nat
  for +maxb: Nat
  {Bool.and(Nat.is_lt(Sr.kept(Sr.Ent{0n, Sr.Opened{h, big}}, p, rem), Sr.fetch(Nil{}, p, rem, maxb)), Bool.and(Nat.is_le(Sr.fetch(Nil{}, p, rem, maxb), 1n+p), Nat.is_le(Sr.fetch(Nil{}, p, rem, maxb), 1n+rem))) == True{} : Bool}

law fetch_covers_ranges:
  for +r: Sr.Range
  for +rs: List<&2, Sr.Range>
  for +p: Nat
  for +rem: Nat
  for +maxb: Nat
  {Bool.and(Nat.is_le(1n+p, Sr.fetch(r <> rs, p, rem, maxb)), ds_covers(r <> rs, Sr.fetch(r <> rs, p, rem, maxb), 1n+p, maxb)) == True{} : Bool}

law fetch_least:
  for +r: Sr.Range
  for +rs: List<&2, Sr.Range>
  for +p: Nat
  for +rem: Nat
  for +maxb: Nat
  for +x: Nat
  for hx: {Bool.and(Nat.is_le(1n+p, x), ds_covers(r <> rs, x, 1n+p, maxb)) == True{} : Bool}
  {Nat.is_le(Sr.fetch(r <> rs, p, rem, maxb), x) == True{} : Bool}

def ds_top(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> t:
      Nat.max(x, ds_top(t))

def ds_round(cs: List<&2, Nat>, +r: Nat, +b: Nat) -> List<&2, Nat>:
  match cs:
    case Nil{}:
      Nil{}
    case c <> t:
      +g = ds_bit(Bool.and(Nat.is_lt(0n, b), Nat.is_lt(r, c)))
      g <> ds_round(t, r, Nat.sub(b, g))

def ds_plus(xs: List<&2, Nat>, ys: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      match ys:
        case Nil{}:
          Nil{}
        case y <> u:
          Nat.add(x, y) <> ds_plus(t, u)

def ds_rounds(f: Nat, +cs: List<&2, Nat>, +r: Nat, +b: Nat) -> List<&2, Nat>:
  match f:
    case 0n:
      ds_round(cs, r, 0n)
    case 1n+g:
      +got = ds_round(cs, r, b)
      ds_plus(got, ds_rounds(g, cs, Nat.add(1n, r), Nat.sub(b, ds_sum(got))))

law limit_round_robin:
  for +cs: List<&2, Nat>
  for +l: Nat
  {Sr.rr(cs, l) == ds_rounds(ds_top(cs), cs, 0n, l) : List<&2, Nat>}

law limit_cuts:
  for +cs: List<&2, Nat>
  for +l: Nat
  {Sr.rr.cut(cs, l) == Nat.is_lt(l, ds_sum(cs)) : Bool}

def ds_spell(+xs: List<&2, Nat>) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, "")

def ds_fits(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def ds_opt(m: Maybe<&2, Nat>) -> Nat:
  match m:
    case None{}:
      0n
    case Some{v}:
      Nat.add(1n, v)

def ds_why(w: Sr.Reason) -> Nat:
  match w:
    case Sr.Binary{}:
      0n
    case Sr.Unreadable{}:
      1n
    case Sr.Excluded{}:
      2n
    case Sr.Link{}:
      3n
    case Sr.Broken{}:
      4n

def ds_class(c: Sr.Class) -> Nat:
  match c:
    case Sr.NoMatch{}:
      0n
    case Sr.Shown{}:
      1n
    case Sr.PagedOut{}:
      2n
    case Sr.Unsearched{}:
      3n
    case Sr.Skipped{w}:
      Nat.add(4n, ds_why(w))

def ds_bounds(rs: List<&2, Sr.Range>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match r:
        case Sr.Range{a, z}:
          a <> ds_opt(z) <> ds_bounds(t)

def ds_ask(rs: List<&2, Sr.Range>) -> List<&2, Nat>:
  0n <> ds_bounds(rs)

def ds_met(f: Sr.Form) -> List<&2, Nat>:
  match f:
    case Sr.Opened{h, big}:
      [1n, h, ds_bit(big)]
    case Sr.Skip{w}:
      [2n, ds_why(w)]

def ds_said(o: Sr.Out, +kept: Nat) -> List<&2, Nat>:
  match o:
    case Sr.Out{i, c, cut, pa}:
      [ds_class(c), ds_bit(cut), ds_bit(pa), kept]

law search_page_answers:
  for +t: Nat
  for +s: Nat
  for +k: Nat
  for +m: Bool
  for h: {ds_fits([0n, t, s, k, ds_bit(m)]) == True{} : Bool}
  {FDs.ffi(ds_spell([0n, t, s, k, ds_bit(m)])) == ds_spell(ds_opt(Sr.grep.next(m, Sr.upto(t), s, k)) <> ds_bit(Sr.grep.past(m, Sr.upto(t), s)) <> Sr.page(Sr.upto(t), s, k)) : String}

law search_limit_answers:
  for +l: Nat
  for +cs: List<&2, Nat>
  for h: {ds_fits(1n <> l <> cs) == True{} : Bool}
  {FDs.ffi(ds_spell(1n <> l <> cs)) == ds_spell(ds_bit(Sr.rr.cut(cs, l)) <> Sr.rr(cs, l)) : String}

def ds_nat_if(b: Bool, x: Nat, y: Nat) -> Nat:
  match b:
    case True{}:
      x
    case False{}:
      y

def ds_page_size(lim: Maybe<&2, Nat>) -> Nat:
  match lim:
    case None{}:
      20n
    case Some{l}:
      Nat.add(1n, l)

def ds_scope(roots: Nat, dirs: Nat, +skip: Nat, lim: Maybe<&2, Nat>) -> List<&2, Nat>:
  +m = Bool.or(Nat.is_lt(1n, roots), Nat.is_lt(0n, dirs))
  [ds_bit(m), ds_nat_if(m, 20n, 200n), ds_nat_if(m, skip, 0n), ds_page_size(lim)]

law search_scope_answers:
  for +roots: Nat
  for +dirs: Nat
  for +skip: Nat
  for +lim: Maybe<&2, Nat>
  for h: {ds_fits([2n, roots, dirs, skip, ds_opt(lim)]) == True{} : Bool}
  {FDs.ffi(ds_spell([2n, roots, dirs, skip, ds_opt(lim)])) == ds_spell(ds_scope(roots, dirs, skip, lim)) : String}

def ds_sc_multi(sc: Sr.Scope) -> Bool:
  match sc:
    case Sr.Scope{m, p, s, k}:
      m

def ds_sc_rest(sc: Sr.Scope) -> List<&2, Nat>:
  match sc:
    case Sr.Scope{m, p, s, k}:
      [p, s, k]

law search_scope_as_required:
  for +roots: Nat
  for +dirs: Nat
  for +skip: Nat
  for +lim: Maybe<&2, Nat>
  {ds_sc_multi(Sr.scope(roots, dirs, skip, lim)) == Bool.or(Nat.is_lt(1n, roots), Nat.is_lt(0n, dirs)) : Bool} & {ds_sc_rest(Sr.scope(roots, dirs, skip, lim)) == [ds_nat_if(ds_sc_multi(Sr.scope(roots, dirs, skip, lim)), 20n, 200n), ds_nat_if(ds_sc_multi(Sr.scope(roots, dirs, skip, lim)), skip, 0n), ds_page_size(lim)] : List<&2, Nat>}

law search_one_file_no_pages:
  for +t: Nat
  for +s: Nat
  for +k: Nat
  for h: {ds_fits([0n, t, s, k, 0n]) == True{} : Bool}
  {FDs.ffi(ds_spell([0n, t, s, k, 0n])) == ds_spell(0n <> 0n <> Sr.page(Sr.upto(t), s, k)) : String}

def ds_whole.end(e: Bool, xs: List<&2, Nat>) -> Maybe<&2, List<&2, Nat>>:
  match e:
    case True{}:
      Some{xs}
    case False{}:
      None{}

def ds_whole(r: Wr.Dec<List<&2, Nat>>) -> Maybe<&2, List<&2, Nat>>:
  match r:
    case Wr.Got{xs, rest}:
      ds_whole.end(String.is_empty(rest), xs)
    case Wr.Bad{}:
      None{}

def ds_pairs_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case a <> t:
      match t:
        case Nil{}:
          False{}
        case b <> u:
          ds_pairs_ok(u)

def ds_len_is(xs: List<&2, Nat>, n: Nat) -> Bool:
  Nat.is_eq(List.length(&2, Nat, xs), n)

def ds_last_bit(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match t:
        case Nil{}:
          Nat.is_le(x, 1n)
        case y <> u:
          ds_last_bit(t)

def ds_call_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +tag <> +t:
      Bool.or(Bool.and(Nat.is_eq(tag, 0n), Bool.and(ds_len_is(t, 4n), ds_last_bit(t))), Bool.or(Bool.and(Nat.is_eq(tag, 1n), Nat.is_lt(0n, List.length(&2, Nat, t))), Bool.and(Nat.is_eq(tag, 2n), ds_len_is(t, 4n))))

def ds_last_why(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Nat.is_le(x, 4n)

def ds_event_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +tag <> +t:
      Bool.or(Bool.and(Nat.is_eq(tag, 0n), ds_pairs_ok(t)), Bool.or(Bool.and(Nat.is_eq(tag, 1n), Bool.and(ds_len_is(t, 2n), ds_last_bit(t))), Bool.and(Nat.is_eq(tag, 2n), Bool.and(ds_len_is(t, 1n), ds_last_why(t)))))

def ds_open_ok(xs: List<&2, Nat>) -> Bool:
  ds_len_is(xs, 6n)

def ds_call_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      ds_call_ok(xs)

def ds_open_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      ds_open_ok(xs)

def ds_event_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      ds_event_ok(xs)

def ds_read(s: String) -> Maybe<&2, List<&2, Nat>>:
  ds_whole(Wr.get_list(~Nat, ~Wr.get_nat, s))

law search_ffi_refuses:
  for +s: String
  for no: {ds_call_of(ds_read(s)) == False{} : Bool}
  {FDs.ffi(s) == Wr.err("doc_search: malformed request") : String}

law search_open_answers:
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +t: Nat
  for +maxb: Nat
  for h: {ds_fits([p, s, k, rem, t, maxb]) == True{} : Bool}
  {FDs.open(ds_spell([p, s, k, rem, t, maxb])) == (FDs.Walk{p, s, k, rem, 0n, t, maxb}, "") : FDs.St & String}

law search_open_refuses:
  for +s: String
  for no: {ds_open_of(ds_read(s)) == False{} : Bool}
  {FDs.open(s) == (FDs.Shut{}, Wr.err("doc_search: malformed open")) : FDs.St & String}

law search_shut_refuses:
  for +s: String
  {FDs.step(FDs.Shut{}, s) == (FDs.Shut{}, Wr.err("doc_search: the open was refused")) : FDs.St & String}

law search_step_refuses:
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  for +t: Nat
  for +maxb: Nat
  for +x: String
  for no: {ds_event_of(ds_read(x)) == False{} : Bool}
  {FDs.step(FDs.Walk{p, s, k, rem, n, t, maxb}, x) == (FDs.Walk{p, s, k, rem, n, t, maxb}, Wr.err("doc_search: malformed event")) : FDs.St & String}

law search_ask_stops:
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +n: Nat
  for +t: Nat
  for +maxb: Nat
  for +rs: List<&2, Sr.Range>
  for h: {ds_fits(ds_ask(rs)) == True{} : Bool}
  {FDs.step(FDs.Walk{p, s, k, 0n, n, t, maxb}, ds_spell(ds_ask(rs))) == (FDs.Walk{p, s, k, 0n, n, t, maxb}, ds_spell([0n, t])) : FDs.St & String}

law search_ask_fetches:
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +r: Nat
  for +n: Nat
  for +t: Nat
  for +maxb: Nat
  for +rs: List<&2, Sr.Range>
  for h: {ds_fits(ds_ask(rs)) == True{} : Bool}
  {FDs.step(FDs.Walk{p, s, k, 1n+r, n, t, maxb}, ds_spell(ds_ask(rs))) == (FDs.Walk{p, s, k, 1n+r, n, t, maxb}, ds_spell([1n, Sr.fetch(rs, p, 1n+r, maxb)])) : FDs.St & String}

law search_met_answers:
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  for +t: Nat
  for +maxb: Nat
  for +f: Sr.Form
  for h: {ds_fits(ds_met(f)) == True{} : Bool}
  {FDs.step(FDs.Walk{p, s, k, rem, n, t, maxb}, ds_spell(ds_met(f))) == (FDs.Walk{p, s, k, Sr.left(Sr.Ent{0n, f}, p, rem), Sr.seen(Sr.Ent{0n, f}, rem, n), Nat.sub(t, 1n), maxb}, ds_spell(ds_said(Sr.out(Sr.Ent{0n, f}, p, s, k, rem, n), Sr.kept(Sr.Ent{0n, f}, p, rem)))) : FDs.St & String}

def ds_drive(es: List<&2, Sr.Ent>, r: FDs.St & String) -> List<&2, String>:
  match es:
    case Nil{}:
      match r:
        case (st, said):
          [said]
    case e <> rest:
      match e:
        case Sr.Ent{i, f}:
          match r:
            case (st, said):
              said <> ds_drive(rest, FDs.step(st, ds_spell(ds_met(f))))

def ds_trace(os: List<&2, Sr.Out>, ks: List<&2, Nat>) -> List<&2, String>:
  match os:
    case Nil{}:
      Nil{}
    case o <> t:
      match ks:
        case Nil{}:
          Nil{}
        case k <> u:
          ds_spell(ds_said(o, k)) <> ds_trace(t, u)

def ds_walk_fits(es: List<&2, Sr.Ent>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> t:
      match e:
        case Sr.Ent{i, f}:
          Bool.and(ds_fits(ds_met(f)), ds_walk_fits(t))

law search_walk_runs:
  for +es: List<&2, Sr.Ent>
  for +p: Nat
  for +s: Nat
  for +k: Nat
  for +rem: Nat
  for +n: Nat
  for +t: Nat
  for +maxb: Nat
  for h: {ds_walk_fits(es) == True{} : Bool}
  {ds_drive(es, (FDs.Walk{p, s, k, rem, n, t, maxb}, "")) == "" <> ds_trace(Sr.run(es, p, s, k, rem, n), Sr.keeps(es, p, rem)) : List<&2, String>}

law search_calls_example:
  {[FDs.ffi("5,0,5,0,2,1,"), FDs.ffi("5,1,3,3,1,4,"), FDs.ffi("5,2,1,1,7,0,"), FDs.ffi("5,2,1,0,7,3,")] == ["4,3,0,0,1,", "4,1,1,1,1,", "4,1,20,7,20,", "4,0,200,0,3,"] : List<&2, String>}

law search_walk_example:
  {ds_drive([Sr.Ent{0n, Sr.Opened{25n, False{}}}, Sr.Ent{1n, Sr.Skip{Sr.Binary{}}}], FDs.open("6,20,0,20,30,3,100,")) == ["", "4,1,1,0,20,", "4,4,0,0,0,"] : List<&2, String>} & {FDs.step(FDs.Walk{20n, 0n, 20n, 30n, 0n, 3n, 100n}, "1,0,") == (FDs.Walk{20n, 0n, 20n, 30n, 0n, 3n, 100n}, "2,1,21,") : FDs.St & String} & {FDs.step(FDs.Walk{20n, 0n, 20n, 0n, 1n, 2n, 100n}, "1,0,") == (FDs.Walk{20n, 0n, 20n, 0n, 1n, 2n, 100n}, "2,0,2,") : FDs.St & String}

law search_refuses_example:
  {[FDs.ffi("5,0,5,0,2,2,"), FDs.ffi("5,0,5,0,2,1,x")] == [Wr.err("doc_search: malformed request"), Wr.err("doc_search: malformed request")] : List<&2, String>} & {FDs.open("5,20,0,20,30,3,") == (FDs.Shut{}, Wr.err("doc_search: malformed open")) : FDs.St & String} & {FDs.step(FDs.Walk{20n, 0n, 20n, 30n, 0n, 3n, 100n}, "2,2,7,") == (FDs.Walk{20n, 0n, 20n, 30n, 0n, 3n, 100n}, Wr.err("doc_search: malformed event")) : FDs.St & String}

def ds_n(os: List<&2, Sr.Out>, +k: Nat) -> Nat:
  match os:
    case Nil{}:
      0n
    case o <> t:
      match o:
        case Sr.Out{i, c, cut, pa}:
          Nat.add(ds_bit(Nat.is_eq(ds_class(c), k)), ds_n(t, k))

def ds_partials(os: List<&2, Sr.Out>) -> Nat:
  match os:
    case Nil{}:
      0n
    case o <> t:
      match o:
        case Sr.Out{i, c, cut, pa}:
          Nat.add(ds_bit(pa), ds_partials(t))

law grep_account_exact:
  for +os: List<&2, Sr.Out>
  {Sr.account(os) == Sr.Count{ds_n(os, 0n), ds_n(os, 1n), ds_n(os, 2n), ds_n(os, 3n), ds_n(os, 4n), ds_n(os, 5n), ds_n(os, 6n), ds_n(os, 7n), ds_n(os, 8n), ds_partials(os)} : Sr.Count}

law search_list_tests_find:
  for +x: Nat
  for +pre: List<&2, Nat>
  for +mid: List<&2, Nat>
  for +post: List<&2, Nat>
  {Sr.mem(x, List.append(&2, Nat, pre, x <> post)) == True{} : Bool} & {Sr.nodup(List.append(&2, Nat, pre, x <> List.append(&2, Nat, mid, x <> post))) == False{} : Bool}

law search_mem_exact:
  for +x: Nat
  for +xs: List<&2, Nat>
  for h: {Sr.mem(x, xs) == True{} : Bool}
  exs pre: List<&2, Nat>
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, x <> post) : List<&2, Nat>}

law search_nodup_exact:
  for +xs: List<&2, Nat>
  for h: {Sr.nodup(xs) == False{} : Bool}
  exs x: Nat
  exs pre: List<&2, Nat>
  exs mid: List<&2, Nat>
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, x <> List.append(&2, Nat, mid, x <> post)) : List<&2, Nat>}

def ds_note_n(+os: List<&2, Sr.Out>, n: Sr.Note) -> Nat:
  match n:
    case Sr.NSkip{w}:
      ds_n(os, Nat.add(4n, ds_why(w)))
    case Sr.NPartial{}:
      ds_partials(os)
    case Sr.NUnsearched{}:
      ds_n(os, 3n)

law search_note_count_exact:
  for +os: List<&2, Sr.Out>
  for +n: Sr.Note
  {Sr.Note.count(Sr.account(os), n) == ds_note_n(os, n) : Nat}

law grep_cuts_pieces:
  for +os: List<&2, Sr.Out>
  for +qs: List<&2, Sr.Out>
  for +o: Sr.Out
  {Sr.cuts(List.append(&2, Sr.Out, os, qs)) == List.append(&2, Nat, Sr.cuts(os), Sr.cuts(qs)) : List<&2, Nat>} & {(Sr.cuts(Nil{}), Nat.is_le(List.length(&2, Nat, Sr.cuts([o])), 1n)) == (Nil{}, True{}) : List<&2, Nat> & Bool}

law grep_cut_noted_exact:
  for +i: Nat
  for +os: List<&2, Sr.Out>
  for h: {Sr.mem(i, Sr.cuts(os)) == True{} : Bool}
  exs pre: List<&2, Sr.Out>
  exs pa: Bool
  exs post: List<&2, Sr.Out>
  {os == List.append(&2, Sr.Out, pre, Sr.Out{i, Sr.Shown{}, True{}, pa} <> post) : List<&2, Sr.Out>}
