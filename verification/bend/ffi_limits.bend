import Base
import ./wire.bend as W
import ./budget.bend as B
import ./ffi_budget.bend as FB
import ./limits.bend as L

type Req is Data:
  QFill{t: L.Toggle, k: L.Run, a: L.Auth, set: L.Lims, ps: List<&2, L.Lims>, own: L.Lims}
  QProfile{k: L.Run, a: L.Auth}
  QPreset{s: L.Scale, k: L.Run, a: L.Auth}
  QWraps{us: List<&2, Nat>, reserve: Nat}
  QNotice{ws: List<&2, L.Win>, reserve: Nat, told: List<&2, String>}
  QFloor{l: L.Lims, c: B.Ask, keep: B.Ask}
  QRenew{l: L.Lims, mark: B.Amt, now: Nat, acct: B.Acct}
  QPrefix{text: String, names: List<&2, String>}

def get_kind.of(n: Nat, s: String) -> W.Dec<L.Run>:
  match n:
    case 0n:
      W.Got{L.Interactive{}, s}
    case 1n:
      W.Got{L.Headless{}, s}
    case 2n:
      W.Got{L.Sdk{}, s}
    case 3n:
      W.Got{L.Scheduled{}, s}
    case 4n:
      W.Got{L.Loop{}, s}
    case 5n:
      W.Got{L.Autoresearch{}, s}
    case 6n+p:
      W.Bad{}

def get_kind.n(r: W.Dec<Nat>) -> W.Dec<L.Run>:
  match r:
    case W.Got{n, s}:
      get_kind.of(n, s)
    case W.Bad{}:
      W.Bad{}

def get_kind(s: String) -> W.Dec<L.Run>:
  get_kind.n(W.get_nat(s))

def get_auth.of(n: Nat, s: String) -> W.Dec<L.Auth>:
  match n:
    case 0n:
      W.Got{L.Plan{}, s}
    case 1n:
      W.Got{L.ApiKey{}, s}
    case 2n:
      W.Got{L.Local{}, s}
    case 3n+p:
      W.Bad{}

def get_auth.n(r: W.Dec<Nat>) -> W.Dec<L.Auth>:
  match r:
    case W.Got{n, s}:
      get_auth.of(n, s)
    case W.Bad{}:
      W.Bad{}

def get_auth(s: String) -> W.Dec<L.Auth>:
  get_auth.n(W.get_nat(s))

def get_scale.of(n: Nat, s: String) -> W.Dec<L.Scale>:
  match n:
    case 0n:
      W.Got{L.Quick{}, s}
    case 1n:
      W.Got{L.Deep{}, s}
    case 2n+p:
      W.Bad{}

def get_scale.n(r: W.Dec<Nat>) -> W.Dec<L.Scale>:
  match r:
    case W.Got{n, s}:
      get_scale.of(n, s)
    case W.Bad{}:
      W.Bad{}

def get_scale(s: String) -> W.Dec<L.Scale>:
  get_scale.n(W.get_nat(s))

def get_toggle.of(b: Bool, s: String) -> W.Dec<L.Toggle>:
  match b:
    case True{}:
      W.Got{L.On{}, s}
    case False{}:
      W.Got{L.Off{}, s}

def get_toggle.b(r: W.Dec<Bool>) -> W.Dec<L.Toggle>:
  match r:
    case W.Got{b, s}:
      get_toggle.of(b, s)
    case W.Bad{}:
      W.Bad{}

def get_toggle(s: String) -> W.Dec<L.Toggle>:
  get_toggle.b(W.get_bool(s))

def get_val.at(r: W.Dec<Nat>) -> W.Dec<L.Val>:
  match r:
    case W.Got{v, s}:
      W.Got{L.At{v}, s}
    case W.Bad{}:
      W.Bad{}

def get_val.of(n: Nat, s: String) -> W.Dec<L.Val>:
  match n:
    case 0n:
      W.Got{L.Unset{}, s}
    case 1n:
      get_val.at(W.get_nat(s))
    case 2n:
      W.Got{L.Unlimited{}, s}
    case 3n+p:
      W.Bad{}

def get_val.n(r: W.Dec<Nat>) -> W.Dec<L.Val>:
  match r:
    case W.Got{n, s}:
      get_val.of(n, s)
    case W.Bad{}:
      W.Bad{}

