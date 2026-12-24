import Base
import ../bend/bound.bend as Bd
import ../bend/ffi_bound.bend as FBd
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def bd_cap_bytes(c: Bd.Cap) -> Nat:
  match c:
    case Bd.Cap{b, k, t}:
      b

def bd_cap_lines(c: Bd.Cap) -> Nat:
  match c:
    case Bd.Cap{b, k, t}:
      k

def bd_cap_tail(c: Bd.Cap) -> Bool:
  match c:
    case Bd.Cap{b, k, t}:
      t

def bd_body_lines(x: Bd.Body) -> List<&2, Nat>:
  match x:
    case Bd.Body{xs, o, h, t, m}:
      xs

def bd_body_head(x: Bd.Body) -> Nat:
  match x:
    case Bd.Body{xs, o, h, t, m}:
      h

def bd_body_tail(x: Bd.Body) -> Nat:
  match x:
    case Bd.Body{xs, o, h, t, m}:
      t

def bd_win_bytes(w: Bd.Win) -> Nat:
  match w:
    case Bd.Win{b, l}:
      b

def bd_win_lines(w: Bd.Win) -> Nat:
  match w:
    case Bd.Win{b, l}:
      l

def bd_span_from(s: Bd.Span) -> Nat:
  match s:
    case Bd.Span{f, t}:
      f

def bd_span_to(s: Bd.Span) -> Nat:
  match s:
    case Bd.Span{f, t}:
      t

def bd_slice_span(s: Bd.Slice) -> Bd.Span:
  match s:
    case Bd.Slice{sp, b, l}:
      sp

def bd_slice_bytes(s: Bd.Slice) -> Nat:
  match s:
    case Bd.Slice{sp, b, l}:
      b

def bd_slice_lines(s: Bd.Slice) -> Nat:
  match s:
    case Bd.Slice{sp, b, l}:
      l

def bd_st_stored(s: Bd.St) -> Nat:
  match s:
    case Bd.St{c, b, nl, o, sd}:
      sd

def bd_seen_cut(v: Bd.Seen) -> Nat:
  match v:
    case Bd.Seen{sp, b, l, cut}:
      cut

def bd_total(xs: List<&2, Nat>) -> Nat:
  match xs:
    case Nil{}:
      0n
    case x <> rest:
      Nat.add(x, bd_total(rest))

def bd_take(xs: List<&2, Nat>, n: Nat) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      match n:
        case 0n:
          Nil{}
        case 1n+p:
          x <> bd_take(rest, p)

def bd_rev(xs: List<&2, Nat>) -> List<&2, Nat>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> rest:
      List.append(&2, Nat, bd_rev(rest), [x])

law bound_window_within:
  for +c: Bd.Cap
  for +x: Bd.Body
  for hc: {Nat.is_le(bd_body_head(x), bd_cap_bytes(c)) == True{} : Bool}
  for tc: {Nat.is_le(bd_body_tail(x), bd_cap_bytes(c)) == True{} : Bool}
  {Nat.is_le(bd_win_bytes(Bd.window(c, x)), bd_cap_bytes(c)) == True{} : Bool} & {Nat.is_le(bd_win_lines(Bd.window(c, x)), bd_cap_lines(c)) == True{} : Bool}

law bound_window_keeps_what_fits:
  for +c: Bd.Cap
  for +x: Bd.Body
  for some: {Nat.is_lt(0n, bd_cap_bytes(c)) == True{} : Bool}
  for bytes: {Nat.is_le(bd_total(bd_body_lines(x)), bd_cap_bytes(c)) == True{} : Bool}
  for lines: {Nat.is_le(List.length(&2, Nat, bd_body_lines(x)), bd_cap_lines(c)) == True{} : Bool}
  {Bd.slice(c, x) == Bd.Slice{Bd.Span{0n, bd_total(bd_body_lines(x))}, 0n, 0n} : Bd.Slice}

