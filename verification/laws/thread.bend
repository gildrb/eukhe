import Base
import ../bend/thread.bend as Th
import ../bend/ffi_thread.bend as FTh
import ../bend/wire.bend as Wr
import ../spec/memory/thread.bend as S
import ./base.bend as LawsBase

def sp_w_req(q: FTh.Req, rest: String) -> String:
  match q:
    case FTh.Req{t, v, xs}:
      LawsBase.wire_spell_nats(t <> v <> xs, rest)

def sp_fit_req(q: FTh.Req) -> Bool:
  match q:
    case FTh.Req{+t, +v, +xs}:
      Bool.and(LawsBase.wire_fits(List.length(&2, Nat, t <> v <> xs)), LawsBase.wire_nats_fit(t <> v <> xs))

def sp_w_reply(q: FTh.Req) -> String:
  match q:
    case FTh.Req{t, v, xs}:
      Wr.put_nat(Th.history_lines(t, v, xs), "")

def sp_leading(q: FTh.Req, +n: Nat) -> Bool:
  match q:
    case FTh.Req{t, v, xs}:
      S.leading(Nat.sub(t, v), xs, n)

def sp_head(p: Th.Pin) -> Nat:
  match p:
    case Th.Pin{h, v}:
      h

def sp_view(p: Th.Pin) -> List<&2, Th.Span>:
  match p:
    case Th.Pin{h, v}:
      v

def sp_inside(+n: Nat, view: List<&2, Th.Span>) -> Bool:
  match view:
    case Nil{}:
      True{}
    case sp <> t:
      match sp:
        case Th.Span{st, c}:
          Bool.and(Nat.is_le(Nat.add(st, c), n), sp_inside(n, t))

law thread_log_one:
  for +s: Nat
  for +o: Nat
  for +body: Nat
  for other: {Nat.is_eq(o, s) == False{} : Bool}
  {Th.log(s, [Th.Msg{s, body}]) == [Th.Msg{s, body}] : List<&2, Th.Msg>} & {Th.log(s, [Th.Msg{o, body}]) == [] : List<&2, Th.Msg>}

law thread_log_append:
  for +s: Nat
  for a: List<&2, Th.Msg>
  for +b: List<&2, Th.Msg>
  {Th.log(s, List.append(&2, Th.Msg, a, b)) == List.append(&2, Th.Msg, Th.log(s, a), Th.log(s, b)) : List<&2, Th.Msg>}

law thread_request_own:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +view: List<&2, Th.Span>
  for +w: Nat
  {S.items_own(s, Th.request(s, evs, view, w)) == True{} : Bool}

law thread_newest_verbatim:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +view: List<&2, Th.Span>
  for +w: Nat
  exs hist: List<&2, Th.Item>
  exs old: List<&2, Th.Msg>
  exs new: List<&2, Th.Msg>
  {Th.request(s, evs, view, w) == List.append(&2, Th.Item, hist, S.turns(new)) : List<&2, Th.Item>} & ({S.no_turns(hist) == True{} : Bool} & ({S.chat(s, evs) == List.append(&2, Th.Msg, old, new) : List<&2, Th.Msg>} & {List.length(&2, Th.Msg, old) == S.end(S.chat(s, evs), w) : Nat}))

law thread_history_before:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +view: List<&2, Th.Span>
  for +w: Nat
  {S.lines_before(S.end(S.chat(s, evs), w), Th.request(s, evs, view, w)) == True{} : Bool}

law thread_history_kept:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +view: List<&2, Th.Span>
  for +w: Nat
  for asc: {S.ascending(S.view_starts(view)) == True{} : Bool}
  {S.line_starts(Th.request(s, evs, view, w)) == S.before(S.end(S.chat(s, evs), w), S.view_starts(view)) : List<&2, Nat>}

law thread_history_lines_run:
  for +t: Nat
  for +v: Nat
  for +xs: List<&2, Nat>
  {S.leading(Nat.sub(t, v), xs, Th.history_lines(t, v, xs)) == True{} : Bool}

law thread_history_lines_example:
  {[Th.history_lines(10n, 3n, [0n, 4n, 6n, 7n]), Th.history_lines(10n, 3n, [0n, 8n]), Th.history_lines(5n, 9n, [0n, 1n]), Th.history_lines(10n, 0n, [0n, 4n, 8n]), Th.history_lines(10n, 3n, [8n, 0n])] == [3n, 1n, 0n, 3n, 0n] : List<&2, Nat>}

