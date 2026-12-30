import Base
import ../bend/color.bend as Co
import ../bend/ffi_tui_color.bend as FTC
import ../bend/theme/bundled.bend as TBundled
import ../bend/theme/file.bend as TFile
import ../bend/tui_color.bend as TC
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law tui_effort_ramp_length:
  for lo: TC.Px
  for hi: TC.Px
  for n: Nat
  {List.length(&2, TC.Px, TC.ramp(lo, hi, n)) == n : Nat}

law tui_effort_ramp_ordered:
  for lo: TC.Px
  for hi: TC.Px
  for n: Nat
  {TC.ordered(lo, hi, TC.ramp(lo, hi, n)) == True{} : Bool}

law tui_effort_ramp_distinct:
  for lo: TC.Px
  for hi: TC.Px
  for n: Nat
  for fits: {Nat.is_le(n, TC.span(lo, hi)) == True{} : Bool}
  {TC.distinct(TC.ramp(lo, hi, n)) == True{} : Bool}

law tui_effort_shipped_distinct:
  for s: TBundled.Shipped
  for n: Nat
  for fits: {Nat.is_le(n, TC.ladder.max()) == True{} : Bool}
  {TC.distinct(TC.ramp(TC.shipped.lo(s), TC.shipped.hi(s), n)) == True{} : Bool}

law tui_effort_ladder_max_exact:
  {TC.ladder.max() == 7n : Nat}

law tui_usage_bands_ascend:
  {TC.ascend(TC.bands()) == True{} : Bool}

law tui_usage_band_monotone:
  for t: Nat
  for e: Nat
  for w: Nat
  {Nat.is_le(TC.band(t, w), TC.band(Nat.add(t, e), w)) == True{} : Bool}

law tui_usage_band_fraction:
  for k: Nat
  for t: Nat
  for w: Nat
  {TC.band(Nat.mul(1n+k, t), Nat.mul(1n+k, w)) == TC.band(t, w) : Nat}

law tui_usage_band_full:
  for +t: Nat
  for +w: Nat
  for +past: {Nat.is_le(w, t) == True{} : Bool}
  {TC.band(t, w) == TC.band(w, w) : Nat}

law tui_roles_shipped:
  for s: TBundled.Shipped
  {TC.paints(TBundled.table(s), TC.roles()) == True{} : Bool}

def lerp(+a: Nat, +b: Nat, +j: Nat, +n: Nat) -> Nat:
  Nat.div(Nat.add(Nat.mul(a, Nat.sub(n, j)), Nat.mul(b, j)), n)

def lerp_px(lo: TC.Px, hi: TC.Px, +j: Nat, +n: Nat) -> TC.Px:
  match lo hi:
    case TC.Px{lr, lg, lb} TC.Px{hr, hg, hb}:
      TC.Px{lerp(lr, hr, j, n), lerp(lg, hg, j, n), lerp(lb, hb, j, n)}

law tui_effort_ramp_lerp:
  for +lo: TC.Px
  for +hi: TC.Px
  for +n: Nat
  for +k: Nat
  for lt: {Nat.is_lt(k, n) == True{} : Bool}
  {List.get(&2, TC.Px, TC.ramp(lo, hi, n), k) == Some{lerp_px(lo, hi, 1n+k, n)} : Maybe<&2, TC.Px>}

def usage_reaches(+t: Nat, +w: Nat, p: Nat) -> Bool:
  Nat.is_le(Nat.mul(w, p), Nat.mul(t, 100n))

def usage_level.from(error: Bool, purple: Bool, warning: Bool) -> Nat:
  match error:
    case True{}:
      3n
    case False{}:
      match purple:
        case True{}:
          2n
        case False{}:
          match warning:
            case True{}:
              1n
            case False{}:
              0n

def usage_level(+t: Nat, w: Nat) -> Nat:
  match w:
    case 0n:
      0n
    case 1n+v:
      +x = {1n+v : Nat}
      usage_level.from(usage_reaches(t, x, 90n), usage_reaches(t, x, 70n), usage_reaches(t, x, 50n))

law tui_usage_band_percents:
  for +t: Nat
  for +w: Nat
  {TC.band(t, w) == usage_level(t, w) : Nat}

def roles_below(xs: List<&2, Nat>, +m: Nat) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{x, rest}:
      Bool.and(Nat.is_lt(x, m), roles_below(rest, m))