law bound_slice_conserves:
  for +c: Bd.Cap
  for +x: Bd.Body
  for hc: {Nat.is_le(bd_body_head(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  for tc: {Nat.is_le(bd_body_tail(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  {Nat.add(Nat.sub(bd_span_to(bd_slice_span(Bd.slice(c, x))), bd_span_from(bd_slice_span(Bd.slice(c, x)))), bd_slice_bytes(Bd.slice(c, x))) == bd_total(bd_body_lines(x)) : Nat}

law bound_empty_cap_keeps_nothing:
  for +b: Nat
  for +k: Nat
  for +t: Bool
  for +x: Bd.Body
  {Bd.window(Bd.Cap{b, 0n, t}, x) == Bd.Win{0n, 0n} : Bd.Win} & {Bd.window(Bd.Cap{0n, k, t}, x) == Bd.Win{0n, 0n} : Bd.Win}

law bound_head_keeps_most_lines:
  for +q: Nat
  for +k: Nat
  for +x: Bd.Body
  for +m: Nat
  for many: {Nat.is_le(m, k) == True{} : Bool}
  for have: {Nat.is_le(m, List.length(&2, Nat, bd_body_lines(x))) == True{} : Bool}
  for fit: {Nat.is_le(bd_total(bd_take(bd_body_lines(x), m)), 1n+q) == True{} : Bool}
  {Nat.is_le(m, bd_win_lines(Bd.window(Bd.Cap{1n+q, k, False{}}, x))) == True{} : Bool}

law bound_head_whole_lines:
  for +q: Nat
  for +k: Nat
  for +y: Nat
  for +ys: List<&2, Nat>
  for +o: Bool
  for +hc: Nat
  for +tc: Nat
  for +mc: Nat
  for fits: {Nat.is_le(y, 1n+q) == True{} : Bool}
  {bd_win_bytes(Bd.window(Bd.Cap{1n+q, k, False{}}, Bd.Body{y <> ys, o, hc, tc, mc})) == bd_total(bd_take(y <> ys, bd_win_lines(Bd.window(Bd.Cap{1n+q, k, False{}}, Bd.Body{y <> ys, o, hc, tc, mc})))) : Nat}

law bound_head_cuts_first_line:
  for +q: Nat
  for +j: Nat
  for +y: Nat
  for +ys: List<&2, Nat>
  for +o: Bool
  for +p: Nat
  for +tc: Nat
  for +mc: Nat
  for over: {Nat.is_le(y, 1n+q) == False{} : Bool}
  {Bd.window(Bd.Cap{1n+q, 1n+j, False{}}, Bd.Body{y <> ys, o, 1n+p, tc, mc}) == Bd.Win{1n+p, 1n} : Bd.Win} & {Bd.window(Bd.Cap{1n+q, 1n+j, False{}}, Bd.Body{y <> ys, o, 0n, tc, mc}) == Bd.Win{0n, 0n} : Bd.Win}

law bound_tail_is_head_reversed:
  for +b: Nat
  for +k: Nat
  for +xs: List<&2, Nat>
  for +o: Bool
  for +hc: Nat
  for +tc: Nat
  for +mc: Nat
  {Bd.window(Bd.Cap{b, k, True{}}, Bd.Body{xs, o, hc, tc, mc}) == Bd.window(Bd.Cap{b, k, False{}}, Bd.Body{bd_rev(xs), o, tc, hc, mc}) : Bd.Win}

law bound_slice_ends:
  for +b: Nat
  for +k: Nat
  for +x: Bd.Body
  {bd_span_from(bd_slice_span(Bd.slice(Bd.Cap{b, k, False{}}, x))) == 0n : Nat} & {bd_span_to(bd_slice_span(Bd.slice(Bd.Cap{b, k, True{}}, x))) == bd_total(bd_body_lines(x)) : Nat}

law bound_slice_keeps_window:
  for +c: Bd.Cap
  for +x: Bd.Body
  for hc: {Nat.is_le(bd_body_head(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  for tc: {Nat.is_le(bd_body_tail(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  {Nat.sub(bd_span_to(bd_slice_span(Bd.slice(c, x))), bd_span_from(bd_slice_span(Bd.slice(c, x)))) == bd_win_bytes(Bd.window(c, x)) : Nat} & {Nat.add(bd_slice_lines(Bd.slice(c, x)), bd_win_lines(Bd.window(c, x))) == List.length(&2, Nat, bd_body_lines(x)) : Nat}

def bd_part(p: Nat) -> List<&2, Nat>:
  match p:
    case 0n:
      Nil{}
    case 1n+q:
      [1n+q]

law bound_head_full_keeps:
  for +ys: List<&2, Nat>
  for +p: Nat
  for +x: Nat
  for +rest: List<&2, Nat>
  for +k: Nat
  for +b: Nat
  for +c: Nat
  for part: {Nat.is_le(p, x) == True{} : Bool}
  for full: {Bool.or(Nat.is_lt(b, Nat.add(bd_total(ys), p)), Nat.is_le(k, List.length(&2, Nat, ys))) == True{} : Bool}
  {Bd.keep(List.append(&2, Nat, ys, bd_part(p)), k, b, c) == Bd.keep(List.append(&2, Nat, ys, x <> rest), k, b, c) : Bd.Win}

law bound_notice_rule:
  for +t: Bool
  for +s: Bool
  for +p: Nat
  {Bd.notice(t, 0n, s) == None{} : Maybe<&2, Bd.At>} & {Bd.notice(t, 1n+p, False{}) == None{} : Maybe<&2, Bd.At>} & {Bd.notice(False{}, 1n+p, True{}) == Some{Bd.AtEnd{}} : Maybe<&2, Bd.At>} & {Bd.notice(True{}, 1n+p, True{}) == Some{Bd.AtStart{}} : Maybe<&2, Bd.At>}

def bd_lines(n: Nat, o: Bool) -> Nat:
  match o:
    case False{}:
      n
    case True{}:
      1n+n

type BdText is Data:
  BdText{n: Nat, k: Nat, o: Bool}

def bd_fst.act(r: Bd.St & Bd.Act) -> Bd.St:
  match r:
    case (s, a):
      s

def bd_drive(es: List<&2, BdText>, s: Bd.St) -> Bd.St:
  match es:
    case Nil{}:
      s
    case e <> rest:
      match e:
        case BdText{n, k, o}:
          bd_drive(rest, bd_fst.act(Bd.out(s, n, k, o)))

def bd_sum_n(es: List<&2, BdText>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case BdText{n, k, o}:
          Nat.add(n, bd_sum_n(rest))

def bd_sum_k(es: List<&2, BdText>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case BdText{n, k, o}:
          Nat.add(k, bd_sum_k(rest))

def bd_last(es: List<&2, BdText>, d: Bool) -> Bool:
  match es:
    case Nil{}:
      d
    case e <> rest:
      match e:
        case BdText{n, k, o}:
          bd_last(rest, o)

def bd_seen_slice(r: Bd.St & Bd.Seen) -> Bd.Slice:
  match r:
    case (s, v):
      match v:
        case Bd.Seen{sp, b, l, cut}:
          Bd.Slice{sp, b, l}

law bound_steps_whole:
  for +c: Bd.Cap
  for +es: List<&2, BdText>
  for +x: Bd.Body
  for bytes: {bd_total(bd_body_lines(x)) == bd_sum_n(es) : Nat}
  for lines: {List.length(&2, Nat, bd_body_lines(x)) == bd_lines(bd_sum_k(es), bd_last(es, False{})) : Nat}
  {bd_seen_slice(Bd.look(bd_drive(es, Bd.St{c, 0n, 0n, False{}, 0n}), x)) == Bd.slice(c, x) : Bd.Slice}

def bd_snd.act(r: Bd.St & Bd.Act) -> Bd.Act:
  match r:
    case (s, a):
      a

def bd_fst.look(r: Bd.St & Bd.Seen) -> Bd.St:
  match r:
    case (s, a):
      s

def bd_snd.look(r: Bd.St & Bd.Seen) -> Bd.Seen:
  match r:
    case (s, a):
      a

def bd_head_act(full: Bool) -> Bd.Act:
  match full:
    case True{}:
      Bd.Drop{}
    case False{}:
      Bd.Store{}

law bound_head_drops_once_full:
  for +b: Nat
  for +l: Nat
  for +es: List<&2, BdText>
  for +n: Nat
  for +k: Nat
  for +o: Bool
  {bd_snd.act(Bd.out(bd_drive(es, Bd.St{Bd.Cap{b, l, False{}}, 0n, 0n, False{}, 0n}), n, k, o)) == bd_head_act(Bool.or(Nat.is_lt(b, bd_sum_n(es)), Nat.is_le(l, bd_sum_k(es)))) : Bd.Act}

def bd_tail_within(a: Bd.Act, +st: Nat, +b: Nat) -> Bool:
  match a:
    case Bd.Drop{}:
      False{}
    case Bd.Store{}:
      Nat.is_le(st, Nat.add(Nat.add(b, b), 8n))
    case Bd.Trim{}:
      True{}

law bound_tail_memory:
  for +b: Nat
  for +l: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +n: Nat
  for +k: Nat
  for +o: Bool
  {bd_st_stored(bd_fst.act(Bd.out(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, n, k, o))) == Nat.add(sd, n) : Nat} & {bd_tail_within(bd_snd.act(Bd.out(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, n, k, o)), Nat.add(sd, n), b) == True{} : Bool}

law bound_look_head_keeps:
  for +b: Nat
  for +l: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +x: Bd.Body
  {bd_seen_cut(bd_snd.look(Bd.look(Bd.St{Bd.Cap{b, l, False{}}, bs, nl, op, sd}, x))) == 0n : Nat} & {bd_st_stored(bd_fst.look(Bd.look(Bd.St{Bd.Cap{b, l, False{}}, bs, nl, op, sd}, x))) == bd_total(bd_body_lines(x)) : Nat}

law bound_look_tail_trims:
  for +b: Nat
  for +l: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +xs: List<&2, Nat>
  for +o: Bool
  for +hc: Nat
  for +tc: Nat
  for +mc: Nat
  {Nat.add(bd_seen_cut(bd_snd.look(Bd.look(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, Bd.Body{xs, o, hc, tc, mc}))), bd_st_stored(bd_fst.look(Bd.look(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, Bd.Body{xs, o, hc, tc, mc})))) == bd_total(xs) : Nat} & {Nat.is_le(bd_st_stored(bd_fst.look(Bd.look(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, Bd.Body{xs, o, hc, tc, mc}))), mc) == True{} : Bool}

law bound_look_reads_window:
  for +c: Bd.Cap
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +x: Bd.Body
  for bytes: {Nat.is_le(bd_total(bd_body_lines(x)), bs) == True{} : Bool}
  for lines: {Nat.is_le(List.length(&2, Nat, bd_body_lines(x)), bd_lines(nl, op)) == True{} : Bool}
  for hc: {Nat.is_le(bd_body_head(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  for tc: {Nat.is_le(bd_body_tail(x), bd_total(bd_body_lines(x))) == True{} : Bool}
  {bd_slice_span(bd_seen_slice(Bd.look(Bd.St{c, bs, nl, op, sd}, x))) == bd_slice_span(Bd.slice(c, x)) : Bd.Span} & {Nat.add(bd_slice_bytes(bd_seen_slice(Bd.look(Bd.St{c, bs, nl, op, sd}, x))), bd_win_bytes(Bd.window(c, x))) == bs : Nat} & {Nat.add(bd_slice_lines(bd_seen_slice(Bd.look(Bd.St{c, bs, nl, op, sd}, x))), bd_win_lines(Bd.window(c, x))) == bd_lines(nl, op) : Nat}

def bd_sfx.pick(fits: Bool, +r: Nat, +m: Nat, more: List<&2, Nat>) -> List<&2, Nat>:
  match fits:
    case True{}:
      r <> more
    case False{}:
      [m]

def bd_sfx(rs: List<&2, Nat>, +m: Nat) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case +r <> rest:
      match m:
        case 0n:
          Nil{}
        case 1n++q:
          bd_sfx.pick(Nat.is_le(r, 1n+q), r, 1n+q, bd_sfx(rest, Nat.sub(1n+q, r)))

def bd_kept(+xs: List<&2, Nat>, +m: Nat) -> List<&2, Nat>:
  bd_rev(bd_sfx(bd_rev(xs), m))

def bd_glue(+p: Nat, rs: List<&2, Nat>) -> List<&2, Nat>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> rest:
      Nat.add(p, r) <> rest

def bd_then(+xs: List<&2, Nat>, +p: Nat, +ys: List<&2, Nat>) -> List<&2, Nat>:
  bd_rev(List.append(&2, Nat, bd_rev(ys), bd_glue(p, bd_rev(xs))))

def bd_lines_pos(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(Nat.is_lt(0n, x), bd_lines_pos(rest))

law bound_trim_keeps_later_windows:
  for +b: Nat
  for +k: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +xs: List<&2, Nat>
  for +o: Bool
  for +hc: Nat
  for +tc: Nat
  for +mc: Nat
  for +p: Nat
  for +ys: List<&2, Nat>
  for +o2: Bool
  for +h2: Nat
  for +w: Nat
  for +m2: Nat
  for full: {bd_lines_pos(xs) == True{} : Bool}
  for past: {Bool.or(Nat.is_lt(b, mc), Nat.is_le(bd_total(xs), mc)) == True{} : Bool}
  {Bd.window(Bd.Cap{b, k, True{}}, Bd.Body{bd_then(bd_kept(xs, bd_st_stored(bd_fst.look(Bd.look(Bd.St{Bd.Cap{b, k, True{}}, bs, nl, op, sd}, Bd.Body{xs, o, hc, tc, mc})))), p, ys), o2, h2, w, m2}) == Bd.window(Bd.Cap{b, k, True{}}, Bd.Body{bd_then(xs, p, ys), o2, h2, w, m2}) : Bd.Win}

law bound_skip_tail_clears:
  for +b: Nat
  for +l: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +p: Nat
  for +k: Nat
  for +o: Bool
  {Bd.skip(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, 1n+p, k, o) == (Bd.St{Bd.Cap{b, l, True{}}, Nat.add(bs, 1n+p), Nat.add(nl, k), o, 0n}, True{}) : Bd.St & Bool}

law bound_skip_keeps:
  for +b: Nat
  for +l: Nat
  for +bs: Nat
  for +nl: Nat
  for +op: Bool
  for +sd: Nat
  for +n: Nat
  for +k: Nat
  for +o: Bool
  {Bd.skip(Bd.St{Bd.Cap{b, l, False{}}, bs, nl, op, sd}, n, k, o) == (Bd.St{Bd.Cap{b, l, False{}}, bs, nl, op, sd}, False{}) : Bd.St & Bool} & {Bd.skip(Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, 0n, k, o) == (Bd.St{Bd.Cap{b, l, True{}}, bs, nl, op, sd}, False{}) : Bd.St & Bool}

def bd_spell(+xs: List<&2, Nat>) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, "")

def bd_fits(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def bd_bit(b: Bool) -> Nat:
  match b:
    case True{}:
      1n
    case False{}:
      0n

def bd_cap(c: Bd.Cap, rest: List<&2, Nat>) -> List<&2, Nat>:
  match c:
    case Bd.Cap{b, k, t}:
      b <> k <> bd_bit(t) <> rest

def bd_body(x: Bd.Body) -> List<&2, Nat>:
  match x:
    case Bd.Body{xs, o, hc, tc, mc}:
      bd_bit(o) <> hc <> tc <> mc <> xs

def bd_span.nats(s: Bd.Span, rest: List<&2, Nat>) -> List<&2, Nat>:
  match s:
    case Bd.Span{f, t}:
      f <> t <> rest

def bd_slice.nats(s: Bd.Slice) -> List<&2, Nat>:
  match s:
    case Bd.Slice{sp, b, l}:
      bd_span.nats(sp, [b, l])

def bd_notice.nats(m: Maybe<&2, Bd.At>) -> List<&2, Nat>:
  match m:
    case None{}:
      Nil{}
    case Some{a}:
      match a:
        case Bd.AtEnd{}:
          [0n]
        case Bd.AtStart{}:
          [1n]

def bd_act(a: Bd.Act) -> Nat:
  match a:
    case Bd.Drop{}:
      0n
    case Bd.Store{}:
      1n
    case Bd.Trim{}:
      2n

def bd_seen.nats(v: Bd.Seen) -> List<&2, Nat>:
  match v:
    case Bd.Seen{sp, b, l, cut}:
      bd_span.nats(sp, [b, l, cut])

def bd_fst.skip(r: Bd.St & Bool) -> Bd.St:
  match r:
    case (s, a):
      s

def bd_snd.skip(r: Bd.St & Bool) -> Bool:
  match r:
    case (s, a):
      a

law bound_ffi_slice:
  for +c: Bd.Cap
  for +x: Bd.Body
  for h: {bd_fits(0n <> bd_cap(c, bd_body(x))) == True{} : Bool}
  {FBd.ffi(bd_spell(0n <> bd_cap(c, bd_body(x)))) == bd_spell(bd_slice.nats(Bd.slice(c, x))) : String}

law bound_ffi_notice:
  for +t: Bool
  for +d: Nat
  for +s: Bool
  for h: {bd_fits([1n, bd_bit(t), d, bd_bit(s)]) == True{} : Bool}
  {FBd.ffi(bd_spell([1n, bd_bit(t), d, bd_bit(s)])) == bd_spell(bd_notice.nats(Bd.notice(t, d, s))) : String}

def bd_whole.end(done: Bool, xs: List<&2, Nat>) -> Maybe<&2, List<&2, Nat>>:
  match done:
    case True{}:
      Some{xs}
    case False{}:
      None{}

def bd_whole(r: Wr.Dec<List<&2, Nat>>) -> Maybe<&2, List<&2, Nat>>:
  match r:
    case Wr.Got{xs, rest}:
      bd_whole.end(Wr.end(rest), xs)
    case Wr.Bad{}:
      None{}

def bd_read(s: String) -> Maybe<&2, List<&2, Nat>>:
  bd_whole(Wr.get_list(~Nat, ~Wr.get_nat, s))

def bd_third_bit(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case a <> r:
      match r:
        case Nil{}:
          False{}
        case b <> q:
          match q:
            case Nil{}:
              False{}
            case c <> z:
              Nat.is_le(c, 1n)

def bd_first_bit(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case a <> r:
      Nat.is_le(a, 1n)

def bd_len_is(xs: List<&2, Nat>, n: Nat) -> Bool:
  Nat.is_eq(List.length(&2, Nat, xs), n)

def bd_body_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case o <> a:
      match a:
        case Nil{}:
          False{}
        case h <> b:
          match b:
            case Nil{}:
              False{}
            case t <> c:
              match c:
                case Nil{}:
                  False{}
                case m <> ls:
                  Nat.is_le(o, 1n)

def bd_cap_body_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case b <> r:
      match r:
        case Nil{}:
          False{}
        case l <> q:
          match q:
            case Nil{}:
              False{}
            case t <> rest:
              Bool.and(Nat.is_le(t, 1n), bd_body_ok(rest))

def bd_notice_ok(+xs: List<&2, Nat>) -> Bool:
  Bool.and(bd_len_is(xs, 3n), Bool.and(bd_first_bit(xs), bd_third_bit(xs)))

def bd_call_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +tag <> +t:
      Bool.or(Bool.and(Nat.is_eq(tag, 0n), bd_cap_body_ok(t)), Bool.and(Nat.is_eq(tag, 1n), bd_notice_ok(t)))

def bd_call_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      bd_call_ok(xs)

law bound_ffi_malformed_exact:
  for +s: String
  for no: {bd_call_of(bd_read(s)) == False{} : Bool}
  {FBd.ffi(s) == Wr.err("bound: malformed request") : String}

law bound_open_answers:
  for +c: Bd.Cap
  for h: {bd_fits(bd_cap(c, Nil{})) == True{} : Bool}
  {FBd.open(bd_spell(bd_cap(c, Nil{}))) == (FBd.Run{Bd.St{c, 0n, 0n, False{}, 0n}}, bd_spell([bd_bit(bd_cap_tail(c))])) : FBd.St & String}

def bd_open_ok(+xs: List<&2, Nat>) -> Bool:
  Bool.and(bd_len_is(xs, 3n), bd_third_bit(xs))

def bd_open_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      bd_open_ok(xs)

law bound_open_refuses:
  for +s: String
  for no: {bd_open_of(bd_read(s)) == False{} : Bool}
  {FBd.open(s) == (FBd.Shut{}, Wr.err("bound: malformed open")) : FBd.St & String}

def bd_fst.step(r: FBd.St & String) -> FBd.St:
  match r:
    case (s, a):
      s

def bd_snd.step(r: FBd.St & String) -> String:
  match r:
    case (s, a):
      a

def bd_steps(es: List<&2, String>, +st: FBd.St) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> rest:
      bd_snd.step(FBd.step(st, e)) <> bd_steps(rest, bd_fst.step(FBd.step(st, e)))

def bd_refused(es: List<&2, String>) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      Wr.err("bound: the open was refused") <> bd_refused(rest)

law bound_refused_open_refuses_all:
  for +s: String
  for +es: List<&2, String>
  for no: {bd_open_of(bd_read(s)) == False{} : Bool}
  {bd_steps(es, bd_fst.step(FBd.open(s))) == bd_refused(es) : List<&2, String>}

law bound_step_out:
  for +s: Bd.St
  for +n: Nat
  for +k: Nat
  for +o: Bool
  for h: {bd_fits([0n, n, k, bd_bit(o)]) == True{} : Bool}
  {FBd.step(FBd.Run{s}, bd_spell([0n, n, k, bd_bit(o)])) == (FBd.Run{bd_fst.act(Bd.out(s, n, k, o))}, bd_spell([bd_act(bd_snd.act(Bd.out(s, n, k, o)))])) : FBd.St & String}

law bound_step_skip:
  for +s: Bd.St
  for +n: Nat
  for +k: Nat
  for +o: Bool
  for h: {bd_fits([1n, n, k, bd_bit(o)]) == True{} : Bool}
  {FBd.step(FBd.Run{s}, bd_spell([1n, n, k, bd_bit(o)])) == (FBd.Run{bd_fst.skip(Bd.skip(s, n, k, o))}, bd_spell([bd_bit(bd_snd.skip(Bd.skip(s, n, k, o)))])) : FBd.St & String}

law bound_step_look:
  for +s: Bd.St
  for +x: Bd.Body
  for h: {bd_fits(2n <> bd_body(x)) == True{} : Bool}
  {FBd.step(FBd.Run{s}, bd_spell(2n <> bd_body(x))) == (FBd.Run{bd_fst.look(Bd.look(s, x))}, bd_spell(bd_seen.nats(bd_snd.look(Bd.look(s, x))))) : FBd.St & String}

def bd_event_ok(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case +tag <> +t:
      Bool.or(Bool.and(Nat.is_le(tag, 1n), Bool.and(bd_len_is(t, 3n), bd_third_bit(t))), Bool.and(Nat.is_eq(tag, 2n), bd_body_ok(t)))

def bd_event_of(m: Maybe<&2, List<&2, Nat>>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{xs}:
      bd_event_ok(xs)

law bound_step_refuses:
  for +s: Bd.St
  for +x: String
  for no: {bd_event_of(bd_read(x)) == False{} : Bool}
  {FBd.step(FBd.Run{s}, x) == (FBd.Run{s}, Wr.err("bound: malformed event")) : FBd.St & String}

law bound_entry_example:
  {[FBd.ffi("10,0,5,10,0,0,5,4,7,3,4,"), FBd.ffi("10,0,5,10,1,0,5,4,7,3,4,"), FBd.ffi("4,1,1,4,1,"), FBd.ffi("4,1,0,4,0,"), FBd.ffi("4,1,2,4,1,"), FBd.ffi("4,1,1,4,1,x")] == ["4,0,3,4,1,", "4,3,7,3,1,", "1,1,", "0,", Wr.err("bound: malformed request"), Wr.err("bound: malformed request")] : List<&2, String>} & {FBd.open("3,5,10,1,") == (FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 0n, 0n, False{}, 0n}}, "1,1,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 0n, 0n, False{}, 0n}}, "4,0,3,1,0,") == (FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 3n, 1n, False{}, 3n}}, "1,1,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 3n, 1n, False{}, 3n}}, "4,0,30,0,1,") == (FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 33n, 1n, True{}, 33n}}, "1,2,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 33n, 1n, True{}, 33n}}, "7,2,1,5,5,6,3,30,") == (FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 33n, 1n, True{}, 6n}}, "5,28,33,28,1,27,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{100n, 10n, False{}}, 3n, 1n, False{}, 3n}}, "4,0,3,1,0,") == (FBd.Run{Bd.St{Bd.Cap{100n, 10n, False{}}, 6n, 2n, False{}, 6n}}, "1,1,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{100n, 10n, False{}}, 101n, 2n, False{}, 101n}}, "4,0,3,1,0,") == (FBd.Run{Bd.St{Bd.Cap{100n, 10n, False{}}, 104n, 3n, False{}, 101n}}, "1,0,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 0n, 0n, False{}, 0n}}, "4,0,9,1,0,") == (FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 9n, 1n, False{}, 9n}}, "1,1,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 200n, 0n, False{}, 200n}}, "4,0,8,0,0,") == (FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 208n, 0n, False{}, 208n}}, "1,1,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 200n, 0n, False{}, 200n}}, "4,0,9,0,0,") == (FBd.Run{Bd.St{Bd.Cap{100n, 10n, True{}}, 209n, 0n, False{}, 209n}}, "1,2,") : FBd.St & String} & {FBd.step(FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 0n, 0n, False{}, 0n}}, "4,0,3,1,2,") == (FBd.Run{Bd.St{Bd.Cap{5n, 10n, True{}}, 0n, 0n, False{}, 0n}}, Wr.err("bound: malformed event")) : FBd.St & String}

def bd_least(le: Bool, a: Nat, b: Nat) -> Nat:
  match le:
    case True{}:
      a
    case False{}:
      b

def bd_margin.go(+mc: Nat, +ml: Nat) -> Nat:
  bd_least(Nat.is_le(mc, ml), mc, ml)

def bd_margin.lines(m: Maybe<&2, Nat>, +len: Nat) -> Nat:
  match m:
    case None{}:
      len
    case Some{v}:
      v

def bd_mline.go(more: Bool, +rs: List<&2, Nat>, +q: Nat) -> Maybe<&2, Nat>:
  match more:
    case True{}:
      Some{Nat.add(bd_total(bd_take(rs, q)), 1n)}
    case False{}:
      None{}

def bd_mline(+rs: List<&2, Nat>, +q: Nat) -> Maybe<&2, Nat>:
  bd_mline.go(Nat.is_lt(q, List.length(&2, Nat, rs)), rs, q)

def bd_margin(c: Bd.Cap, x: Bd.Body) -> Nat:
  match c:
    case Bd.Cap{b, k, t}:
      match x:
        case Bd.Body{+xs, o, hc, tc, mc}:
          bd_margin.go(mc, bd_margin.lines(bd_mline(bd_rev(xs), bd_lines(k, o)), bd_total(xs)))

law bound_margin_exact:
  for +c: Bd.Cap
  for +x: Bd.Body
  {Bd.margin(c, x) == bd_margin(c, x) : Nat}

def bd_look.cut(t: Bool, +c: Bd.Cap, +x: Bd.Body, +len: Nat) -> Nat:
  match t:
    case False{}:
      0n
    case True{}:
      Nat.sub(len, bd_margin(c, x))

def bd_span(t: Bool, +len: Nat, +kept: Nat) -> Bd.Span:
  match t:
    case False{}:
      Bd.Span{0n, kept}
    case True{}:
      Bd.Span{Nat.sub(len, kept), len}

def bd_look.of(+c: Bd.Cap, +b: Nat, +nl: Nat, +op: Bool, +x: Bd.Body, +len: Nat, w: Bd.Win) -> Bd.St & Bd.Seen:
  match w:
    case Bd.Win{+kb, kl}:
      +cut = bd_look.cut(bd_cap_tail(c), c, x, len)
      (Bd.St{c, b, nl, op, Nat.sub(len, cut)}, Bd.Seen{bd_span(bd_cap_tail(c), len, kb), Nat.sub(b, kb), Nat.sub(bd_lines(nl, op), kl), cut})

def bd_count.pick(fits: Bool, m: Nat) -> Nat:
  match fits:
    case True{}:
      1n+m
    case False{}:
      0n

def bd_count(xs: List<&2, Nat>, k: Nat, +b: Nat) -> Nat:
  match xs:
    case Nil{}:
      0n
    case +x <> rest:
      match k:
        case 0n:
          0n
        case 1n+j:
          bd_count.pick(Nat.is_le(x, b), bd_count(rest, j, Nat.sub(b, x)))

def bd_cut(c: Nat) -> Bd.Win:
  match c:
    case 0n:
      Bd.Win{0n, 0n}
    case 1n+p:
      Bd.Win{1n+p, 1n}

def bd_keep.none(xs: List<&2, Nat>, c: Nat) -> Bd.Win:
  match xs:
    case Nil{}:
      Bd.Win{0n, 0n}
    case x <> rest:
      bd_cut(c)

def bd_keep.lines(m: Nat, +xs: List<&2, Nat>, c: Nat) -> Bd.Win:
  match m:
    case 0n:
      bd_keep.none(xs, c)
    case 1n++p:
      Bd.Win{bd_total(bd_take(xs, 1n+p)), 1n+p}

def bd_keep(+xs: List<&2, Nat>, k: Nat, b: Nat, c: Nat) -> Bd.Win:
  match k:
    case 0n:
      Bd.Win{0n, 0n}
    case 1n+j:
      match b:
        case 0n:
          Bd.Win{0n, 0n}
        case 1n+q:
          bd_keep.lines(bd_count(xs, 1n+j, 1n+q), xs, c)

def bd_window.go(t: Bool, +k: Nat, +b: Nat, xs: List<&2, Nat>, hc: Nat, tc: Nat) -> Bd.Win:
  match t:
    case False{}:
      bd_keep(xs, k, b, hc)
    case True{}:
      bd_keep(bd_rev(xs), k, b, tc)

def bd_window(c: Bd.Cap, x: Bd.Body) -> Bd.Win:
  match c:
    case Bd.Cap{b, k, t}:
      match x:
        case Bd.Body{xs, o, hc, tc, mc}:
          bd_window.go(t, k, b, xs, hc, tc)

def bd_look(s: Bd.St, +x: Bd.Body) -> Bd.St & Bd.Seen:
  match s:
    case Bd.St{+c, +b, +nl, +op, sd}:
      bd_look.of(c, b, nl, op, x, bd_total(bd_body_lines(x)), bd_window(c, x))

law bound_look_exact:
  for +s: Bd.St
  for +x: Bd.Body
  {Bd.look(s, x) == bd_look(s, x) : Bd.St & Bd.Seen}
