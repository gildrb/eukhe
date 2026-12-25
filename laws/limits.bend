import Base
import ../bend/budget.bend as B
import ../bend/limits.bend as L
import ../bend/ffi_limits.bend as FL
import ../bend/wire.bend as Wr
import ../spec/budget/limits.bend as S
import ../spec/budget/ledger.bend as SL
import ./budget.bend as Budget
import ./base.bend as LawsBase

def sp_kind_tag(k: L.Run) -> Nat:
  match k:
    case L.Interactive{}:
      0n
    case L.Headless{}:
      1n
    case L.Sdk{}:
      2n
    case L.Scheduled{}:
      3n
    case L.Loop{}:
      4n
    case L.Autoresearch{}:
      5n

def sp_auth_tag(a: L.Auth) -> Nat:
  match a:
    case L.Plan{}:
      0n
    case L.ApiKey{}:
      1n
    case L.Local{}:
      2n

def sp_on(t: L.Toggle) -> Bool:
  match t:
    case L.Off{}:
      False{}
    case L.On{}:
      True{}

def sp_w_val(v: L.Val, rest: String) -> String:
  match v:
    case L.Unset{}:
      Wr.put_nat(0n, rest)
    case L.At{n}:
      Wr.put_nat(1n, Wr.put_nat(n, rest))
    case L.Unlimited{}:
      Wr.put_nat(2n, rest)

def sp_w_lims(l: L.Lims, rest: String) -> String:
  match l:
    case L.Lims{c, k, m, n, r}:
      sp_w_val(c, sp_w_val(k, sp_w_val(m, sp_w_val(n, sp_w_val(r, rest)))))

def sp_w_src(x: L.Src, rest: String) -> String:
  match x:
    case L.UntilFinished{}:
      Wr.put_nat(0n, rest)
    case L.Set{}:
      Wr.put_nat(1n, rest)
    case L.LimitsProfile{}:
      Wr.put_nat(2n, rest)
    case L.Profile{}:
      Wr.put_nat(3n, rest)
    case L.Preset{i}:
      Wr.put_nat(4n, Wr.put_nat(i, rest))

def sp_w_win(w: L.Win, rest: String) -> String:
  match w:
    case L.Win{l, u}:
      Wr.put_str(l, Wr.put_nat(u, rest))

def sp_scale_tag(s: L.Scale) -> Nat:
  match s:
    case L.Quick{}:
      0n
    case L.Deep{}:
      1n

def sp_key_tag(k: L.Key) -> Nat:
  match k:
    case L.KCost{}:
      0n
    case L.KTok{}:
      1n
    case L.KTime{}:
      2n
    case L.KCalls{}:
      3n
    case L.KReqs{}:
      4n

def sp_w_req(q: FL.Req, rest: String) -> String:
  match q:
    case FL.QFill{t, k, a, set, ps, own}:
      Wr.put_nat(0n, Wr.put_bool(sp_on(t), Wr.put_nat(sp_kind_tag(k), Wr.put_nat(sp_auth_tag(a), sp_w_lims(set, Wr.put_list(~L.Lims, ~sp_w_lims, ps, sp_w_lims(own, rest)))))))
    case FL.QProfile{k, a}:
      Wr.put_nat(1n, Wr.put_nat(sp_kind_tag(k), Wr.put_nat(sp_auth_tag(a), rest)))
    case FL.QPreset{s, k, a}:
      Wr.put_nat(2n, Wr.put_nat(sp_scale_tag(s), Wr.put_nat(sp_kind_tag(k), Wr.put_nat(sp_auth_tag(a), rest))))
    case FL.QWraps{us, r}:
      Wr.put_nat(3n, Wr.put_list(~Nat, ~Wr.put_nat, us, Wr.put_nat(r, rest)))
    case FL.QNotice{ws, r, told}:
      Wr.put_nat(4n, Wr.put_list(~L.Win, ~sp_w_win, ws, Wr.put_nat(r, Wr.put_list(~String, ~Wr.put_str, told, rest))))
    case FL.QFloor{l, c, keep}:
      Wr.put_nat(5n, sp_w_lims(l, Budget.sp_w_ask(c, Budget.sp_w_ask(keep, rest))))
    case FL.QRenew{l, mark, now, a}:
      Wr.put_nat(6n, sp_w_lims(l, Budget.sp_w_amt(mark, Wr.put_nat(now, Budget.sp_w_acct(a, rest)))))
    case FL.QPrefix{text, ns}:
      Wr.put_nat(7n, Wr.put_str(text, Wr.put_list(~String, ~Wr.put_str, ns, rest)))

