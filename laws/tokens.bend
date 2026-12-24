import Base
import ../bend/tokens.bend as Tk
import ../bend/color.bend as Co
import ../bend/ffi_tokens.bend as FT
import ../bend/wire.bend as Wr

law tokens_paired:
  for t: Tk.Tone
  for m: Tk.Mode
  {Maybe.is_some(&2, Tk.Col, Tk.find(t, Tk.palette(m))) == True{} : Bool}

law tokens_legible:
  for m: Tk.Mode
  for +pre: List<&2, Tk.Ink>
  for p: Tk.Ink
  for +post: List<&2, Tk.Ink>
  for split: {Tk.pairs() == List.append(&2, Tk.Ink, pre, p <> post) : List<&2, Tk.Ink>}
  {Tk.readable(m, p) == True{} : Bool}

law tokens_layers_ordered:
  {Tk.ascends(Tk.layers()) == True{} : Bool}

law tokens_space_ascends:
  {Tk.ascends(Tk.space()) == True{} : Bool}

law tokens_type_ascends:
  {Bool.and(Tk.ascends(Tk.sizes()), Tk.ascends(Tk.lines())) == True{} : Bool}

type Shown is Data:
  Shown{name: String, lines: List<&2, String>}

def rd.lines(n: String, r: Wr.Dec<List<&2, String>>) -> Wr.Dec<Shown>:
  match r:
    case Wr.Got{ls, s}:
      Wr.Got{Shown{n, ls}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def rd.name(r: Wr.Dec<String>) -> Wr.Dec<Shown>:
  match r:
    case Wr.Got{n, s}:
      rd.lines(n, Wr.get_list(~String, ~Wr.get_str, s))
    case Wr.Bad{}:
      Wr.Bad{}

def rd.block(s: String) -> Wr.Dec<Shown>:
  rd.name(Wr.get_str(s))

def digit.hit(b: Bool, i: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{i}
    case False{}:
      None{}

def digit.go(+c: Char, ds: String, +i: Nat) -> Maybe<&2, Nat>:
  match ds:
    case SNil{}:
      None{}
    case SCon{d, rest}:
      Maybe.or(&2, Nat, digit.hit(Char.is_eq(d, c), i), digit.go(c, rest, 1n+i))

def digit(c: Char, ds: String) -> Maybe<&2, Nat>:
  digit.go(c, ds, 0n)

def keep(ok: Bool, s: String) -> Maybe<&2, String>:
  match ok:
    case True{}:
      Some{s}
    case False{}:
      None{}

def want(+p: String, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{+s}:
      keep(String.starts_with(s, p), String.drop(s, String.length(p)))

def dec.sel(d: Maybe<&2, Nat>, stop: Nat & String, more: Nat & String) -> Nat & String:
  match d:
    case None{}:
      stop
    case Some{x}:
      more

def dec.go(s: String, +v: Nat) -> Nat & String:
  match s:
    case SNil{}:
      (v, SNil{})
    case SCon{+c, +t}:
      dec.sel(digit(c, "0123456789"), (v, SCon{c, t}), dec.go(t, Nat.add(Nat.mul(10n, v), Maybe.default(&2, Nat, digit(c, "0123456789"), 0n))))

def dec.got(+n: Nat, r: Nat & String) -> Maybe<&2, String>:
  (v, s) = r
  keep(Nat.is_eq(v, n), s)

def dec.first(+n: Nat, d: Maybe<&2, Nat>, t: String) -> Maybe<&2, String>:
  match d:
    case None{}:
      None{}
    case Some{x}:
      dec.got(n, dec.go(t, x))

def want_dec(+n: Nat, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      match s:
        case SNil{}:
          None{}
        case SCon{c, t}:
          dec.first(n, digit(c, "0123456789"), t)

def want_hex.of(+n: Nat, h: Maybe<&2, Nat>, l: Maybe<&2, Nat>, rest: String) -> Maybe<&2, String>:
  match h:
    case None{}:
      None{}
    case Some{x}:
      match l:
        case None{}:
          None{}
        case Some{y}:
          keep(Nat.is_eq(Nat.add(Nat.mul(16n, x), y), n), rest)

def want_hex(+n: Nat, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      match s:
        case SNil{}:
          None{}
        case SCon{a, t}:
          match t:
            case SNil{}:
              None{}
            case SCon{b, u}:
              want_hex.of(n, digit(a, "0123456789abcdef"), digit(b, "0123456789abcdef"), u)

def want_alpha.two(+n: Nat, +x: Nat, d: Maybe<&2, Nat>, t: String, u: String) -> Maybe<&2, String>:
  match d:
    case None{}:
      keep(Nat.is_eq(Nat.mul(10n, x), n), t)
    case Some{y}:
      keep(Nat.is_eq(Nat.add(Nat.mul(10n, x), y), n), u)

def want_alpha.second(+n: Nat, +x: Nat, s: String) -> Maybe<&2, String>:
  match s:
    case SNil{}:
      keep(Nat.is_eq(Nat.mul(10n, x), n), SNil{})
    case SCon{+c, +u}:
      want_alpha.two(n, x, digit(c, "0123456789"), SCon{c, u}, u)

def want_alpha.first(+n: Nat, d: Maybe<&2, Nat>, t: String) -> Maybe<&2, String>:
  match d:
    case None{}:
      None{}
    case Some{x}:
      want_alpha.second(n, x, t)

def want_alpha.digits(+n: Nat, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      match s:
        case SNil{}:
          None{}
        case SCon{c, t}:
          want_alpha.first(n, digit(c, "0123456789"), t)

def want_alpha(+n: Nat, m: Maybe<&2, String>) -> Maybe<&2, String>:
  want_alpha.digits(n, want("0.", m))

def want_if(ok: Bool, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match ok:
    case True{}:
      m
    case False{}:
      None{}

def want_css(+r: Nat, +g: Nat, +b: Nat, +a: Nat, +m: Maybe<&2, String>) -> Maybe<&2, String>:
  Maybe.or(&2, String, want_if(Nat.is_eq(a, 100n), want_hex(b, want_hex(g, want_hex(r, want("#", m))))), want(")", want_alpha(a, want(" / ", want_dec(b, want(" ", want_dec(g, want(" ", want_dec(r, want("rgb(", m))))))))))

def at_end(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      String.is_empty(s)

def pal_line(l: String, e: Tk.Entry) -> Bool:
  match e:
    case Tk.Entry{t, c}:
      match c:
        case Tk.Col{rgb, a}:
          match rgb:
            case Co.Rgb{r, g, b}:
              at_end(want("\",", want_css(U32.to_nat(r), U32.to_nat(g), U32.to_nat(b), U32.to_nat(a), want(": \"", want(Tk.Tone.name(t), want("  ", Some{l}))))))

def step_line(z: Bool, l: String, x: Tk.Step) -> Bool:
  match z:
    case True{}:
      match x:
        case Tk.Step{n, v}:
          at_end(want(",", want_dec(U32.to_nat(v), want(": ", want(n, want("  ", Some{l}))))))
    case False{}:
      match x:
        case Tk.Step{n, v}:
          at_end(want("px\",", want_dec(U32.to_nat(v), want(": \"", want(n, want("  ", Some{l}))))))

def pal_ok(ls: List<&2, String>, es: List<&2, Tk.Entry>) -> Bool:
  match ls:
    case Nil{}:
      List.is_empty(&2, Tk.Entry, es)
    case l <> rest:
      match es:
        case Nil{}:
          False{}
        case e <> more:
          Bool.and(pal_line(l, e), pal_ok(rest, more))

def steps_ok(+z: Bool, ls: List<&2, String>, xs: List<&2, Tk.Step>) -> Bool:
  match ls:
    case Nil{}:
      List.is_empty(&2, Tk.Step, xs)
    case l <> rest:
      match xs:
        case Nil{}:
          False{}
        case x <> more:
          Bool.and(step_line(z, l, x), steps_ok(z, rest, more))

type Wanted is Data:
  WPal{name: String, es: List<&2, Tk.Entry>}
  WSteps{name: String, z: Bool, xs: List<&2, Tk.Step>}

def wanted() -> List<&2, Wanted>:
  [WPal{"lightPalette", Tk.palette(Tk.Light{})}, WPal{"darkPalette", Tk.palette(Tk.Dark{})}, WSteps{"space", False{}, Tk.space()}, WSteps{"type", False{}, List.append(&2, Tk.Step, Tk.sizes(), Tk.lines())}, WSteps{"layer", True{}, Tk.layers()}]

def block_ok(b: Shown, w: Wanted) -> Bool:
  match b:
    case Shown{n, ls}:
      match w:
        case WPal{wn, es}:
          Bool.and(String.eq(n, wn), pal_ok(ls, es))
        case WSteps{wn, z, xs}:
          Bool.and(String.eq(n, wn), steps_ok(z, ls, xs))

def blocks_ok(bs: List<&2, Shown>, ws: List<&2, Wanted>) -> Bool:
  match bs:
    case Nil{}:
      List.is_empty(&2, Wanted, ws)
    case b <> rest:
      match ws:
        case Nil{}:
          False{}
        case w <> more:
          Bool.and(block_ok(b, w), blocks_ok(rest, more))

def reply_ok(r: Wr.Dec<List<&2, Shown>>) -> Bool:
  match r:
    case Wr.Got{bs, rest}:
      Bool.and(String.is_empty(rest), blocks_ok(bs, wanted()))
    case Wr.Bad{}:
      False{}

law tokens_ffi_reads_back:
  {reply_ok(Wr.get_list(~Shown, ~rd.block, FT.ffi("0,"))) == True{} : Bool}

law tokens_ffi_refuses:
  for +s: String
  for no: {String.eq(s, "0,") == False{} : Bool}
  {FT.ffi(s) == SCon{'E', SCon{' ', "tokens: malformed request"}} : String}

law tokens_ffi_example:
  {String.take(FT.ffi("0,"), 86n) == "5,12,lightPalette17,16,  bg: \"#ffffff\",21,  sidebar: \"#f9f9f9\",20,  raised: \"#ffffff\"," : String} &
  {FT.ffi("1,") == SCon{'E', SCon{' ', "tokens: malformed request"}} : String} &
  {FT.ffi("0,0,") == SCon{'E', SCon{' ', "tokens: malformed request"}} : String}

def palette_tones(es: List<&2, Tk.Entry>) -> List<&2, Tk.Tone>:
  match es:
    case Nil{}:
      Nil{}
    case Tk.Entry{t, c} <> rest:
      t <> palette_tones(rest)

law tokens_palette_tones:
  for m: Tk.Mode
  {palette_tones(Tk.palette(m)) == [Tk.Bg{}, Tk.Sidebar{}, Tk.Raised{}, Tk.Surface{}, Tk.Hover{}, Tk.Primary{}, Tk.Secondary{}, Tk.Tertiary{}, Tk.Hairline{}, Tk.Scrim{}, Tk.Danger{}, Tk.Selection{}, Tk.Scrollbar{}, Tk.ShadowNear{}, Tk.ShadowFar{}, Tk.ShadowDrawer{}, Tk.ShadowLatest{}] : List<&2, Tk.Tone>}

law tokens_ascends_sound:
  for +pre: List<&2, Tk.Step>
  for n: String
  for +v: U32
  for k: String
  for +w: U32
  for post: List<&2, Tk.Step>
  for ok: {Tk.ascends(List.append(&2, Tk.Step, pre, Tk.Step{n, v} <> Tk.Step{k, w} <> post)) == True{} : Bool}
  {U32.is_lt(v, w) == True{} : Bool}

def tone_same(a: Tk.Tone, b: Tk.Tone) -> Bool:
  match a b:
    case Tk.Bg{} Tk.Bg{}:
      True{}
    case Tk.Sidebar{} Tk.Sidebar{}:
      True{}
    case Tk.Raised{} Tk.Raised{}:
      True{}
    case Tk.Surface{} Tk.Surface{}:
      True{}
    case Tk.Hover{} Tk.Hover{}:
      True{}
    case Tk.Primary{} Tk.Primary{}:
      True{}
    case Tk.Secondary{} Tk.Secondary{}:
      True{}
    case Tk.Tertiary{} Tk.Tertiary{}:
      True{}
    case Tk.Hairline{} Tk.Hairline{}:
      True{}
    case Tk.Scrim{} Tk.Scrim{}:
      True{}
    case Tk.Danger{} Tk.Danger{}:
      True{}
    case Tk.Selection{} Tk.Selection{}:
      True{}
    case Tk.Scrollbar{} Tk.Scrollbar{}:
      True{}
    case Tk.ShadowNear{} Tk.ShadowNear{}:
      True{}
    case Tk.ShadowFar{} Tk.ShadowFar{}:
      True{}
    case Tk.ShadowDrawer{} Tk.ShadowDrawer{}:
      True{}
    case Tk.ShadowLatest{} Tk.ShadowLatest{}:
      True{}
    case _ _:
      False{}

def absent(+t: Tk.Tone, es: List<&2, Tk.Entry>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Tk.Entry{k, c} <> rest:
      Bool.and(Bool.not(tone_same(k, t)), absent(t, rest))

law tokens_find_first:
  for +t: Tk.Tone
  for +pre: List<&2, Tk.Entry>
  for +c: Tk.Col
  for +post: List<&2, Tk.Entry>
  for no: {absent(t, pre) == True{} : Bool}
  {Tk.find(t, List.append(&2, Tk.Entry, pre, Tk.Entry{t, c} <> post)) == Some{c} : Maybe<&2, Tk.Col>}

def find_spec.at(hit: Bool, c: Tk.Col, later: Maybe<&2, Tk.Col>) -> Maybe<&2, Tk.Col>:
  match hit:
    case True{}:
      Some{c}
    case False{}:
      later

def find_spec(+t: Tk.Tone, xs: List<&2, Tk.Entry>) -> Maybe<&2, Tk.Col>:
  match xs:
    case Nil{}:
      None{}
    case Tk.Entry{k, c} <> rest:
      find_spec.at(tone_same(k, t), c, find_spec(t, rest))

law tokens_readable_wcag:
  for +m: Tk.Mode
  for +fg: Tk.Tone
  for +bg: Tk.Tone
  for +x: Co.Rgb
  for +ax: U32
  for +y: Co.Rgb
  for +ay: U32
  for +hf: {Tk.find(fg, Tk.palette(m)) == Some{Tk.Col{x, ax}} : Maybe<&2, Tk.Col>}
  for +hb: {Tk.find(bg, Tk.palette(m)) == Some{Tk.Col{y, ay}} : Maybe<&2, Tk.Col>}
  {Tk.readable(m, Tk.Ink{fg, bg, Tk.Prose{}}) == Co.contrast_ge(x, y, 9, 2) : Bool} & {Tk.readable(m, Tk.Ink{fg, bg, Tk.Caption{}}) == Co.contrast_ge(x, y, 3, 1) : Bool}

def must_pairs() -> List<&2, Tk.Ink>:
  [Tk.Ink{Tk.Primary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Surface{}, Tk.Caption{}}, Tk.Ink{Tk.Tertiary{}, Tk.Hover{}, Tk.Caption{}}, Tk.Ink{Tk.Bg{}, Tk.Primary{}, Tk.Prose{}}, Tk.Ink{Tk.Bg{}, Tk.Secondary{}, Tk.Prose{}}, Tk.Ink{Tk.Bg{}, Tk.Danger{}, Tk.Prose{}}]

def need_same(a: Tk.Need, b: Tk.Need) -> Bool:
  match a b:
    case Tk.Prose{} Tk.Prose{}:
      True{}
    case Tk.Caption{} Tk.Caption{}:
      True{}
    case _ _:
      False{}

def ink_same(a: Tk.Ink, b: Tk.Ink) -> Bool:
  match a:
    case Tk.Ink{f, g, n}:
      match b:
        case Tk.Ink{f2, g2, n2}:
          Bool.and(tone_same(f, f2), Bool.and(tone_same(g, g2), need_same(n, n2)))

def ink_in(+p: Tk.Ink, ps: List<&2, Tk.Ink>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case q <> rest:
      Bool.or(ink_same(p, q), ink_in(p, rest))

def inks_within(xs: List<&2, Tk.Ink>, +ys: List<&2, Tk.Ink>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case p <> rest:
      Bool.and(ink_in(p, ys), inks_within(rest, ys))

law tokens_pairs_cover:
  {inks_within(must_pairs(), Tk.pairs()) == True{} : Bool}

def opaque_spec(m: Maybe<&2, Tk.Col>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{c}:
      match c:
        case Tk.Col{x, a}:
          U32.is_eq(a, 100)

def inks_opaque(+es: List<&2, Tk.Entry>, ps: List<&2, Tk.Ink>) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case Tk.Ink{fg, bg, n} <> rest:
      Bool.and(Bool.and(opaque_spec(find_spec(fg, es)), opaque_spec(find_spec(bg, es))), inks_opaque(es, rest))

law tokens_ink_opaque:
  for m: Tk.Mode
  {inks_opaque(Tk.palette(m), Tk.pairs()) == True{} : Bool}

law tokens_names_distinct:
  for +a: Tk.Tone
  for +b: Tk.Tone
  for same: {Tk.Tone.name(a) == Tk.Tone.name(b) : String}
  {a == b : Tk.Tone}

def channels_ok(es: List<&2, Tk.Entry>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Tk.Entry{t, c} <> rest:
      match c:
        case Tk.Col{rgb, a}:
          match rgb:
            case Co.Rgb{r, g, b}:
              Bool.and(Bool.and(U32.is_le(r, 255), Bool.and(U32.is_le(g, 255), Bool.and(U32.is_le(b, 255), U32.is_le(a, 100)))), channels_ok(rest))

law tokens_channels_in_range:
  for m: Tk.Mode
  {channels_ok(Tk.palette(m)) == True{} : Bool}

def step_names(xs: List<&2, Tk.Step>) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case Tk.Step{n, v} <> rest:
      n <> step_names(rest)

def name_absent(+n: String, ns: List<&2, String>) -> Bool:
  match ns:
    case Nil{}:
      True{}
    case x <> rest:
      Bool.and(Bool.not(String.eq(x, n)), name_absent(n, rest))

def names_distinct(ns: List<&2, String>) -> Bool:
  match ns:
    case Nil{}:
      True{}
    case +n <> +rest:
      Bool.and(name_absent(n, rest), names_distinct(rest))

law tokens_scale_keys_distinct:
  {Bool.and(names_distinct(step_names(Tk.space())), Bool.and(names_distinct(step_names(Tk.layers())), names_distinct(step_names(List.append(&2, Tk.Step, Tk.sizes(), Tk.lines()))))) == True{} : Bool}

def ident.letter(+x: U32) -> Bool:
  Bool.or(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), Bool.and(U32.is_le(97, x), U32.is_le(x, 122)))

def ident.char(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(ident.letter(x), Bool.and(U32.is_le(48, x), U32.is_le(x, 57)))

def ident.rest(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ident.char(c), ident.rest(t))

def ident(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      match c:
        case Chr{x}:
          Bool.and(ident.letter(x), ident.rest(t))

def idents(ns: List<&2, String>) -> Bool:
  match ns:
    case Nil{}:
      True{}
    case n <> rest:
      Bool.and(ident(n), idents(rest))

law tokens_scale_keys_plain:
  {idents(step_names(List.append(&2, Tk.Step, Tk.space(), List.append(&2, Tk.Step, Tk.layers(), List.append(&2, Tk.Step, Tk.sizes(), Tk.lines()))))) == True{} : Bool}

def alphas_visible(es: List<&2, Tk.Entry>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case Tk.Entry{t, c} <> rest:
      match c:
        case Tk.Col{rgb, a}:
          Bool.and(U32.is_le(1, a), alphas_visible(rest))

def steps_at_most(xs: List<&2, Tk.Step>, +top: U32) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Tk.Step{n, v} <> rest:
      Bool.and(U32.is_le(v, top), steps_at_most(rest, top))

law tokens_alpha_visible:
  for m: Tk.Mode
  {alphas_visible(Tk.palette(m)) == True{} : Bool}

law tokens_layers_in_range:
  {steps_at_most(Tk.layers(), 2147483647) == True{} : Bool}

law tokens_px_in_range:
  {steps_at_most(List.append(&2, Tk.Step, Tk.space(), List.append(&2, Tk.Step, Tk.sizes(), Tk.lines())), 1048576) == True{} : Bool}

law tokens_type_in_range:
  {steps_at_most(List.append(&2, Tk.Step, Tk.sizes(), Tk.lines()), 10000) == True{} : Bool}

def spec.hex(n: Nat) -> Char:
  Maybe.default(&2, Char, String.get("0123456789abcdef", n), '?')

def spec.units(u: Nat) -> String:
  match u:
    case 0n:
      ""
    case 1n+k:
      String.from_list([spec.hex(1n+k)])

def spec.alpha(a: U32) -> String:
  +n = U32.to_nat(a)
  String.concat(["0.", String.from_list([spec.hex(Nat.div(n, 10n))]), spec.units(Nat.mod(n, 10n))])

def spec.byte(x: U32, rest: String) -> String:
  +n = U32.to_nat(x)
  SCon{spec.hex(Nat.div(n, 16n)), SCon{spec.hex(Nat.mod(n, 16n)), rest}}

def spec.css.of(opaque: Bool, +r: U32, +g: U32, +b: U32, a: U32) -> String:
  match opaque:
    case True{}:
      SCon{'#', spec.byte(r, spec.byte(g, spec.byte(b, "")))}
    case False{}:
      String.concat(["rgb(", U32.show(r), " ", U32.show(g), " ", U32.show(b), " / ", spec.alpha(a), ")"])

def spec.css(c: Tk.Col) -> String:
  match c:
    case Tk.Col{Co.Rgb{r, g, b}, +a}:
      spec.css.of(Nat.is_eq(U32.to_nat(a), 100n), r, g, b, a)

def spec.key(k: String, v: String) -> String:
  String.concat(["  ", k, ": ", v, ","])

def spec.palette(es: List<&2, Tk.Entry>) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case Tk.Entry{t, c} <> rest:
      spec.key(Tk.Tone.name(t), String.concat(["\"", spec.css(c), "\""])) <> spec.palette(rest)

def spec.px(xs: List<&2, Tk.Step>) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case Tk.Step{n, v} <> rest:
      spec.key(n, String.concat(["\"", U32.show(v), "px\""])) <> spec.px(rest)

def spec.z(xs: List<&2, Tk.Step>) -> List<&2, String>:
  match xs:
    case Nil{}:
      Nil{}
    case Tk.Step{n, v} <> rest:
      spec.key(n, U32.show(v)) <> spec.z(rest)

def spell_lines(ls: List<&2, String>, rest: String) -> String:
  Wr.put_list(~String, ~Wr.put_str, ls, rest)

def spell_blocks() -> String:
  Wr.put_nat(5n, Wr.put_str("lightPalette", spell_lines(spec.palette(Tk.palette(Tk.Light{})), Wr.put_str("darkPalette", spell_lines(spec.palette(Tk.palette(Tk.Dark{})), Wr.put_str("space", spell_lines(spec.px(Tk.space()), Wr.put_str("type", spell_lines(List.append(&2, String, spec.px(Tk.sizes()), spec.px(Tk.lines())), Wr.put_str("layer", spell_lines(spec.z(Tk.layers()), "")))))))))))

law tokens_ffi_blocks:
  {FT.ffi(Wr.put_nat(0n, "")) == spell_blocks() : String}

def read_req.tag(t: Nat, s: String) -> Bool:
  match t:
    case 0n:
      Wr.end(s)
    case 1n+p:
      False{}

def read_req.go(r: Wr.Dec<Nat>) -> Bool:
  match r:
    case Wr.Got{t, s}:
      read_req.tag(t, s)
    case Wr.Bad{}:
      False{}

def read_req(s: String) -> Bool:
  read_req.go(Wr.get_nat(s))

def spec_entry.of(whole: Bool) -> String:
  match whole:
    case True{}:
      spell_blocks()
    case False{}:
      SCon{'E', SCon{' ', "tokens: malformed request"}}

law tokens_ffi_spec:
  for +s: String
  {FT.ffi(s) == spec_entry.of(read_req(s)) : String}

def ascends_spec(xs: List<&2, Tk.Step>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Tk.Step{n, v} <> rest:
      match rest:
        case Nil{}:
          True{}
        case Tk.Step{+m, +w} <> more:
          Bool.and(U32.is_lt(v, w), ascends_spec(Tk.Step{m, w} <> more))

law tokens_ascends_exact:
  for xs: List<&2, Tk.Step>
  {Tk.ascends(xs) == ascends_spec(xs) : Bool}

def idx_spec(t: Tk.Tone) -> Nat:
  match t:
    case Tk.Bg{}:
      0n
    case Tk.Sidebar{}:
      1n
    case Tk.Raised{}:
      2n
    case Tk.Surface{}:
      3n
    case Tk.Hover{}:
      4n
    case Tk.Primary{}:
      5n
    case Tk.Secondary{}:
      6n
    case Tk.Tertiary{}:
      7n
    case Tk.Hairline{}:
      8n
    case Tk.Scrim{}:
      9n
    case Tk.Danger{}:
      10n
    case Tk.Selection{}:
      11n
    case Tk.Scrollbar{}:
      12n
    case Tk.ShadowNear{}:
      13n
    case Tk.ShadowFar{}:
      14n
    case Tk.ShadowDrawer{}:
      15n
    case Tk.ShadowLatest{}:
      16n

def find_spec_orig(+t: Tk.Tone, xs: List<&2, Tk.Entry>) -> Maybe<&2, Tk.Col>:
  match xs:
    case Nil{}:
      None{}
    case Tk.Entry{k, c} <> rest:
      find_spec.at(Nat.is_eq(idx_spec(k), idx_spec(t)), c, find_spec_orig(t, rest))

law tokens_find_exact:
  for +t: Tk.Tone
  for xs: List<&2, Tk.Entry>
  {Tk.find(t, xs) == find_spec_orig(t, xs) : Maybe<&2, Tk.Col>}

law tokens_pairs_exact:
  {Tk.pairs() == [Tk.Ink{Tk.Primary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Primary{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Secondary{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Surface{}, Tk.Prose{}}, Tk.Ink{Tk.Danger{}, Tk.Hover{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Bg{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Sidebar{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Raised{}, Tk.Prose{}}, Tk.Ink{Tk.Tertiary{}, Tk.Surface{}, Tk.Caption{}}, Tk.Ink{Tk.Tertiary{}, Tk.Hover{}, Tk.Caption{}}, Tk.Ink{Tk.Bg{}, Tk.Primary{}, Tk.Prose{}}, Tk.Ink{Tk.Bg{}, Tk.Secondary{}, Tk.Prose{}}, Tk.Ink{Tk.Bg{}, Tk.Danger{}, Tk.Prose{}}] : List<&2, Tk.Ink>}

def name_spec(t: Tk.Tone) -> String:
  match t:
    case Tk.Bg{}:
      "bg"
    case Tk.Sidebar{}:
      "sidebar"
    case Tk.Raised{}:
      "raised"
    case Tk.Surface{}:
      "surface"
    case Tk.Hover{}:
      "hover"
    case Tk.Primary{}:
      "primary"
    case Tk.Secondary{}:
      "secondary"
    case Tk.Tertiary{}:
      "tertiary"
    case Tk.Hairline{}:
      "hairline"
    case Tk.Scrim{}:
      "scrim"
    case Tk.Danger{}:
      "danger"
    case Tk.Selection{}:
      "selection"
    case Tk.Scrollbar{}:
      "scrollbar"
    case Tk.ShadowNear{}:
      "shadowNear"
    case Tk.ShadowFar{}:
      "shadowFar"
    case Tk.ShadowDrawer{}:
      "shadowDrawer"
    case Tk.ShadowLatest{}:
      "shadowLatest"

law tokens_names_exact:
  for t: Tk.Tone
  {Tk.Tone.name(t) == name_spec(t) : String}