def get_val(s: String) -> W.Dec<L.Val>:
  get_val.n(W.get_nat(s))

def get_lims.r(c: L.Val, k: L.Val, m: L.Val, n: L.Val, d: W.Dec<L.Val>) -> W.Dec<L.Lims>:
  match d:
    case W.Got{r, s}:
      W.Got{L.Lims{c, k, m, n, r}, s}
    case W.Bad{}:
      W.Bad{}

def get_lims.n(c: L.Val, k: L.Val, m: L.Val, d: W.Dec<L.Val>) -> W.Dec<L.Lims>:
  match d:
    case W.Got{n, s}:
      get_lims.r(c, k, m, n, get_val(s))
    case W.Bad{}:
      W.Bad{}

def get_lims.m(c: L.Val, k: L.Val, d: W.Dec<L.Val>) -> W.Dec<L.Lims>:
  match d:
    case W.Got{m, s}:
      get_lims.n(c, k, m, get_val(s))
    case W.Bad{}:
      W.Bad{}

def get_lims.k(c: L.Val, d: W.Dec<L.Val>) -> W.Dec<L.Lims>:
  match d:
    case W.Got{k, s}:
      get_lims.m(c, k, get_val(s))
    case W.Bad{}:
      W.Bad{}

def get_lims.c(d: W.Dec<L.Val>) -> W.Dec<L.Lims>:
  match d:
    case W.Got{c, s}:
      get_lims.k(c, get_val(s))
    case W.Bad{}:
      W.Bad{}

def get_lims(s: String) -> W.Dec<L.Lims>:
  get_lims.c(get_val(s))

def get_win.u(l: String, d: W.Dec<Nat>) -> W.Dec<L.Win>:
  match d:
    case W.Got{u, s}:
      W.Got{L.Win{l, u}, s}
    case W.Bad{}:
      W.Bad{}