def sp_w_kv(p: L.KV, rest: String) -> String:
  match p:
    case L.KV{k, v}:
      Wr.put_nat(sp_key_tag(k), Wr.put_str(v, rest))

def sp_w_filled(f: L.Filled) -> String:
  match f:
    case L.Filled{l, L.Srcs{c, k, m, n, r}}:
      sp_w_lims(l, sp_w_src(c, sp_w_src(k, sp_w_src(m, sp_w_src(n, sp_w_src(r, ""))))))

def sp_w_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{i}:
      Wr.put_nat(1n, Wr.put_nat(i, ""))

def sp_w_told(t: L.Told) -> String:
  match t:
    case L.Told{now, after}:
      Wr.put_list(~Nat, ~Wr.put_nat, now, Wr.put_list(~String, ~Wr.put_str, after, ""))

def sp_w_mdim(m: Maybe<&2, B.Dim>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{d}:
      Wr.put_nat(1n, Wr.put_nat(Budget.sp_dim_tag(d), ""))

def sp_w_prefix(p: L.Prefix) -> String:
  match p:
    case L.Read{ks, kvs, r}:
      Wr.put_nat(0n, Wr.put_list(~Nat, ~Wr.put_nat, ks, Wr.put_list(~L.KV, ~sp_w_kv, kvs, Wr.put_str(r, ""))))
    case L.Refused{w}:
      Wr.put_nat(1n, Wr.put_str(w, ""))

def sp_w_reply(q: FL.Req) -> String:
  match q:
    case FL.QFill{t, k, a, set, ps, own}:
      sp_w_filled(L.fill(t, k, a, set, ps, own))
    case FL.QProfile{k, a}:
      sp_w_lims(L.profile(k, a), "")
    case FL.QPreset{s, k, a}:
      sp_w_lims(L.preset(s, k, a), "")
    case FL.QWraps{us, r}:
      sp_w_mnat(L.plan_wraps(us, r))
    case FL.QNotice{ws, r, told}:
      sp_w_told(L.plan_notice(ws, r, told))
    case FL.QFloor{l, c, keep}:
      sp_w_mdim(L.floor(l, c, keep))
    case FL.QRenew{l, mark, now, a}:
      Budget.sp_w_acct(L.renew(l, mark, now, a), "")
    case FL.QPrefix{text, ns}:
      sp_w_prefix(L.prefix(text, ns))

def sp_fit_val(v: L.Val) -> Bool:
  match v:
    case L.Unset{}:
      True{}
    case L.At{n}:
      LawsBase.wire_fits(n)
    case L.Unlimited{}:
      True{}

def sp_fit_lims(l: L.Lims) -> Bool:
  match l:
    case L.Lims{c, k, m, n, r}:
      Bool.and(sp_fit_val(c), Bool.and(sp_fit_val(k), Bool.and(sp_fit_val(m), Bool.and(sp_fit_val(n), sp_fit_val(r)))))

def sp_fit_limss(ls: List<&2, L.Lims>) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{h, t}:
      Bool.and(sp_fit_lims(h), sp_fit_limss(t))

def sp_fit_wins(ws: List<&2, L.Win>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case Con{L.Win{+l, u}, t}:
      Bool.and(LawsBase.wire_fits(String.length(l)), Bool.and(LawsBase.wire_fits(u), sp_fit_wins(t)))

def sp_fit_req(q: FL.Req) -> Bool:
  match q:
    case FL.QFill{t, k, a, set, +ps, own}:
      Bool.and(sp_fit_lims(set), Bool.and(LawsBase.wire_fits(List.length(&2, L.Lims, ps)), Bool.and(sp_fit_limss(ps), sp_fit_lims(own))))
    case FL.QProfile{k, a}:
      True{}
    case FL.QPreset{s, k, a}:
      True{}
    case FL.QWraps{+us, r}:
      Bool.and(LawsBase.wire_fits(List.length(&2, Nat, us)), Bool.and(LawsBase.wire_nats_fit(us), LawsBase.wire_fits(r)))
    case FL.QNotice{+ws, r, +told}:
      Bool.and(LawsBase.wire_fits(List.length(&2, L.Win, ws)), Bool.and(sp_fit_wins(ws), Bool.and(LawsBase.wire_fits(r), LawsBase.wire_strs_fit(told))))
    case FL.QFloor{l, c, keep}:
      Bool.and(sp_fit_lims(l), Bool.and(Budget.sp_fit_ask(c), Budget.sp_fit_ask(keep)))
    case FL.QRenew{l, mark, now, a}:
      Bool.and(sp_fit_lims(l), Bool.and(Budget.sp_fit_amt(mark), Bool.and(LawsBase.wire_fits(now), Budget.sp_fit_acct(a))))
    case FL.QPrefix{text, +ns}:
      Bool.and(LawsBase.wire_fits(String.length(text)), LawsBase.wire_strs_fit(ns))

type Spot is Data:
  AtReq{}
  AtKind{}
  AtAuth{}
  AtScale{}
  InLims{d: B.Dim}
  InPreset{j: Nat, d: B.Dim}
  InOwn{d: B.Dim}

def sp_unknown(p: Spot, m: Nat) -> Nat:
  match p:
    case AtReq{}:
      8n+m
    case AtKind{}:
      6n+m
    case AtAuth{}:
      3n+m
    case AtScale{}:
      2n+m
    case InLims{d}:
      3n+m
    case InPreset{j, d}:
      3n+m
    case InOwn{d}:
      3n+m

def sp_w_lims_cut(l: L.Lims, d: B.Dim, bad: String) -> String:
  match l:
    case L.Lims{c, k, m, n, r}:
      match d:
        case B.Cost{}:
          bad
        case B.Tok{}:
          sp_w_val(c, bad)
        case B.Time{}:
          sp_w_val(c, sp_w_val(k, bad))
        case B.Calls{}:
          sp_w_val(c, sp_w_val(k, sp_w_val(m, bad)))
        case B.Reqs{}:
          sp_w_val(c, sp_w_val(k, sp_w_val(m, sp_w_val(n, bad))))

def sp_w_items_cut.then(h: L.Lims, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match r:
    case None{}:
      None{}
    case Some{s}:
      Some{sp_w_lims(h, s)}

def sp_w_items_cut(ps: List<&2, L.Lims>, j: Nat, d: B.Dim, bad: String) -> Maybe<&2, String>:
  match ps:
    case Nil{}:
      None{}
    case Con{h, t}:
      match j:
        case 0n:
          Some{sp_w_lims_cut(h, d, bad)}
        case 1n+i:
          sp_w_items_cut.then(h, sp_w_items_cut(t, i, d, bad))

def sp_w_fill_head(t: L.Toggle, k: L.Run, a: L.Auth, rest: String) -> String:
  Wr.put_nat(0n, Wr.put_bool(sp_on(t), Wr.put_nat(sp_kind_tag(k), Wr.put_nat(sp_auth_tag(a), rest))))

def sp_w_fill_cut.ps(t: L.Toggle, k: L.Run, a: L.Auth, set: L.Lims, n: Nat, r: Maybe<&2, String>) -> Maybe<&2, String>:
  match r:
    case None{}:
      None{}
    case Some{s}:
      Some{sp_w_fill_head(t, k, a, sp_w_lims(set, Wr.put_nat(n, s)))}

def sp_w_fill_cut(p: Spot, t: L.Toggle, k: L.Run, a: L.Auth, set: L.Lims, +ps: List<&2, L.Lims>, own: L.Lims, bad: String) -> Maybe<&2, String>:
  match p:
    case AtReq{}:
      Some{bad}
    case AtKind{}:
      Some{Wr.put_nat(0n, Wr.put_bool(sp_on(t), bad))}
    case AtAuth{}:
      Some{Wr.put_nat(0n, Wr.put_bool(sp_on(t), Wr.put_nat(sp_kind_tag(k), bad)))}
    case AtScale{}:
      None{}
    case InLims{d}:
      Some{sp_w_fill_head(t, k, a, sp_w_lims_cut(set, d, bad))}
    case InPreset{j, d}:
      sp_w_fill_cut.ps(t, k, a, set, List.length(&2, L.Lims, ps), sp_w_items_cut(ps, j, d, bad))
    case InOwn{d}:
      Some{sp_w_fill_head(t, k, a, sp_w_lims(set, Wr.put_list(~L.Lims, ~sp_w_lims, ps, sp_w_lims_cut(own, d, bad))))}

def sp_w_only_cut(p: Spot, bad: String) -> Maybe<&2, String>:
  match p:
    case AtReq{}:
      Some{bad}
    case AtKind{}:
      None{}
    case AtAuth{}:
      None{}
    case AtScale{}:
      None{}
    case InLims{d}:
      None{}
    case InPreset{j, d}:
      None{}
    case InOwn{d}:
      None{}

def sp_w_req_cut(q: FL.Req, p: Spot, bad: String) -> Maybe<&2, String>:
  match q:
    case FL.QFill{t, k, a, set, ps, own}:
      sp_w_fill_cut(p, t, k, a, set, ps, own, bad)
    case FL.QProfile{k, a}:
      match p:
        case AtReq{}:
          Some{bad}
        case AtKind{}:
          Some{Wr.put_nat(1n, bad)}
        case AtAuth{}:
          Some{Wr.put_nat(1n, Wr.put_nat(sp_kind_tag(k), bad))}
        case AtScale{}:
          None{}
        case InLims{d}:
          None{}
        case InPreset{j, d}:
          None{}
        case InOwn{d}:
          None{}
    case FL.QPreset{s, k, a}:
      match p:
        case AtReq{}:
          Some{bad}
        case AtKind{}:
          Some{Wr.put_nat(2n, Wr.put_nat(sp_scale_tag(s), bad))}
        case AtAuth{}:
          Some{Wr.put_nat(2n, Wr.put_nat(sp_scale_tag(s), Wr.put_nat(sp_kind_tag(k), bad)))}
        case AtScale{}:
          Some{Wr.put_nat(2n, bad)}
        case InLims{d}:
          None{}
        case InPreset{j, d}:
          None{}
        case InOwn{d}:
          None{}
    case FL.QWraps{us, r}:
      sp_w_only_cut(p, bad)
    case FL.QNotice{ws, r, told}:
      sp_w_only_cut(p, bad)
    case FL.QFloor{l, c, keep}:
      match p:
        case AtReq{}:
          Some{bad}
        case AtKind{}:
          None{}
        case AtAuth{}:
          None{}
        case AtScale{}:
          None{}
        case InLims{d}:
          Some{Wr.put_nat(5n, sp_w_lims_cut(l, d, bad))}
        case InPreset{j, d}:
          None{}
        case InOwn{d}:
          None{}
    case FL.QRenew{l, mark, now, a}:
      match p:
        case AtReq{}:
          Some{bad}
        case AtKind{}:
          None{}
        case AtAuth{}:
          None{}
        case AtScale{}:
          None{}
        case InLims{d}:
          Some{Wr.put_nat(6n, sp_w_lims_cut(l, d, bad))}
        case InPreset{j, d}:
          None{}
        case InOwn{d}:
          None{}
    case FL.QPrefix{text, ns}:
      sp_w_only_cut(p, bad)

def sp_w_req_bad(q: FL.Req, +p: Spot, m: Nat, rest: String) -> Maybe<&2, String>:
  sp_w_req_cut(q, p, Wr.put_nat(sp_unknown(p, m), rest))

law limits_set_wins:
  for t: L.Toggle
  for k: L.Run
  for a: L.Auth
  for +set: L.Lims
  for ps: List<&2, L.Lims>
  for own: L.Lims
  for +d: B.Dim
  for g: {S.given(S.dim(d, set)) == True{} : Bool}
  {S.filled(d, L.fill(t, k, a, set, ps, own)) == L.Pick{S.dim(d, set), L.Set{}} : L.Pick}

law limits_preset_last:
  for t: L.Toggle
  for k: L.Run
  for a: L.Auth
  for +set: L.Lims
  for +ps: List<&2, L.Lims>
  for own: L.Lims
  for +d: B.Dim
  for p: L.Pick
  for g: {S.given(S.dim(d, set)) == False{} : Bool}
  for e: {S.last(d, ps) == Some{p} : Maybe<&2, L.Pick>}
  {S.filled(d, L.fill(t, k, a, set, ps, own)) == p : L.Pick}

law limits_off_until_finished:
  for k: L.Run
  for a: L.Auth
  for +set: L.Lims
  for +ps: List<&2, L.Lims>
  for own: L.Lims
  for +d: B.Dim
  for g: {S.given(S.dim(d, set)) == False{} : Bool}
  for e: {S.last(d, ps) == None{} : Maybe<&2, L.Pick>}
  {S.filled(d, L.fill(L.Off{}, k, a, set, ps, own)) == L.Pick{L.Unlimited{}, L.UntilFinished{}} : L.Pick}

law limits_on_profile:
  for k: L.Run
  for a: L.Auth
  for +set: L.Lims
  for +ps: List<&2, L.Lims>
  for +own: L.Lims
  for +d: B.Dim
  for g: {S.given(S.dim(d, set)) == False{} : Bool}
  for e: {S.last(d, ps) == None{} : Maybe<&2, L.Pick>}
  for h: {S.given(S.dim(d, own)) == True{} : Bool}
  {S.filled(d, L.fill(L.On{}, k, a, set, ps, own)) == L.Pick{S.dim(d, own), L.Profile{}} : L.Pick}

law limits_on_table:
  for +k: L.Run
  for +a: L.Auth
  for +set: L.Lims
  for +ps: List<&2, L.Lims>
  for +own: L.Lims
  for +d: B.Dim
  for g: {S.given(S.dim(d, set)) == False{} : Bool}
  for e: {S.last(d, ps) == None{} : Maybe<&2, L.Pick>}
  for h: {S.given(S.dim(d, own)) == False{} : Bool}
  {S.filled(d, L.fill(L.On{}, k, a, set, ps, own)) == S.table(S.dim(d, L.profile(k, a))) : L.Pick}

law limits_profile_table:
  {[L.profile(L.Interactive{}, L.Plan{}), L.profile(L.Interactive{}, L.ApiKey{}), L.profile(L.Interactive{}, L.Local{}), L.profile(L.Headless{}, L.Plan{}), L.profile(L.Headless{}, L.ApiKey{}), L.profile(L.Headless{}, L.Local{}), L.profile(L.Sdk{}, L.Plan{}), L.profile(L.Sdk{}, L.ApiKey{}), L.profile(L.Sdk{}, L.Local{})] == [L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.Unset{}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.Unset{}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.Unset{}, L.At{3200n}}] : List<&2, L.Lims>} &
  {[L.profile(L.Scheduled{}, L.Plan{}), L.profile(L.Scheduled{}, L.ApiKey{}), L.profile(L.Scheduled{}, L.Local{}), L.profile(L.Loop{}, L.Plan{}), L.profile(L.Loop{}, L.ApiKey{}), L.profile(L.Loop{}, L.Local{}), L.profile(L.Autoresearch{}, L.Plan{}), L.profile(L.Autoresearch{}, L.ApiKey{}), L.profile(L.Autoresearch{}, L.Local{})] == [L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{4000n}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.Unset{}, L.At{3200n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{28800000n}, L.At{8000n}, L.At{6400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{28800000n}, L.At{8000n}, L.At{6400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{28800000n}, L.Unset{}, L.At{6400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{43200000n}, L.At{12000n}, L.At{9600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{43200000n}, L.At{12000n}, L.At{9600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{43200000n}, L.Unset{}, L.At{9600n}}] : List<&2, L.Lims>}

law limits_preset_table:
  {[L.preset(L.Quick{}, L.Interactive{}, L.Plan{}), L.preset(L.Quick{}, L.Interactive{}, L.ApiKey{}), L.preset(L.Quick{}, L.Interactive{}, L.Local{}), L.preset(L.Quick{}, L.Headless{}, L.Plan{}), L.preset(L.Quick{}, L.Headless{}, L.ApiKey{}), L.preset(L.Quick{}, L.Headless{}, L.Local{}), L.preset(L.Quick{}, L.Sdk{}, L.Plan{}), L.preset(L.Quick{}, L.Sdk{}, L.ApiKey{}), L.preset(L.Quick{}, L.Sdk{}, L.Local{}), L.preset(L.Quick{}, L.Scheduled{}, L.Plan{}), L.preset(L.Quick{}, L.Scheduled{}, L.ApiKey{}), L.preset(L.Quick{}, L.Scheduled{}, L.Local{}), L.preset(L.Quick{}, L.Loop{}, L.Plan{}), L.preset(L.Quick{}, L.Loop{}, L.ApiKey{}), L.preset(L.Quick{}, L.Loop{}, L.Local{}), L.preset(L.Quick{}, L.Autoresearch{}, L.Plan{}), L.preset(L.Quick{}, L.Autoresearch{}, L.ApiKey{}), L.preset(L.Quick{}, L.Autoresearch{}, L.Local{})] == [L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.Unset{}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.Unset{}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{3600000n}, L.Unset{}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{900000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{900000n}, L.At{1000n}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{900000n}, L.Unset{}, L.At{800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{7200000n}, L.At{2000n}, L.At{1600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{7200000n}, L.At{2000n}, L.At{1600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{7200000n}, L.Unset{}, L.At{1600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{10800000n}, L.At{3000n}, L.At{2400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{10800000n}, L.At{3000n}, L.At{2400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{10800000n}, L.Unset{}, L.At{2400n}}] : List<&2, L.Lims>} &
  {[L.preset(L.Deep{}, L.Interactive{}, L.Plan{}), L.preset(L.Deep{}, L.Interactive{}, L.ApiKey{}), L.preset(L.Deep{}, L.Interactive{}, L.Local{}), L.preset(L.Deep{}, L.Headless{}, L.Plan{}), L.preset(L.Deep{}, L.Headless{}, L.ApiKey{}), L.preset(L.Deep{}, L.Headless{}, L.Local{}), L.preset(L.Deep{}, L.Sdk{}, L.Plan{}), L.preset(L.Deep{}, L.Sdk{}, L.ApiKey{}), L.preset(L.Deep{}, L.Sdk{}, L.Local{}), L.preset(L.Deep{}, L.Scheduled{}, L.Plan{}), L.preset(L.Deep{}, L.Scheduled{}, L.ApiKey{}), L.preset(L.Deep{}, L.Scheduled{}, L.Local{}), L.preset(L.Deep{}, L.Loop{}, L.Plan{}), L.preset(L.Deep{}, L.Loop{}, L.ApiKey{}), L.preset(L.Deep{}, L.Loop{}, L.Local{}), L.preset(L.Deep{}, L.Autoresearch{}, L.Plan{}), L.preset(L.Deep{}, L.Autoresearch{}, L.ApiKey{}), L.preset(L.Deep{}, L.Autoresearch{}, L.Local{})] == [L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.Unset{}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.Unset{}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{57600000n}, L.Unset{}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.At{16000n}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{14400000n}, L.Unset{}, L.At{12800n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{115200000n}, L.At{32000n}, L.At{25600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{115200000n}, L.At{32000n}, L.At{25600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{115200000n}, L.Unset{}, L.At{25600n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{172800000n}, L.At{48000n}, L.At{38400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{172800000n}, L.At{48000n}, L.At{38400n}}, L.Lims{L.Unset{}, L.Unset{}, L.At{172800000n}, L.Unset{}, L.At{38400n}}] : List<&2, L.Lims>}

law limits_plan_wraps_first:
  for +us: List<&2, Nat>
  for +r: Nat
  {L.plan_wraps(us, r) == S.over(us, Nat.sub(1000n, r)) : Maybe<&2, Nat>}

law limits_notice_tells:
  for +ws: List<&2, L.Win>
  for +r: Nat
  for +told: List<&2, String>
  {S.now(L.plan_notice(ws, r, told)) == S.fresh(ws, Nat.sub(1000n, r), told) : List<&2, Nat>}

law limits_notice_told:
  for +ws: List<&2, L.Win>
  for +r: Nat
  for +told: List<&2, String>
  for +s: String
  {S.among(s, S.told(L.plan_notice(ws, r, told))) == S.told_after(s, ws, Nat.sub(1000n, r), told) : Bool}

def sp_distinct(ls: List<&2, String>) -> Bool:
  match ls:
    case Nil{}:
      True{}
    case Con{+h, +t}:
      Bool.and(Bool.not(S.among(h, t)), sp_distinct(t))

law limits_notice_told_once:
  for +ws: List<&2, L.Win>
  for +r: Nat
  for +told: List<&2, String>
  for dw: {S.distinct(ws) == True{} : Bool}
  for dt: {sp_distinct(told) == True{} : Bool}
  {sp_distinct(S.told(L.plan_notice(ws, r, told))) == True{} : Bool}

law limits_notice_kept_once:
  for +ws: List<&2, L.Win>
  for +r: Nat
  for +told: List<&2, String>
  {sp_distinct(S.told(L.plan_notice(ws, r, told))) == True{} : Bool}

law limits_notice_example:
  {[S.now(L.plan_notice([L.Win{"5h", 850n}, L.Win{"7d", 100n}], 200n, Nil{})), S.now(L.plan_notice([L.Win{"5h", 850n}, L.Win{"7d", 100n}], 200n, ["5h"])), S.now(L.plan_notice([L.Win{"5h", 900n}], 200n, S.told(L.plan_notice([L.Win{"5h", 100n}], 200n, ["5h"]))))] == [[0n], Nil{}, [0n]] : List<&2, List<&2, Nat>>} &
  {[S.told(L.plan_notice([L.Win{"5h", 850n}, L.Win{"7d", 100n}], 200n, Nil{})), S.told(L.plan_notice([L.Win{"5h", 100n}], 200n, ["5h", "7d"])), S.told(L.plan_notice([L.Win{"7d", 100n}], 200n, ["5h"]))] == [["5h"], ["7d"], ["5h"]] : List<&2, List<&2, String>>}

law limits_floor_is_reserve:
  for +l: L.Lims
  for +c: B.Ask
  for +keep: B.Ask
  for id: Nat
  for step: B.Ask
  for h: {S.bounded(l) == True{} : Bool}
  {L.floor(l, c, keep) == S.short(B.reserve(B.Work{}, B.Working{}, id, 0n, SL.nothing(), keep, step, c, Nil{}, S.fresh_acct(l))) : Maybe<&2, B.Dim>}

law limits_floor_unbounded:
  for +l: L.Lims
  for c: B.Ask
  for keep: B.Ask
  for +d: B.Dim
  for h: {S.is_at(S.dim(d, l)) == False{} : Bool}
  {S.names(d, L.floor(l, c, keep)) == False{} : Bool}

law limits_floor_drops_unbounded:
  for l: L.Lims
  for c: B.Ask
  for keep: B.Ask
  {L.floor(l, c, keep) == L.floor(S.closed(l), S.only(l, c), S.only(l, keep)) : Maybe<&2, B.Dim>}

law limits_renew_conserves:
  for +l: L.Lims
  for +mark: B.Amt
  for now: Nat
  for +a: B.Acct
  for +d: B.Dim
  for sd: {S.spent_dim(d) == True{} : Bool}
  for h: {S.is_at(S.dim(d, l)) == True{} : Bool}
  {Nat.add(SL.at(d, SL.free(L.renew(l, mark, now, a))), S.use(d, mark, a)) == Nat.max(S.num(S.dim(d, l)), S.use(d, mark, a)) : Nat}

law limits_renew_unbounded_keeps:
  for +l: L.Lims
  for mark: B.Amt
  for now: Nat
  for +a: B.Acct
  for +d: B.Dim
  for h: {S.is_at(S.dim(d, l)) == False{} : Bool}
  {SL.at(d, SL.free(L.renew(l, mark, now, a))) == SL.at(d, SL.free(a)) : Nat}

law limits_renew_keeps:
  for +l: L.Lims
  for mark: B.Amt
  for +now: Nat
  for +a: B.Acct
  {(SL.spent(L.renew(l, mark, now, a)), (SL.lent(L.renew(l, mark, now, a)), (SL.over(L.renew(l, mark, now, a)), (SL.holds(L.renew(l, mark, now, a)), SL.until(L.renew(l, mark, now, a)))))) == (SL.spent(a), (SL.lent(a), (SL.over(a), (SL.holds(a), S.deadline(S.dim(B.Time{}, l), now, SL.until(a)))))) : B.Amt & (B.Amt & (B.Amt & (List<&2, B.Hold> & Nat)))}

law limits_prefix_untouched:
  for +s: String
  for ns: List<&2, String>
  for h: {S.opens(s) == False{} : Bool}
  {L.prefix(s, ns) == L.Read{Nil{}, Nil{}, s} : L.Prefix}

law limits_prefix_reads:
  for +a: Char
  for +b: Char
  for +xs: List<&2, S.Item>
  for +t: String
  for +ns: List<&2, String>
  for ho: {S.opener(a, b) == True{} : Bool}
  for hx: {S.items(xs) == True{} : Bool}
  for ht: {S.spaces(t) == True{} : Bool}
  {L.prefix(SCon{a, SCon{b, S.spell(xs, t)}}, ns) == S.prefix_of(xs, t, ns, Nil{}) : L.Prefix}

law limits_prefix_example:
  {[L.prefix("/b quick 2h after lunch", ["quick"]), L.prefix("/b cost=1,5 time=２h  hi  there", ["quick"]), L.prefix("/b cost=1 cost=2 x", Nil{}), L.prefix("/b time= x", Nil{}), L.prefix("/b deep x=1 cost=2", ["quick", "deep"]), L.prefix("/bob hi", Nil{}), L.prefix("／ｂ\tquick", ["quick"])] == [L.Read{[0n], Nil{}, "2h after lunch"}, L.Read{Nil{}, [L.KV{L.KCost{}, "1.5"}, L.KV{L.KTime{}, "2h"}], "hi  there"}, L.Refused{"cost=2"}, L.Refused{"time="}, L.Read{[1n], Nil{}, "x=1 cost=2"}, L.Read{Nil{}, Nil{}, "/bob hi"}, L.Read{[0n], Nil{}, ""}] : List<&2, L.Prefix>}

law limits_entry_answers:
  for +q: FL.Req
  for fit: {sp_fit_req(q) == True{} : Bool}
  {FL.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law limits_entry_left_over:
  for +q: FL.Req
  for +ch: Char
  for +t: String
  for fit: {sp_fit_req(q) == True{} : Bool}
  {FL.ffi(sp_w_req(q, SCon{ch, t})) == Wr.err("limits: malformed request") : String}

law limits_entry_unknown_tag:
  for +k: L.Run
  for +m: Nat
  for +a: Nat
  for +b: Nat
  for +c: Nat
  for +d: Nat
  for +rest: String
  for fm: {LawsBase.wire_fits(8n+m) == True{} : Bool}
  for fa: {LawsBase.wire_fits(6n+a) == True{} : Bool}
  for fb: {LawsBase.wire_fits(3n+b) == True{} : Bool}
  for fc: {LawsBase.wire_fits(2n+c) == True{} : Bool}
  for fd: {LawsBase.wire_fits(3n+d) == True{} : Bool}
  {FL.ffi(Wr.put_nat(8n+m, rest)) == Wr.err("limits: malformed request") : String} &
  {FL.ffi(Wr.put_nat(1n, Wr.put_nat(6n+a, rest))) == Wr.err("limits: malformed request") : String} &
  {FL.ffi(Wr.put_nat(1n, Wr.put_nat(sp_kind_tag(k), Wr.put_nat(3n+b, rest)))) == Wr.err("limits: malformed request") : String} &
  {FL.ffi(Wr.put_nat(2n, Wr.put_nat(2n+c, rest))) == Wr.err("limits: malformed request") : String} &
  {FL.ffi(Wr.put_nat(5n, Wr.put_nat(3n+d, rest))) == Wr.err("limits: malformed request") : String}

law limits_entry_tag_anywhere:
  for +q: FL.Req
  for +p: Spot
  for +m: Nat
  for +rest: String
  for +s: String
  for fit: {sp_fit_req(q) == True{} : Bool}
  for fu: {LawsBase.wire_fits(sp_unknown(p, m)) == True{} : Bool}
  for at: {sp_w_req_bad(q, p, m, rest) == Some{s} : Maybe<&2, String>}
  {FL.ffi(s) == Wr.err("limits: malformed request") : String}

law limits_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FL.ffi(s)) == True{} : Bool}
  {FL.ffi(s) == Wr.err("limits: malformed request") : String}

law limits_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FL.ffi(s)) == False{} : Bool}
  exs q: FL.Req
  {s == sp_w_req(q, "") : String} & {sp_fit_req(q) == True{} : Bool}

law limits_entry_example:
  {[FL.ffi("3,3,10,800,900,200,"), FL.ffi("4,2,2,5h900,2,7d100,200,1,2,7d"), FL.ffi("7,23,/b quick 2h after lunch1,5,quick")] == ["1,1,", "1,0,1,2,5h", "0,1,0,0,14,2h after lunch"] : List<&2, String>} &
  {[FL.ffi("8,"), FL.ffi("1,0,0,x"), FL.ffi("1,6,0,")] == [Wr.err("limits: malformed request"), Wr.err("limits: malformed request"), Wr.err("limits: malformed request")] : List<&2, String>}
