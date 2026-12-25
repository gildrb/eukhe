import Base
import ../bend/phrase.bend as P
import ../bend/err_text.bend as E
import ../bend/ffi_err_text.bend as FE
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./text_pat.bend as TextPat
import ./phrase.bend as Phrase

type RxU is Data:
  RxLit{c: U32}
  RxCls{k: P.Cls}
  RxAlt{alts: List<&2, List<&2, P.It>>}
  RxMaybe{c: U32}
  RxOptCls{k: P.Cls}
  RxMany{k: P.Cls}

type RxMode is Data:
  RxPlain{}
  RxEsc{}
  RxOpen{}
  RxOpenQ{}
  RxFlag{}
  RxGroup{alts: List<&2, List<&2, P.It>>, cur: List<&2, P.It>}
  RxClass{cs: List<&2, Char>}
  RxClassEsc{cs: List<&2, Char>}
  RxClassU{cs: List<&2, Char>, v: U32}

type Rx is Data:
  Rx{m: RxMode, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>}

type RxK is Data:
  RkBack{}
  RkDot{}
  RkLBr{}
  RkRBr{}
  RkQ{}
  RkPlus{}
  RkLPar{}
  RkRPar{}
  RkBar{}
  RkCaret{}
  RkLBrace{}
  RkRBrace{}
  RkOther{}

def rx_is(b: Bool, k: RxK, other: RxK) -> RxK:
  match b:
    case True{}:
      k
    case False{}:
      other

def rx_kind(+x: U32) -> RxK:
  rx_is(U32.is_eq(x, 92), RkBack{}, rx_is(U32.is_eq(x, 46), RkDot{}, rx_is(U32.is_eq(x, 91), RkLBr{}, rx_is(U32.is_eq(x, 93), RkRBr{}, rx_is(U32.is_eq(x, 63), RkQ{}, rx_is(U32.is_eq(x, 43), RkPlus{}, rx_is(U32.is_eq(x, 40), RkLPar{}, rx_is(U32.is_eq(x, 41), RkRPar{}, rx_is(U32.is_eq(x, 124), RkBar{}, rx_is(U32.is_eq(x, 94), RkCaret{}, rx_is(U32.is_eq(x, 123), RkLBrace{}, rx_is(U32.is_eq(x, 125), RkRBrace{}, RkOther{}))))))))))))

def rx_lower.at(up: Bool, +x: U32) -> U32:
  match up:
    case True{}:
      U32.add(x, 32)
    case False{}:
      x

def rx_lower(c: Char) -> U32:
  +x = Char.to_u32(c)
  rx_lower.at(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), x)

def rx_hex.at(digit: Bool, +x: U32) -> U32:
  match digit:
    case True{}:
      U32.sub(x, 48)
    case False{}:
      U32.sub(rx_lower.at(Bool.and(U32.is_le(65, x), U32.is_le(x, 90)), x), 87)

def rx_hex(c: Char) -> U32:
  +x = Char.to_u32(c)
  rx_hex.at(U32.is_le(x, 57), x)

def rx_q(us: List<&2, RxU>) -> List<&2, RxU>:
  match us:
    case Nil{}:
      Nil{}
    case u <> t:
      match u:
        case RxLit{c}:
          RxMaybe{c} <> t
        case RxCls{k}:
          RxOptCls{k} <> t
        case RxAlt{a}:
          RxAlt{a} <> t
        case RxMaybe{c}:
          RxMaybe{c} <> t
        case RxOptCls{k}:
          RxOptCls{k} <> t
        case RxMany{k}:
          RxMany{k} <> t

def rx_plus(us: List<&2, RxU>) -> List<&2, RxU>:
  match us:
    case Nil{}:
      Nil{}
    case u <> t:
      match u:
        case RxCls{k}:
          RxMany{k} <> t
        case RxLit{c}:
          RxLit{c} <> t
        case RxAlt{a}:
          RxAlt{a} <> t
        case RxMaybe{c}:
          RxMaybe{c} <> t
        case RxOptCls{k}:
          RxOptCls{k} <> t
        case RxMany{k}:
          RxMany{k} <> t