law thread_request_example:
  {Th.request(1n, [Th.Msg{1n, 10n}, Th.Msg{2n, 20n}, Th.Msg{1n, 11n}, Th.Msg{1n, 12n}, Th.Msg{2n, 21n}, Th.Msg{1n, 13n}], [Th.Span{0n, 2n}, Th.Span{2n, 1n}, Th.Span{3n, 1n}], 3n) == [Th.Line{0n, [Th.Msg{1n, 10n}, Th.Msg{1n, 11n}]}, Th.Turn{Th.Msg{1n, 11n}}, Th.Turn{Th.Msg{1n, 12n}}, Th.Turn{Th.Msg{1n, 13n}}] : List<&2, Th.Item>}

law thread_request_lines:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +view: List<&2, Th.Span>
  for +w: Nat
  {S.lines_match(view, S.chat(s, evs), S.end(S.chat(s, evs), w), Th.request(s, evs, view, w)) == True{} : Bool}

law thread_request_covers_example:
  {Th.request(1n, [Th.Msg{1n, 10n}, Th.Msg{1n, 11n}, Th.Msg{1n, 12n}, Th.Msg{1n, 13n}, Th.Msg{1n, 14n}, Th.Msg{1n, 15n}], [Th.Span{0n, 2n}, Th.Span{2n, 2n}], 2n) == [Th.Line{0n, [Th.Msg{1n, 10n}, Th.Msg{1n, 11n}]}, Th.Line{2n, [Th.Msg{1n, 12n}, Th.Msg{1n, 13n}]}, Th.Turn{Th.Msg{1n, 14n}}, Th.Turn{Th.Msg{1n, 15n}}] : List<&2, Th.Item>}

law thread_pin_new_head:
  for +p: Th.Pin
  for +h: Nat
  for +fresh: List<&2, Th.Span>
  for s: Nat
  for evs: List<&2, Th.Msg>
  for w: Nat
  for moved: {Nat.is_eq(sp_head(p), h) == False{} : Bool}
  {Th.request(s, evs, sp_view(Th.pin(p, h, fresh)), w) == Th.request(s, evs, fresh, w) : List<&2, Th.Item>} & {sp_head(Th.pin(p, h, fresh)) == h : Nat}

law thread_request_prefix_kept:
  for +s: Nat
  for +evs: List<&2, Th.Msg>
  for +more: List<&2, Th.Msg>
  for +p: Th.Pin
  for +h: Nat
  for +fresh: List<&2, Th.Span>
  for +again: List<&2, Th.Span>
  for +w: Nat
  for inside: {sp_inside(List.length(&2, Th.Msg, S.chat(s, evs)), sp_view(Th.pin(p, h, fresh))) == True{} : Bool}
  {Th.request(s, List.append(&2, Th.Msg, evs, more), sp_view(Th.pin(Th.pin(p, h, fresh), h, again)), Nat.add(w, List.length(&2, Th.Msg, S.chat(s, more)))) == List.append(&2, Th.Item, Th.request(s, evs, sp_view(Th.pin(p, h, fresh)), w), S.turns(S.chat(s, more))) : List<&2, Th.Item>}

law thread_pin_example:
  {[Th.pin(Th.Pin{3n, [Th.Span{0n, 2n}]}, 3n, [Th.Span{0n, 4n}]), Th.pin(Th.Pin{3n, [Th.Span{0n, 2n}]}, 5n, [Th.Span{0n, 4n}])] == [Th.Pin{3n, [Th.Span{0n, 2n}]}, Th.Pin{5n, [Th.Span{0n, 4n}]}] : List<&2, Th.Pin>}

law thread_history_lines_is_model:
  for +q: FTh.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FTh.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law thread_entry_reads:
  for +q: FTh.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  {FTh.get_req(sp_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FTh.Req>}

law thread_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTh.ffi(s)) == False{} : Bool}
  exs r: FTh.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law thread_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FTh.ffi(s)) == True{} : Bool}
  {FTh.ffi(s) == Wr.err("thread: malformed request") : String}

law thread_entry_example:
  {[FTh.ffi("5,10,3,0,4,6,"), FTh.ffi("2,5,9,"), FTh.ffi("1,10,"), FTh.ffi("2,10,3,x")] == ["3,", "0,", Wr.err("thread: malformed request"), Wr.err("thread: malformed request")] : List<&2, String>}

law thread_entry_spec:
  for +q: FTh.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  exs n: Nat
  {FTh.ffi(sp_w_req(q, "")) == Wr.put_nat(n, "") : String} & {sp_leading(q, n) == True{} : Bool}
