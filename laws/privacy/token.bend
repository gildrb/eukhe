import Base
import ../../bend/privacy/token.bend as Tk
import ../../spec/harness/privacy.bend as S
import ../../spec/harness/privacy_map.bend as Sm

law privacy_classes:
  for +c: Tk.Class
  {Tk.reversible(c) == S.reversible(c) : Bool}

law privacy_round_trip_exact:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  {Tk.restore(Tk.Out.m(Tk.scrub(m, xs)), Tk.Out.ys(Tk.scrub(m, xs))) == S.mask(xs) : List<&2, Tk.Seg>}

law privacy_round_trip:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  for +ok: {S.no_secret(xs) == True{} : Bool}
  {Tk.restore(Tk.Out.m(Tk.scrub(m, xs)), Tk.Out.ys(Tk.scrub(m, xs))) == S.raw(xs) : List<&2, Tk.Seg>}

law privacy_scrub_hides:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  {S.erase(Tk.Out.ys(Tk.scrub(m, xs))) == S.shape(xs) : List<&2, Tk.Seg>}

law privacy_secret_never_restored:
  for +m: Tk.Book
  for +ys: List<&2, Tk.Seg>
  {S.creds(Tk.restore(m, ys)) == S.creds(ys) : List<&2, Tk.Seg>}

law privacy_token_stable:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  {Tk.scrub(Tk.Out.m(Tk.scrub(m, xs)), xs) == Tk.scrub(m, xs) : Tk.Out}

law privacy_tokens_kept:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  for +c: Tk.Class
  for +i: Nat
  for +v: String
  for +h: {Tk.restore_tok(m, c, i) == Some{v} : Maybe<&2, String>}
  {Tk.restore_tok(Tk.Out.m(Tk.scrub(m, xs)), c, i) == Some{v} : Maybe<&2, String>}

law privacy_map_scrub_spec:
  for +b: Tk.Book
  for +vs: List<&2, Tk.Val>
  for +ok: {Sm.book_distinct(b) == True{} : Bool}
  {Tk.scrub_vals(vs, b) == Sm.scrub_vals(vs, b) : Tk.Toks}

law privacy_map_restore_spec:
  for +b: Tk.Book
  for +rs: List<&2, Tk.Ref>
  {Tk.restore_toks(rs, b) == Sm.restore_toks(rs, b) : List<&2, Maybe<&2, String>>}

law privacy_map_distinct_kept:
  for +b: Tk.Book
  for +vs: List<&2, Tk.Val>
  for +ok: {Sm.book_distinct(b) == True{} : Bool}
  {Sm.book_distinct(Tk.Book.empty()) == True{} : Bool} & {Sm.book_distinct(Sm.toks_book(Sm.scrub_vals(vs, b))) == True{} : Bool}

law privacy_scrub_text_spec:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  for +ok: {Sm.book_distinct(m) == True{} : Bool}
  {Tk.scrub(m, xs) == Sm.scrub_text(xs, m) : Tk.Out}

law privacy_scrub_text_stepper:
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  {Tk.scrub(m, xs) == Sm.text(xs, Tk.scrub_vals(Sm.vals(xs), m)) : Tk.Out}

law privacy_restore_text_spec:
  for +m: Tk.Book
  for +ys: List<&2, Tk.Seg>
  {Tk.restore(m, ys) == Sm.restore_text(ys, m) : List<&2, Tk.Seg>}

law privacy_restore_tok_spec:
  for +m: Tk.Book
  for +c: Tk.Class
  for +i: Nat
  {Tk.restore_tok(m, c, i) == Sm.restore1(m, c, i) : Maybe<&2, String>}

law privacy_send_spec:
  for +ts: List<&2, Bool>
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  for +ok: {Sm.book_distinct(m) == True{} : Bool}
  {Tk.send(ts, m, xs) == Sm.send(ts, m, xs) : Tk.Sent}

law privacy_failover_raw:
  for +ts: List<&2, Bool>
  for +m: Tk.Book
  for +xs: List<&2, Tk.Piece>
  {Tk.Sent.yss(Tk.send(ts, m, xs)) == S.sends(ts, Tk.Out.ys(Tk.scrub(m, xs)), S.raw(xs)) : List<&2, List<&2, Tk.Seg>>}

def round_text() -> List<&2, Tk.Piece>:
  [Tk.Plain{"ssh "}, Tk.Value{Tk.Ip{}, "203.0.113.7"}, Tk.Plain{" key "}, Tk.Value{Tk.ApiKey{}, "sk-abc"}, Tk.Value{Tk.Ip{}, "IP_1"}, Tk.Value{Tk.Ip{}, "203.0.113.7"}]

law privacy_round_trip_example:
  {Tk.Out.ys(Tk.scrub(Tk.Book.empty(), round_text())) == [Tk.Txt{"ssh "}, Tk.Tok{Tk.Ip{}, 1n}, Tk.Txt{" key "}, Tk.Hash{Tk.ApiKey{}, "sk-abc"}, Tk.Tok{Tk.Ip{}, 2n}, Tk.Tok{Tk.Ip{}, 1n}] : List<&2, Tk.Seg>} & {Tk.restore(Tk.Out.m(Tk.scrub(Tk.Book.empty(), round_text())), Tk.Out.ys(Tk.scrub(Tk.Book.empty(), round_text()))) == [Tk.Txt{"ssh "}, Tk.Clear{Tk.Ip{}, "203.0.113.7"}, Tk.Txt{" key "}, Tk.Hash{Tk.ApiKey{}, "sk-abc"}, Tk.Clear{Tk.Ip{}, "IP_1"}, Tk.Clear{Tk.Ip{}, "203.0.113.7"}] : List<&2, Tk.Seg>}

law privacy_failover_example:
  {Tk.Sent.yss(Tk.send([True{}, False{}, True{}], Tk.Book.empty(), [Tk.Plain{"ping "}, Tk.Value{Tk.Ip{}, "10.0.0.7"}])) == [[Tk.Txt{"ping "}, Tk.Tok{Tk.Ip{}, 1n}], [Tk.Txt{"ping "}, Tk.Clear{Tk.Ip{}, "10.0.0.7"}], [Tk.Txt{"ping "}, Tk.Tok{Tk.Ip{}, 1n}]] : List<&2, List<&2, Tk.Seg>>}

def classes_text() -> List<&2, Tk.Piece>:
  [Tk.Value{Tk.Email{}, "ann@x.io"}, Tk.Plain{" from "}, Tk.Value{Tk.Ip{}, "203.0.113.7"}]

law privacy_scrub_classes_example:
  {Tk.Out.ys(Tk.scrub(Tk.Book.empty(), classes_text())) == [Tk.Tok{Tk.Email{}, 1n}, Tk.Txt{" from "}, Tk.Tok{Tk.Ip{}, 1n}] : List<&2, Tk.Seg>} & {Tk.restore_tok(Tk.Out.m(Tk.scrub(Tk.Book.empty(), classes_text())), Tk.Ip{}, 1n) == Some{"203.0.113.7"} : Maybe<&2, String>}