def rx_b(us: List<&2, RxU>, st: P.Edge, en: P.Edge, done: List<&2, P.Ph>) -> Rx:
  match us:
    case Nil{}:
      Rx{RxPlain{}, P.EWord{}, en, Nil{}, done}
    case u <> t:
      Rx{RxPlain{}, st, P.EWord{}, u <> t, done}

def rx_ways(u: RxU) -> List<&2, List<&2, P.It>>:
  match u:
    case RxLit{+c}:
      [[P.One{P.CIn{c, c}}]]
    case RxCls{k}:
      [[P.One{k}]]
    case RxAlt{a}:
      a
    case RxMaybe{+c}:
      [[P.One{P.CIn{c, c}}], []]
    case RxOptCls{k}:
      [[P.Opt{k}]]
    case RxMany{+k}:
      [[P.One{k}, P.Star{k}]]

def rx_prefix(+w: List<&2, P.It>, rest: List<&2, List<&2, P.It>>) -> List<&2, List<&2, P.It>>:
  match rest:
    case Nil{}:
      Nil{}
    case x <> t:
      List.append(&2, P.It, w, x) <> rx_prefix(w, t)

def rx_cross(ws: List<&2, List<&2, P.It>>, +rest: List<&2, List<&2, P.It>>) -> List<&2, List<&2, P.It>>:
  match ws:
    case Nil{}:
      Nil{}
    case w <> t:
      List.append(&2, List<&2, P.It>, rx_prefix(w, rest), rx_cross(t, rest))

def rx_expand(us: List<&2, RxU>) -> List<&2, List<&2, P.It>>:
  match us:
    case Nil{}:
      [[]]
    case u <> t:
      rx_cross(rx_ways(u), rx_expand(t))

def rx_phs(+st: P.Edge, +en: P.Edge, xs: List<&2, List<&2, P.It>>) -> List<&2, P.Ph>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      P.Ph{st, x, en} <> rx_phs(st, en, t)

def rx_alt(st: P.Edge, en: P.Edge, us: List<&2, RxU>) -> List<&2, P.Ph>:
  rx_phs(st, en, rx_expand(List.reverse(&2, RxU, us)))

def rx_plain(k: RxK, c: Char, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match k:
    case RkBack{}:
      Rx{RxEsc{}, st, en, us, done}
    case RkDot{}:
      Rx{RxPlain{}, st, en, RxCls{P.COut{['\n']}} <> us, done}
    case RkLBr{}:
      Rx{RxClass{Nil{}}, st, en, us, done}
    case RkQ{}:
      Rx{RxPlain{}, st, en, rx_q(us), done}
    case RkPlus{}:
      Rx{RxPlain{}, st, en, rx_plus(us), done}
    case RkLPar{}:
      Rx{RxOpen{}, st, en, us, done}
    case RkBar{}:
      Rx{RxPlain{}, P.EFree{}, P.EFree{}, Nil{}, List.append(&2, P.Ph, done, rx_alt(st, en, us))}
    case RkRBr{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}
    case RkRPar{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}
    case RkCaret{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}
    case RkLBrace{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}
    case RkRBrace{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}
    case RkOther{}:
      Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}