def get_win.l(d: W.Dec<String>) -> W.Dec<L.Win>:
  match d:
    case W.Got{l, s}:
      get_win.u(l, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_win(s: String) -> W.Dec<L.Win>:
  get_win.l(W.get_str(s))

def get_fill.own(t: L.Toggle, k: L.Run, a: L.Auth, set: L.Lims, ps: List<&2, L.Lims>, d: W.Dec<L.Lims>) -> W.Dec<Req>:
  match d:
    case W.Got{own, s}:
      W.Got{QFill{t, k, a, set, ps, own}, s}
    case W.Bad{}:
      W.Bad{}

def get_fill.ps(t: L.Toggle, k: L.Run, a: L.Auth, set: L.Lims, d: W.Dec<List<&2, L.Lims>>) -> W.Dec<Req>:
  match d:
    case W.Got{ps, s}:
      get_fill.own(t, k, a, set, ps, get_lims(s))
    case W.Bad{}:
      W.Bad{}

def get_fill.set(t: L.Toggle, k: L.Run, a: L.Auth, d: W.Dec<L.Lims>) -> W.Dec<Req>:
  match d:
    case W.Got{set, s}:
      get_fill.ps(t, k, a, set, W.get_list(~L.Lims, ~get_lims, s))
    case W.Bad{}:
      W.Bad{}

def get_fill.a(t: L.Toggle, k: L.Run, d: W.Dec<L.Auth>) -> W.Dec<Req>:
  match d:
    case W.Got{a, s}:
      get_fill.set(t, k, a, get_lims(s))
    case W.Bad{}:
      W.Bad{}

def get_fill.k(t: L.Toggle, d: W.Dec<L.Run>) -> W.Dec<Req>:
  match d:
    case W.Got{k, s}:
      get_fill.a(t, k, get_auth(s))
    case W.Bad{}:
      W.Bad{}

def get_fill.t(d: W.Dec<L.Toggle>) -> W.Dec<Req>:
  match d:
    case W.Got{t, s}:
      get_fill.k(t, get_kind(s))
    case W.Bad{}:
      W.Bad{}

def get_fill(s: String) -> W.Dec<Req>:
  get_fill.t(get_toggle(s))

def get_profile.a(k: L.Run, d: W.Dec<L.Auth>) -> W.Dec<Req>:
  match d:
    case W.Got{a, s}:
      W.Got{QProfile{k, a}, s}
    case W.Bad{}:
      W.Bad{}

def get_profile.k(d: W.Dec<L.Run>) -> W.Dec<Req>:
  match d:
    case W.Got{k, s}:
      get_profile.a(k, get_auth(s))
    case W.Bad{}:
      W.Bad{}

def get_profile(s: String) -> W.Dec<Req>:
  get_profile.k(get_kind(s))

def get_preset.a(c: L.Scale, k: L.Run, d: W.Dec<L.Auth>) -> W.Dec<Req>:
  match d:
    case W.Got{a, s}:
      W.Got{QPreset{c, k, a}, s}
    case W.Bad{}:
      W.Bad{}

def get_preset.k(c: L.Scale, d: W.Dec<L.Run>) -> W.Dec<Req>:
  match d:
    case W.Got{k, s}:
      get_preset.a(c, k, get_auth(s))
    case W.Bad{}:
      W.Bad{}

def get_preset.c(d: W.Dec<L.Scale>) -> W.Dec<Req>:
  match d:
    case W.Got{c, s}:
      get_preset.k(c, get_kind(s))
    case W.Bad{}:
      W.Bad{}

def get_preset(s: String) -> W.Dec<Req>:
  get_preset.c(get_scale(s))

def get_wraps.r(us: List<&2, Nat>, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{r, s}:
      W.Got{QWraps{us, r}, s}
    case W.Bad{}:
      W.Bad{}

def get_wraps.us(d: W.Dec<List<&2, Nat>>) -> W.Dec<Req>:
  match d:
    case W.Got{us, s}:
      get_wraps.r(us, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_wraps(s: String) -> W.Dec<Req>:
  get_wraps.us(W.get_list(~Nat, ~W.get_nat, s))

def get_notice.told(ws: List<&2, L.Win>, r: Nat, d: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match d:
    case W.Got{told, s}:
      W.Got{QNotice{ws, r, told}, s}
    case W.Bad{}:
      W.Bad{}

def get_notice.r(ws: List<&2, L.Win>, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{r, s}:
      get_notice.told(ws, r, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_notice.ws(d: W.Dec<List<&2, L.Win>>) -> W.Dec<Req>:
  match d:
    case W.Got{ws, s}:
      get_notice.r(ws, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_notice(s: String) -> W.Dec<Req>:
  get_notice.ws(W.get_list(~L.Win, ~get_win, s))

def get_floor.keep(l: L.Lims, c: B.Ask, d: W.Dec<B.Ask>) -> W.Dec<Req>:
  match d:
    case W.Got{keep, s}:
      W.Got{QFloor{l, c, keep}, s}
    case W.Bad{}:
      W.Bad{}

def get_floor.c(l: L.Lims, d: W.Dec<B.Ask>) -> W.Dec<Req>:
  match d:
    case W.Got{c, s}:
      get_floor.keep(l, c, FB.get_ask(s))
    case W.Bad{}:
      W.Bad{}

def get_floor.l(d: W.Dec<L.Lims>) -> W.Dec<Req>:
  match d:
    case W.Got{l, s}:
      get_floor.c(l, FB.get_ask(s))
    case W.Bad{}:
      W.Bad{}

def get_floor(s: String) -> W.Dec<Req>:
  get_floor.l(get_lims(s))

def get_renew.a(l: L.Lims, mark: B.Amt, now: Nat, d: W.Dec<B.Acct>) -> W.Dec<Req>:
  match d:
    case W.Got{a, s}:
      W.Got{QRenew{l, mark, now, a}, s}
    case W.Bad{}:
      W.Bad{}

def get_renew.now(l: L.Lims, mark: B.Amt, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{now, s}:
      get_renew.a(l, mark, now, FB.get_acct(s))
    case W.Bad{}:
      W.Bad{}

def get_renew.mark(l: L.Lims, d: W.Dec<B.Amt>) -> W.Dec<Req>:
  match d:
    case W.Got{mark, s}:
      get_renew.now(l, mark, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_renew.l(d: W.Dec<L.Lims>) -> W.Dec<Req>:
  match d:
    case W.Got{l, s}:
      get_renew.mark(l, FB.get_amt(s))
    case W.Bad{}:
      W.Bad{}

def get_renew(s: String) -> W.Dec<Req>:
  get_renew.l(get_lims(s))

def get_prefix.ns(text: String, d: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match d:
    case W.Got{ns, s}:
      W.Got{QPrefix{text, ns}, s}
    case W.Bad{}:
      W.Bad{}

def get_prefix.text(d: W.Dec<String>) -> W.Dec<Req>:
  match d:
    case W.Got{text, s}:
      get_prefix.ns(text, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_prefix(s: String) -> W.Dec<Req>:
  get_prefix.text(W.get_str(s))

def get_req.of(n: Nat, s: String) -> W.Dec<Req>:
  match n:
    case 0n:
      get_fill(s)
    case 1n:
      get_profile(s)
    case 2n:
      get_preset(s)
    case 3n:
      get_wraps(s)
    case 4n:
      get_notice(s)
    case 5n:
      get_floor(s)
    case 6n:
      get_renew(s)
    case 7n:
      get_prefix(s)
    case 8n+p:
      W.Bad{}

def get_req.n(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_req.of(n, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.n(W.get_nat(s))

def put_val(v: L.Val, rest: String) -> String:
  match v:
    case L.Unset{}:
      W.put_nat(0n, rest)
    case L.At{n}:
      W.put_nat(1n, W.put_nat(n, rest))
    case L.Unlimited{}:
      W.put_nat(2n, rest)

def put_lims(l: L.Lims, rest: String) -> String:
  match l:
    case L.Lims{c, k, m, n, r}:
      put_val(c, put_val(k, put_val(m, put_val(n, put_val(r, rest)))))

def put_src(x: L.Src, rest: String) -> String:
  match x:
    case L.UntilFinished{}:
      W.put_nat(0n, rest)
    case L.Set{}:
      W.put_nat(1n, rest)
    case L.LimitsProfile{}:
      W.put_nat(2n, rest)
    case L.Profile{}:
      W.put_nat(3n, rest)
    case L.Preset{i}:
      W.put_nat(4n, W.put_nat(i, rest))

def put_filled(f: L.Filled) -> String:
  match f:
    case L.Filled{l, x}:
      match x:
        case L.Srcs{c, k, m, n, r}:
          put_lims(l, put_src(c, put_src(k, put_src(m, put_src(n, put_src(r, ""))))))

def put_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{i}:
      W.put_nat(1n, W.put_nat(i, ""))

def put_told(t: L.Told) -> String:
  match t:
    case L.Told{now, told}:
      W.put_list(~Nat, ~W.put_nat, now, W.put_list(~String, ~W.put_str, told, ""))

def put_mdim(m: Maybe<&2, B.Dim>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{d}:
      W.put_nat(1n, FB.put_dim(d, ""))

def put_key(k: L.Key, rest: String) -> String:
  match k:
    case L.KCost{}:
      W.put_nat(0n, rest)
    case L.KTok{}:
      W.put_nat(1n, rest)
    case L.KTime{}:
      W.put_nat(2n, rest)
    case L.KCalls{}:
      W.put_nat(3n, rest)
    case L.KReqs{}:
      W.put_nat(4n, rest)

def put_pair(p: L.KV, rest: String) -> String:
  match p:
    case L.KV{k, v}:
      put_key(k, W.put_str(v, rest))

def put_prefix(p: L.Prefix) -> String:
  match p:
    case L.Read{ks, ps, r}:
      W.put_nat(0n, W.put_list(~Nat, ~W.put_nat, ks, W.put_list(~L.KV, ~put_pair, ps, W.put_str(r, ""))))
    case L.Refused{w}:
      W.put_nat(1n, W.put_str(w, ""))

def answer(q: Req) -> String:
  match q:
    case QFill{t, k, a, set, ps, own}:
      put_filled(L.fill(t, k, a, set, ps, own))
    case QProfile{k, a}:
      put_lims(L.profile(k, a), "")
    case QPreset{c, k, a}:
      put_lims(L.preset(c, k, a), "")
    case QWraps{us, r}:
      put_mnat(L.plan_wraps(us, r))
    case QNotice{ws, r, told}:
      put_told(L.plan_notice(ws, r, told))
    case QFloor{l, c, keep}:
      put_mdim(L.floor(l, c, keep))
    case QRenew{l, mark, now, a}:
      FB.put_acct(L.renew(l, mark, now, a), "")
    case QPrefix{text, ns}:
      put_prefix(L.prefix(text, ns))

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("limits: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("limits: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