def roles_absent(+x: Nat, xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{y, rest}:
      Bool.and(Bool.not(Nat.is_eq(x, y)), roles_absent(x, rest))

def roles_distinct(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, +rest}:
      Bool.and(roles_absent(x, rest), roles_distinct(rest))

law tui_roles_cover:
  {List.length(&2, Nat, TC.roles()) == 58n : Nat} & {roles_below(TC.roles(), 58n) == True{} : Bool} & {roles_distinct(TC.roles()) == True{} : Bool}

def token_keys() -> List<&2, String>:
  ["accent", "border", "borderAccent", "borderMuted", "success", "error", "warning", "muted", "dim", "text", "thinkingText", "userMessageText", "customMessageText", "customMessageLabel", "refinementHeader", "refinementSummary", "toolTitle", "toolOutput", "mdBody", "mdHeading", "mdLink", "mdLinkUrl", "mdCode", "mdCodeBlock", "mdCodeBlockBorder", "mdQuote", "mdQuoteBorder", "mdHr", "mdListBullet", "toolDiffAdded", "toolDiffRemoved", "toolDiffText", "toolDiffContext", "syntaxComment", "syntaxKeyword", "syntaxFunction", "syntaxVariable", "syntaxString", "syntaxNumber", "syntaxType", "syntaxOperator", "syntaxPunctuation", "effortLow", "effortHigh", "contextHigh", "liftLight", "liftDark", "bashMode", "selectedBg", "userMessageBg", "customMessageBg", "toolPendingBg", "toolSuccessBg", "toolErrorBg", "toolDiffAddedBg", "toolDiffRemovedBg", "toolPanelBg", "background", "foreground"]

def slot_keys() -> List<&2, String>:
  ["accent", "border", "borderAccent", "borderMuted", "success", "error", "warning", "muted", "dim", "text", "thinkingText", "userMessageText", "customMessageText", "customMessageLabel", "refinementHeader", "refinementSummary", "toolTitle", "toolOutput", "mdBody", "mdHeading", "mdLink", "mdLinkUrl", "mdCode", "mdCodeBlock", "mdCodeBlockBorder", "mdQuote", "mdQuoteBorder", "mdHr", "mdListBullet", "toolDiffAdded", "toolDiffRemoved", "toolDiffText", "toolDiffContext", "syntaxComment", "syntaxKeyword", "syntaxFunction", "syntaxVariable", "syntaxString", "syntaxNumber", "syntaxType", "syntaxOperator", "syntaxPunctuation", "contextHigh", "bashMode", "selectedBg", "userMessageBg", "customMessageBg", "toolPendingBg", "toolSuccessBg", "toolErrorBg", "toolDiffAddedBg", "toolDiffRemovedBg", "toolPanelBg", "effortLow", "effortHigh", "liftLight", "liftDark", "background"]

def key_at(ks: List<&2, String>, r: Nat) -> String:
  match ks r:
    case Nil{} _:
      ""
    case Con{k, t} 0n:
      k
    case Con{k, t} 1n+j:
      key_at(t, j)

def keys_of(rs: List<&2, Nat>) -> List<&2, String>:
  match rs:
    case Nil{}:
      Nil{}
    case Con{r, rest}:
      key_at(token_keys(), r) <> keys_of(rest)

law tui_roles_by_name:
  {keys_of(TC.roles()) == slot_keys() : List<&2, String>}

law tui_usage_bands_ascend_teeth_example:
  {TC.ascend([TC.Frac{7n, 10n}, TC.Frac{1n, 2n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{1n, 2n}, TC.Frac{2n, 4n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{1n, 2n}, TC.Frac{0n, 3n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{1n, 2n}, TC.Frac{4n, 3n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{1n, 2n}, TC.Frac{7n, 10n}, TC.Frac{3n, 5n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{0n, 2n}, TC.Frac{1n, 2n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{4n, 3n}]) == False{} : Bool} &
  {TC.ascend([TC.Frac{1n, 3n}, TC.Frac{1n, 2n}, TC.Frac{1n, 1n}]) == True{} : Bool}

law tui_effort_ramp_teeth_example:
  {TC.span(TC.Px{0n, 9n, 200n}, TC.Px{10n, 6n, 0n}) == 200n : Nat} &
  {TC.ordered(TC.Px{0n, 9n, 0n}, TC.Px{10n, 0n, 0n}, [TC.Px{5n, 5n, 0n}, TC.Px{4n, 4n, 0n}]) == False{} : Bool} &
  {TC.ordered(TC.Px{0n, 9n, 0n}, TC.Px{10n, 0n, 0n}, [TC.Px{5n, 5n, 0n}, TC.Px{6n, 6n, 0n}]) == False{} : Bool} &
  {TC.ordered(TC.Px{0n, 9n, 0n}, TC.Px{10n, 0n, 0n}, [TC.Px{5n, 5n, 0n}, TC.Px{6n, 4n, 0n}, TC.Px{6n, 4n, 0n}]) == True{} : Bool} &
  {TC.distinct([TC.Px{1n, 2n, 3n}, TC.Px{4n, 5n, 6n}, TC.Px{1n, 2n, 3n}]) == False{} : Bool} &
  {TC.distinct([TC.Px{1n, 2n, 3n}, TC.Px{1n, 2n, 4n}, TC.Px{1n, 3n, 3n}]) == True{} : Bool}

law tui_roles_paint_teeth_example:
  {TC.paints([Co.Rgb{1, 2, 3}], [0n, 1n]) == False{} : Bool} &
  {TC.paints([Co.Rgb{1, 2, 3}], [0n]) == True{} : Bool} &
  {TC.resolves([Some{TFile.Dflt{}}], [0n, 1n]) == False{} : Bool} &
  {TC.resolves([None{}, Some{TFile.Dflt{}}], [1n, 0n]) == False{} : Bool} &
  {TC.resolves([None{}, Some{TFile.Dflt{}}], [1n]) == True{} : Bool}

def spell_px(p: TC.Px, rest: String) -> String:
  match p:
    case TC.Px{r, g, b}:
      Wr.put_nat(r, Wr.put_nat(g, Wr.put_nat(b, rest)))

def spell_req(q: FTC.Req, rest: String) -> String:
  match q:
    case FTC.QRamp{lo, hi, n}:
      Wr.put_nat(0n, spell_px(lo, spell_px(hi, Wr.put_nat(n, rest))))
    case FTC.QBand{t, w}:
      Wr.put_nat(1n, Wr.put_nat(t, Wr.put_nat(w, rest)))
    case FTC.QRoles{}:
      Wr.put_nat(2n, rest)

def spell_rungs.items(xs: List<&2, TC.Px>) -> String:
  match xs:
    case Nil{}:
      ""
    case Con{x, rest}:
      spell_px(x, spell_rungs.items(rest))

def spell_rungs(+xs: List<&2, TC.Px>) -> String:
  Wr.put_nat(List.length(&2, TC.Px, xs), spell_rungs.items(xs))

def spell_nats.items(xs: List<&2, Nat>) -> String:
  match xs:
    case Nil{}:
      ""
    case Con{x, rest}:
      Wr.put_nat(x, spell_nats.items(rest))

def spell_nats(+xs: List<&2, Nat>) -> String:
  Wr.put_nat(List.length(&2, Nat, xs), spell_nats.items(xs))

def px_fits(p: TC.Px) -> Bool:
  match p:
    case TC.Px{r, g, b}:
      Bool.and(LawsBase.wire_fits(r), Bool.and(LawsBase.wire_fits(g), LawsBase.wire_fits(b)))

def req_fits(q: FTC.Req) -> Bool:
  match q:
    case FTC.QRamp{lo, hi, n}:
      Bool.and(px_fits(lo), Bool.and(px_fits(hi), LawsBase.wire_fits(n)))
    case FTC.QBand{t, w}:
      Bool.and(LawsBase.wire_fits(t), LawsBase.wire_fits(w))
    case FTC.QRoles{}:
      True{}

def px_in(p: TC.Px) -> Bool:
  match p:
    case TC.Px{r, g, b}:
      Bool.and(Nat.is_le(r, 255n), Bool.and(Nat.is_le(g, 255n), Nat.is_le(b, 255n)))

def ramp_in(lo: TC.Px, hi: TC.Px, n: Nat) -> Bool:
  Bool.and(px_in(lo), Bool.and(px_in(hi), Nat.is_le(n, 255n)))

def range_err() -> String:
  SCon{'E', SCon{' ', "tui_color: a channel above 255 or more than 255 rungs"}}

def malformed_err() -> String:
  SCon{'E', SCon{' ', "tui_color: malformed request"}}

law tui_color_ffi_ramp:
  for +lo: TC.Px
  for +hi: TC.Px
  for +n: Nat
  for fit: {req_fits(FTC.QRamp{lo, hi, n}) == True{} : Bool}
  for in: {ramp_in(lo, hi, n) == True{} : Bool}
  {FTC.ffi(spell_req(FTC.QRamp{lo, hi, n}, "")) == spell_rungs(TC.ramp(lo, hi, n)) : String}

law tui_color_ffi_ramp_range:
  for +lo: TC.Px
  for +hi: TC.Px
  for +n: Nat
  for fit: {req_fits(FTC.QRamp{lo, hi, n}) == True{} : Bool}
  for out: {ramp_in(lo, hi, n) == False{} : Bool}
  {FTC.ffi(spell_req(FTC.QRamp{lo, hi, n}, "")) == range_err() : String}

law tui_color_ffi_band:
  for +t: Nat
  for +w: Nat
  for fit: {req_fits(FTC.QBand{t, w}) == True{} : Bool}
  {FTC.ffi(spell_req(FTC.QBand{t, w}, "")) == Wr.put_nat(TC.band(t, w), "") : String}

law tui_color_ffi_roles:
  {FTC.ffi(spell_req(FTC.QRoles{}, "")) == spell_nats(TC.roles()) : String}

law tui_color_ffi_left_over:
  for +q: FTC.Req
  for fit: {req_fits(q) == True{} : Bool}
  for c: Char
  for rest: String
  {FTC.ffi(spell_req(q, SCon{c, rest})) == malformed_err() : String}

law tui_color_ffi_premises_example:
  {ramp_in(TC.Px{135n, 95n, 135n}, TC.Px{139n, 0n, 139n}, 3n) == True{} : Bool} &
  {ramp_in(TC.Px{0n, 0n, 0n}, TC.Px{256n, 0n, 0n}, 1n) == False{} : Bool} &
  {String.eq(FTC.ffi("2,"), malformed_err()) == False{} : Bool}

law tui_color_ffi_example:
  {FTC.ffi("0,135,95,135,139,0,139,3,") == "3,136,63,136,137,31,137,139,0,139," : String} &
  {FTC.ffi("0,0,0,0,256,0,0,1,") == range_err() : String} &
  {FTC.ffi("1,64,128,") == "1," : String} &
  {FTC.ffi("1,5,0,") == "0," : String} &
  {FTC.ffi("1,89,100,") == "2," : String} &
  {FTC.ffi("1,90,100,") == "3," : String} &
  {FTC.ffi("2,x") == malformed_err() : String}

def tc_reply.ramp(in: Bool, +lo: TC.Px, +hi: TC.Px, +n: Nat) -> String:
  match in:
    case True{}:
      spell_rungs(TC.ramp(lo, hi, n))
    case False{}:
      range_err()

def tc_reply(q: FTC.Req) -> String:
  match q:
    case FTC.QRamp{+lo, +hi, +n}:
      tc_reply.ramp(ramp_in(lo, hi, n), lo, hi, n)
    case FTC.QBand{+t, w}:
      Wr.put_nat(usage_level(t, w), "")
    case FTC.QRoles{}:
      spell_nats(TC.roles())

law tui_color_ffi_total:
  for +s: String
  for other: {String.eq(FTC.ffi(s), malformed_err()) == False{} : Bool}
  exs q: FTC.Req
  {(s, (req_fits(q), FTC.ffi(s))) == (spell_req(q, ""), (True{}, tc_reply(q))) : String & (Bool & String)}

def cat(-A: Data, xs: List<&2, A>, ys: List<&2, A>) -> List<&2, A>:
  match xs:
    case Nil{}:
      ys
    case Con{x, rest}:
      x <> cat(A, rest, ys)

law tui_resolves_split:
  for +p: List<&2, Maybe<&2, TFile.Val>>
  for +xs: List<&2, Nat>
  for +ys: List<&2, Nat>
  {TC.resolves(p, Nil{}) == True{} : Bool} & {TC.resolves(p, cat(Nat, xs, ys)) == Bool.and(TC.resolves(p, xs), TC.resolves(p, ys)) : Bool}

law tui_resolves_at:
  for +p: List<&2, Maybe<&2, TFile.Val>>
  for +x: Maybe<&2, TFile.Val>
  for +q: List<&2, Maybe<&2, TFile.Val>>
  {TC.resolves(cat(Maybe<&2, TFile.Val>, p, x <> q), [List.length(&2, Maybe<&2, TFile.Val>, p)]) == Maybe.is_some(&2, TFile.Val, x) : Bool}

law tui_resolves_past:
  for +p: List<&2, Maybe<&2, TFile.Val>>
  for +r: Nat
  for past: {Nat.is_le(List.length(&2, Maybe<&2, TFile.Val>, p), r) == True{} : Bool}
  {TC.resolves(p, [r]) == False{} : Bool}

law tui_resolves_example:
  {[TC.resolves([None{}], [0n]), TC.resolves([Some{TFile.Dflt{}}], [0n]), TC.resolves([Some{TFile.Dflt{}}], [1n])] == [False{}, True{}, False{}] : List<&2, Bool>}

law tui_paints_bound:
  for +xs: List<&2, Co.Rgb>
  for +rs: List<&2, Nat>
  {TC.paints(xs, rs) == roles_below(rs, List.length(&2, Co.Rgb, xs)) : Bool}