def rx_esc(b: Bool, d: Bool, c: Char, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match b:
    case True{}:
      rx_b(us, st, en, done)
    case False{}:
      match d:
        case True{}:
          Rx{RxPlain{}, st, en, RxCls{P.CIn{48, 57}} <> us, done}
        case False{}:
          Rx{RxPlain{}, st, en, RxLit{rx_lower(c)} <> us, done}

def rx_group(k: RxK, +c: Char, alts: List<&2, List<&2, P.It>>, cur: List<&2, P.It>, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match k:
    case RkBar{}:
      Rx{RxGroup{List.append(&2, List<&2, P.It>, alts, [List.reverse(&2, P.It, cur)]), Nil{}}, st, en, us, done}
    case RkRPar{}:
      Rx{RxPlain{}, st, en, RxAlt{List.append(&2, List<&2, P.It>, alts, [List.reverse(&2, P.It, cur)])} <> us, done}
    case RkBack{}:
      Rx{RxGroup{alts, cur}, st, en, us, done}
    case RkDot{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkLBr{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkRBr{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkQ{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkPlus{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkLPar{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkCaret{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkLBrace{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkRBrace{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}
    case RkOther{}:
      Rx{RxGroup{alts, P.One{P.CIn{rx_lower(c), rx_lower(c)}} <> cur}, st, en, us, done}

def rx_class(k: RxK, c: Char, cs: List<&2, Char>, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match k:
    case RkRBr{}:
      Rx{RxPlain{}, st, en, RxCls{P.COut{List.reverse(&2, Char, cs)}} <> us, done}
    case RkBack{}:
      Rx{RxClassEsc{cs}, st, en, us, done}
    case RkCaret{}:
      Rx{RxClass{cs}, st, en, us, done}
    case RkDot{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkLBr{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkQ{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkPlus{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkLPar{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkRPar{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkBar{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkLBrace{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkRBrace{}:
      Rx{RxClass{c <> cs}, st, en, us, done}
    case RkOther{}:
      Rx{RxClass{c <> cs}, st, en, us, done}

def rx_class_esc(n: Bool, r: Bool, u: Bool, c: Char, cs: List<&2, Char>) -> RxMode:
  match n:
    case True{}:
      RxClass{'\n' <> cs}
    case False{}:
      match r:
        case True{}:
          RxClass{'\r' <> cs}
        case False{}:
          match u:
            case True{}:
              RxClassU{cs, 0}
            case False{}:
              RxClass{c <> cs}

def rx_class_u(k: RxK, c: Char, cs: List<&2, Char>, v: U32) -> RxMode:
  match k:
    case RkRBrace{}:
      RxClass{Chr{v} <> cs}
    case RkLBrace{}:
      RxClassU{cs, v}
    case RkBack{}:
      RxClassU{cs, v}
    case RkDot{}:
      RxClassU{cs, v}
    case RkLBr{}:
      RxClassU{cs, v}
    case RkRBr{}:
      RxClassU{cs, v}
    case RkQ{}:
      RxClassU{cs, v}
    case RkPlus{}:
      RxClassU{cs, v}
    case RkLPar{}:
      RxClassU{cs, v}
    case RkRPar{}:
      RxClassU{cs, v}
    case RkBar{}:
      RxClassU{cs, v}
    case RkCaret{}:
      RxClassU{cs, v}
    case RkOther{}:
      RxClassU{cs, U32.add(U32.mul(v, 16), rx_hex(c))}

def rx_open_q(i: Bool, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match i:
    case True{}:
      Rx{RxFlag{}, st, en, us, done}
    case False{}:
      Rx{RxGroup{Nil{}, Nil{}}, st, en, us, done}

def rx_mode(m: RxMode, k: RxK, +c: Char, st: P.Edge, en: P.Edge, us: List<&2, RxU>, done: List<&2, P.Ph>) -> Rx:
  match m:
    case RxPlain{}:
      rx_plain(k, c, st, en, us, done)
    case RxEsc{}:
      +x = Char.to_u32(c)
      rx_esc(U32.is_eq(x, 98), U32.is_eq(x, 100), c, st, en, us, done)
    case RxOpen{}:
      Rx{RxOpenQ{}, st, en, us, done}
    case RxOpenQ{}:
      rx_open_q(U32.is_eq(Char.to_u32(c), 105), st, en, us, done)
    case RxFlag{}:
      Rx{RxPlain{}, st, en, us, done}
    case RxGroup{alts, cur}:
      rx_group(k, c, alts, cur, st, en, us, done)
    case RxClass{cs}:
      rx_class(k, c, cs, st, en, us, done)
    case RxClassEsc{cs}:
      +x = Char.to_u32(c)
      Rx{rx_class_esc(U32.is_eq(x, 110), U32.is_eq(x, 114), U32.is_eq(x, 117), c, cs), st, en, us, done}
    case RxClassU{cs, v}:
      Rx{rx_class_u(k, c, cs, v), st, en, us, done}

def rx_step(q: Rx, +c: Char) -> Rx:
  match q:
    case Rx{m, st, en, us, done}:
      rx_mode(m, rx_kind(Char.to_u32(c)), c, st, en, us, done)

def rx_run(s: String, q: Rx) -> Rx:
  match s:
    case SNil{}:
      q
    case SCon{+c, t}:
      rx_run(t, rx_step(q, c))

def rx_end(q: Rx) -> List<&2, P.Ph>:
  match q:
    case Rx{m, st, en, us, done}:
      List.append(&2, P.Ph, done, rx_alt(st, en, us))

def rx_read(s: String) -> List<&2, P.Ph>:
  rx_end(rx_run(s, Rx{RxPlain{}, P.EFree{}, P.EFree{}, Nil{}, Nil{}}))

def rx_join(xs: List<&2, String>) -> String:
  match xs:
    case Nil{}:
      ""
    case x <> t:
      match t:
        case Nil{}:
          x
        case y <> u:
          String.append(x, String.append("|", rx_join(y <> u)))

def rx_build(+xs: List<&2, String>) -> String:
  String.append("(?i)", rx_join(xs))

def sp_rx_limit() -> String:
  rx_build(["GoUsageLimitError", "FreeUsageLimitError", "Monthly usage limit reached", "available balance", "insufficient_quota", "out of budget", "quota exceeded", "billing", "subscription_sharing_usage_limit_exceeded", "provider admission queue is full", "server requested \\d+s retry delay"])

def sp_rx_transient() -> String:
  rx_build(["\\boverloaded", "\\bserver_busy\\b", "servers are currently busy", "currently experiencing high demand", "model is at capacity", "\\brate.?limit", "\\btoo many requests\\b", "\\b(?:408|429|500|502|503|504|520|524|529)\\b", "\\bservice.?unavailable\\b", "\\bserver.?error\\b", "\\binternal.?error\\b", "\\bprovider.?returned.?error\\b", "exceeded request buffer limit while retrying upstream", "\\bnetwork.?error\\b", "\\bconnection.?error\\b", "\\bconnection.?refused\\b", "\\bconnection.?lost\\b", "other side closed", "\\bfetch failed\\b", "\\bgetaddrinfo\\b", "\\bENOTFOUND\\b", "\\bEAI_AGAIN\\b", "\\bupstream.?connect", "reset before headers", "\\bsocket hang up\\b", "socket connection was closed", "\\btimed? ?out\\b", "\\bterminated\\b", "\\bwebsocket.?closed\\b", "\\bwebsocket.?error\\b", "\\bended without\\b", "stream ended before message_stop", "stream ended before a terminal response event", "http2 request did not get a response", "pending stream has been canceled", "you can retry your request", "try your request again", "please retry your request", "\\bResourceExhausted\\b", "\\bsubscription_sharing_usage_unavailable\\b", "\\bsubscription_sharing_user_unavailable\\b"])

def sp_rx_terminal() -> String:
  "(?i)GoUsageLimitError|FreeUsageLimitError|Monthly usage limit reached|available balance|insufficient_quota|out of budget|quota exceeded|billing"

def sp_rx_jsdot() -> String:
  "[^\\n\\r\\u{2028}\\u{2029}]"

def sp_rx_codex_retryable() -> String:
  String.concat(["(?i)rate", sp_rx_jsdot(), "?limit|overloaded|service", sp_rx_jsdot(), "?unavailable|upstream", sp_rx_jsdot(), "?connect|connection", sp_rx_jsdot(), "?refused"])

def sp_rx_codex_usage() -> String:
  "(?i)usage_limit_reached|usage_not_included|rate_limit_exceeded"

def sp_rx_timeout() -> String:
  "(?i)timed? ?out"

def sp_regex(r: E.Rule) -> String:
  match r:
    case E.RLimit{}:
      sp_rx_limit()
    case E.RTransient{}:
      sp_rx_transient()
    case E.RCodexTerminal{}:
      sp_rx_terminal()
    case E.RCodexRetryable{}:
      sp_rx_codex_retryable()
    case E.RCodexUsage{}:
      sp_rx_codex_usage()
    case E.RTimeout{}:
      sp_rx_timeout()

def sp_table(r: E.Rule) -> List<&2, P.Ph>:
  rx_read(sp_regex(r))

def sp_holds_text(r: E.Rule, text: String) -> Bool:
  Phrase.sp_any(TextPat.sp_fold(text), sp_table(r))

def sp_holds(+r: E.Rule, texts: List<&2, String>) -> Bool:
  match texts:
    case Nil{}:
      False{}
    case t <> more:
      Bool.or(sp_holds_text(r, t), sp_holds(r, more))

def sp_w_rule(r: E.Rule, rest: String) -> String:
  match r:
    case E.RLimit{}:
      Wr.put_nat(0n, rest)
    case E.RTransient{}:
      Wr.put_nat(1n, rest)
    case E.RCodexTerminal{}:
      Wr.put_nat(2n, rest)
    case E.RCodexRetryable{}:
      Wr.put_nat(3n, rest)
    case E.RCodexUsage{}:
      Wr.put_nat(4n, rest)
    case E.RTimeout{}:
      Wr.put_nat(5n, rest)

def sp_w_req(q: FE.Req, rest: String) -> String:
  match q:
    case FE.Req{r, ts}:
      sp_w_rule(r, LawsBase.wire_spell_strs(ts, rest))

def sp_w_reply(q: FE.Req) -> String:
  match q:
    case FE.Req{r, ts}:
      Wr.put_bool(sp_holds(r, ts), "")

def sp_fit_req(q: FE.Req) -> Bool:
  match q:
    case FE.Req{r, ts}:
      LawsBase.wire_strs_fit(ts)

law err_text_regex:
  for +r: E.Rule
  for +texts: List<&2, String>
  {E.holds(r, texts) == sp_holds(r, texts) : Bool}

law err_text_found:
  for +r: E.Rule
  for +tp: List<&2, String>
  for +text: String
  for +tq: List<&2, String>
  for +a: String
  for +u: String
  for +b: String
  for +pre: List<&2, P.Ph>
  for +st: P.Edge
  for +its: List<&2, P.It>
  for +en: P.Edge
  for +post: List<&2, P.Ph>
  for hp: {sp_table(r) == List.append(&2, P.Ph, pre, P.Ph{st, its, en} <> post) : List<&2, P.Ph>}
  for hf: {TextPat.sp_fold(text) == String.append(a, String.append(u, b)) : String}
  for hu: {Phrase.sp_lang(u, its) == True{} : Bool}
  for hs: {Phrase.sp_start_ok(st, a) == True{} : Bool}
  for he: {Phrase.sp_end_ok(en, b) == True{} : Bool}
  {E.holds(r, List.append(&2, String, tp, text <> tq)) == True{} : Bool}

law err_text_limit_example:
  {[E.holds(E.RLimit{}, ["Quota exceeded"]), E.holds(E.RLimit{}, ["server requested 12s retry delay"]), E.holds(E.RLimit{}, ["server requested s retry delay"]), E.holds(E.RLimit{}, [])] == [True{}, True{}, False{}, False{}] : List<&2, Bool>}

law err_text_transient_example:
  {[E.holds(E.RTransient{}, ["429"]), E.holds(E.RTransient{}, ["5242880"]), E.holds(E.RTransient{}, ["Overloaded"]), E.holds(E.RTransient{}, ["nonoverloaded"]), E.holds(E.RTransient{}, ["timeout_ms"]), E.holds(E.RTransient{}, ["Timed out"]), E.holds(E.RTransient{}, [SCon{'s', SCon{'o', SCon{'c', SCon{Chr{8490}, "et hang up"}}}}]), E.holds(E.RTransient{}, ["rate-limit"]), E.holds(E.RTransient{}, [SCon{'r', SCon{'a', SCon{'t', SCon{'e', SCon{'\n', "limit"}}}}}]), E.holds(E.RTransient{}, ["x", "529"])] == [True{}, False{}, True{}, False{}, False{}, True{}, True{}, True{}, False{}, True{}] : List<&2, Bool>}

law err_text_codex_terminal_example:
  {[E.holds(E.RCodexTerminal{}, ["Billing"]), E.holds(E.RCodexTerminal{}, ["provider admission queue is full"])] == [True{}, False{}] : List<&2, Bool>}

law err_text_codex_retryable_example:
  {[E.holds(E.RCodexRetryable{}, ["rate-limit"]), E.holds(E.RCodexRetryable{}, [SCon{'r', SCon{'a', SCon{'t', SCon{'e', SCon{Chr{8232}, "limit"}}}}}]), E.holds(E.RCodexRetryable{}, [SCon{'r', SCon{'a', SCon{'t', SCon{'e', SCon{'\r', "limit"}}}}}]), E.holds(E.RCodexRetryable{}, ["xoverloadedx"])] == [True{}, False{}, False{}, True{}] : List<&2, Bool>}

law err_text_codex_usage_example:
  {[E.holds(E.RCodexUsage{}, ["USAGE_LIMIT_REACHED"]), E.holds(E.RCodexUsage{}, ["usage limit reached"])] == [True{}, False{}] : List<&2, Bool>}

law err_text_timeout_example:
  {[E.holds(E.RTimeout{}, ["TimedOut"]), E.holds(E.RTimeout{}, ["timeout_ms"]), E.holds(E.RTimeout{}, ["time"])] == [True{}, True{}, False{}] : List<&2, Bool>}

law err_text_entry_decides:
  for +q: FE.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FE.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law err_text_entry_left_over:
  for +q: FE.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FE.ffi(sp_w_req(q, rest)) == Wr.err("err_text: malformed request") : String}

law err_text_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FE.ffi(s)) == False{} : Bool}
  exs q: FE.Req
  {(s, (sp_fit_req(q), FE.ffi(s))) == (sp_w_req(q, ""), (True{}, sp_w_reply(q))) : String & (Bool & String)}

law err_text_entry_unknown_rule:
  for +n: Nat
  for +rest: String
  {FE.ffi(Wr.put_nat(6n+n, rest)) == Wr.err("err_text: malformed request") : String}

law err_text_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FE.ffi(s), Wr.err("err_text: malformed request")) == False{} : Bool}
  exs q: FE.Req
  exs rest: String
  {(s, sp_fit_req(q)) == (sp_w_req(q, rest), True{}) : String & Bool}

law err_text_entry_example:
  {[FE.ffi("0,1,14,Quota exceeded"), FE.ffi("1,2,1,x3,429"), FE.ffi("5,0,"), FE.ffi("6,0,"), FE.ffi("5,0,x")] == ["T", "T", "F", Wr.err("err_text: malformed request"), Wr.err("err_text: malformed request")] : List<&2, String>}

law err_text_entry_premises_witness:
  {(sp_fit_req(FE.Req{E.RLimit{}, ["x"]}), FE.ffi("")) == (True{}, Wr.err("err_text: malformed request")) : Bool & String}
