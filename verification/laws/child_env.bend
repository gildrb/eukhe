import Base
import ../bend/child_env.bend as Env
import ../bend/ffi_child_env.bend as FEnv
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law env_drops_credentials:
  for +reg: List<&2, String>
  for base: List<&2, Env.Var>
  for over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.child(reg, Nil{}, base, over))
  {Env.cred(reg, Env.Var.name(v)) == False{} : Bool}

law env_kernel_keeps_only_listed:
  for +reg: List<&2, String>
  for +keep: List<&2, String>
  for base: List<&2, Env.Var>
  for over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.child(reg, keep, base, over))
  for c: {Env.cred(reg, Env.Var.name(v)) == True{} : Bool}
  ({Env.listed(keep, Env.Var.name(v)) == True{} : Bool} & {Env.registered(reg, Env.Var.name(v)) == False{} : Bool})

law env_keeps_the_rest:
  for +reg: List<&2, String>
  for +keep: List<&2, String>
  for base: List<&2, Env.Var>
  for over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.merge(base, over))
  for c: {Env.cred(reg, Env.Var.name(v)) == False{} : Bool}
  Env.In(v, Env.child(reg, keep, base, over))

law env_keeps_listed:
  for +reg: List<&2, String>
  for +keep: List<&2, String>
  for base: List<&2, Env.Var>
  for over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.merge(base, over))
  for k: {Env.listed(keep, Env.Var.name(v)) == True{} : Bool}
  for r: {Env.registered(reg, Env.Var.name(v)) == False{} : Bool}
  Env.In(v, Env.child(reg, keep, base, over))

def env_named(+n: String, xs: List<&2, Env.Var>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case v <> rest:
      Bool.or(String.eq(Env.Var.name(v), n), env_named(n, rest))

law env_child_from_merge:
  for +reg: List<&2, String>
  for +keep: List<&2, String>
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.child(reg, keep, base, over))
  Env.In(v, Env.merge(base, over))

law env_overlay_in_merge:
  for base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, over)
  Env.In(v, Env.merge(base, over))

law env_base_in_merge:
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, base)
  for free: {env_named(Env.Var.name(v), over) == False{} : Bool}
  Env.In(v, Env.merge(base, over))

law env_merge_named_from_overlay:
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.merge(base, over))
  for hit: {env_named(Env.Var.name(v), over) == True{} : Bool}
  Env.In(v, over)

law env_merge_from_inputs:
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  for i: Env.In(v, Env.merge(base, over))
  Or(Env.In(v, over), (Env.In(v, base) & {env_named(Env.Var.name(v), over) == False{} : Bool}))

law env_cred_example:
  {[Env.cred(Nil{}, "OPENAI_API_KEY"), Env.cred(Nil{}, "my_apikey"), Env.cred(Nil{}, "GITHUB_TOKEN"), Env.cred(Nil{}, "TOKENIZERS_PARALLELISM"), Env.cred(Nil{}, "AWS_WEB_IDENTITY_TOKEN_FILE"), Env.cred(Nil{}, "aws_secret_access_key"), Env.cred(Nil{}, "PGPASSWORD"), Env.cred(Nil{}, "db_passwd"), Env.cred(Nil{}, "GPG_PASSPHRASE"), Env.cred(Nil{}, "GOOGLE_APPLICATION_CREDENTIALS"), Env.cred(Nil{}, "TLS_PRIVATE_KEY"), Env.cred(Nil{}, "S3_ACCESS_KEY")] == [True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

law env_not_cred_example:
  {[Env.cred(Nil{}, "PATH"), Env.cred(Nil{}, "HOME"), Env.cred(Nil{}, "SSH_AUTH_SOCK"), Env.cred(Nil{}, "XAUTHORITY"), Env.cred(Nil{}, "KEYTIMEOUT"), Env.cred(Nil{}, "SSH_ASKPASS"), Env.cred(Nil{}, "LS_COLORS")] == [False{}, False{}, False{}, False{}, False{}, False{}, False{}] : List<&2, Bool>}

law env_registry_example:
  {[Env.cred(["AWS_PROFILE"], "aws_profile"), Env.registered(["AWS_PROFILE"], "aws_profile"), Env.registered(Nil{}, "aws_profile"), Env.cred(Nil{}, "AWS_PROFILE")] == [True{}, True{}, False{}, False{}] : List<&2, Bool>}

law env_step_example:
  {Env.child(["OPENAI_API_KEY"], Nil{}, [Env.Var{"PATH", "/bin"}, Env.Var{"OPENAI_API_KEY", "sk"}, Env.Var{"db_password", "h"}, Env.Var{"HOME", "/home"}], [Env.Var{"GITHUB_TOKEN", "g"}, Env.Var{"PATH", "/usr/bin"}, Env.Var{"EUKHE_CODING_AGENT_DIR", "/agent"}]) == [Env.Var{"PATH", "/usr/bin"}, Env.Var{"EUKHE_CODING_AGENT_DIR", "/agent"}, Env.Var{"HOME", "/home"}] : List<&2, Env.Var>}

law env_kernel_example:
  {Env.child(["OPENAI_API_KEY"], ["GITHUB_TOKEN", "OPENAI_API_KEY"], [Env.Var{"PATH", "/bin"}, Env.Var{"OPENAI_API_KEY", "sk"}, Env.Var{"GITHUB_TOKEN", "g"}, Env.Var{"SLACK_SECRET", "x"}], Nil{}) == [Env.Var{"PATH", "/bin"}, Env.Var{"GITHUB_TOKEN", "g"}] : List<&2, Env.Var>}

law env_rust_table_example:
  {[Env.child(env_rust_registry(), Nil{}, env_rust_base(), Nil{}), Env.child(env_rust_registry(), env_rust_names(), env_rust_base(), Nil{})] == [[Env.Var{"PATH", "x"}, Env.Var{"HOME", "/home/user"}, Env.Var{"SSH_AUTH_SOCK", "x"}, Env.Var{"XAUTHORITY", "x"}, Env.Var{"SSH_ASKPASS", "x"}, Env.Var{"KEYTIMEOUT", "x"}, Env.Var{"AWS_PROFILE", "x"}, Env.Var{"AWS_REGION", "x"}, Env.Var{"COLORTERM", "x"}], [Env.Var{"GITHUB_TOKEN", "x"}, Env.Var{"TOKENIZERS_PARALLELISM", "x"}, Env.Var{"MY_APIKEY", "x"}, Env.Var{"client_secret", "x"}, Env.Var{"PGPASSWORD", "x"}, Env.Var{"DB_PASSWD", "x"}, Env.Var{"GPG_PASSPHRASE", "x"}, Env.Var{"TLS_PRIVATE_KEY", "x"}, Env.Var{"S3_ACCESS_KEY", "x"}, Env.Var{"PATH", "x"}, Env.Var{"HOME", "/home/user"}, Env.Var{"SSH_AUTH_SOCK", "x"}, Env.Var{"XAUTHORITY", "x"}, Env.Var{"SSH_ASKPASS", "x"}, Env.Var{"KEYTIMEOUT", "x"}, Env.Var{"AWS_PROFILE", "x"}, Env.Var{"AWS_REGION", "x"}, Env.Var{"COLORTERM", "x"}]] : List<&2, List<&2, Env.Var>>}

def env_rust_registry() -> List<&2, String>:
  ["OPENAI_API_KEY", "AWS_SESSION_TOKEN", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS"]

def env_rust_names() -> List<&2, String>:
  ["OPENAI_API_KEY", "openai_api_key", "Aws_Session_Token", "GOOGLE_API_KEY", "GOOGLE_APPLICATION_CREDENTIALS", "GITHUB_TOKEN", "TOKENIZERS_PARALLELISM", "MY_APIKEY", "client_secret", "PGPASSWORD", "DB_PASSWD", "GPG_PASSPHRASE", "TLS_PRIVATE_KEY", "S3_ACCESS_KEY", "PATH", "HOME", "SSH_AUTH_SOCK", "XAUTHORITY", "SSH_ASKPASS", "KEYTIMEOUT", "AWS_PROFILE", "AWS_REGION", "COLORTERM"]

def env_rust_base() -> List<&2, Env.Var>:
  [Env.Var{"OPENAI_API_KEY", "x"}, Env.Var{"openai_api_key", "x"}, Env.Var{"Aws_Session_Token", "x"}, Env.Var{"GOOGLE_API_KEY", "x"}, Env.Var{"GOOGLE_APPLICATION_CREDENTIALS", "x"}, Env.Var{"GITHUB_TOKEN", "x"}, Env.Var{"TOKENIZERS_PARALLELISM", "x"}, Env.Var{"MY_APIKEY", "x"}, Env.Var{"client_secret", "x"}, Env.Var{"PGPASSWORD", "x"}, Env.Var{"DB_PASSWD", "x"}, Env.Var{"GPG_PASSPHRASE", "x"}, Env.Var{"TLS_PRIVATE_KEY", "x"}, Env.Var{"S3_ACCESS_KEY", "x"}, Env.Var{"PATH", "x"}, Env.Var{"HOME", "/home/user"}, Env.Var{"SSH_AUTH_SOCK", "x"}, Env.Var{"XAUTHORITY", "x"}, Env.Var{"SSH_ASKPASS", "x"}, Env.Var{"KEYTIMEOUT", "x"}, Env.Var{"AWS_PROFILE", "x"}, Env.Var{"AWS_REGION", "x"}, Env.Var{"COLORTERM", "x"}]

def env_secrets() -> List<&2, String>:
  ["API_KEY", "APIKEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "PRIVATE_KEY", "ACCESS_KEY"]

def env_case_eq(n: String, r: String) -> Type:
  match n r:
    case SNil{} SNil{}:
      Unit
    case SNil{} SCon{y, u}:
      Empty
    case SCon{x, t} SNil{}:
      Empty
    case SCon{x, t} SCon{y, u}:
      ({Char.to_upper(x) == y : Char} & env_case_eq(t, u))

law env_listed_name:
  for xs: List<&2, String>
  for +n: String
  for ys: List<&2, String>
  {Env.listed(List.append(&2, String, xs, n <> ys), n) == True{} : Bool}

law env_listed_only:
  for +ns: List<&2, String>
  for +n: String
  for h: {Env.listed(ns, n) == True{} : Bool}
  exs xs: List<&2, String>
  exs ys: List<&2, String>
  {ns == List.append(&2, String, xs, n <> ys) : List<&2, String>}

law env_registered_name:
  for xs: List<&2, String>
  for +r: String
  for ys: List<&2, String>
  for +n: String
  for h: env_case_eq(n, r)
  {Env.registered(List.append(&2, String, xs, r <> ys), n) == True{} : Bool}

law env_registered_only:
  for +reg: List<&2, String>
  for +n: String
  for h: {Env.registered(reg, n) == True{} : Bool}
  exs xs: List<&2, String>
  exs r: String
  exs ys: List<&2, String>
  ({reg == List.append(&2, String, xs, r <> ys) : List<&2, String>} & env_case_eq(n, r))

law env_cred_registered:
  for +reg: List<&2, String>
  for +n: String
  for h: {Env.registered(reg, n) == True{} : Bool}
  {Env.cred(reg, n) == True{} : Bool}

law env_cred_secret:
  for +reg: List<&2, String>
  for +n: String
  for +i: Nat
  for +p: String
  for +a: String
  for +c: String
  for hp: {List.get(&2, String, env_secrets(), i) == Some{p} : Maybe<&2, String>}
  for hn: env_case_eq(n, String.append(a, String.append(p, c)))
  {Env.cred(reg, n) == True{} : Bool}

law env_cred_only:
  for +reg: List<&2, String>
  for +n: String
  for hc: {Env.cred(reg, n) == True{} : Bool}
  for hr: {Env.registered(reg, n) == False{} : Bool}
  exs i: Nat
  exs p: String
  exs a: String
  exs c: String
  ({List.get(&2, String, env_secrets(), i) == Some{p} : Maybe<&2, String>} & env_case_eq(n, String.append(a, String.append(p, c))))

def env_pick.put(b: Bool, x: Env.Var, r: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match b:
    case True{}:
      x <> r
    case False{}:
      r

def env_pick(m: List<&2, Bool>, xs: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match m xs:
    case Nil{} _:
      Nil{}
    case b <> ms Nil{}:
      Nil{}
    case b <> ms x <> t:
      env_pick.put(b, x, env_pick(ms, t))

law env_child_keeps_order:
  for +reg: List<&2, String>
  for +keep: List<&2, String>
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  exs m: List<&2, Bool>
  {env_pick(m, Env.merge(base, over)) == Env.child(reg, keep, base, over) : List<&2, Env.Var>}

def env_str_fits(+s: String) -> Bool:
  LawsBase.wire_fits(String.length(s))

def env_strs_fit(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(env_str_fits(x), env_strs_fit(t))

def env_var_fits(v: Env.Var) -> Bool:
  match v:
    case Env.Var{+n, +x}:
      Bool.and(env_str_fits(n), env_str_fits(x))

def env_vars_fit(xs: List<&2, Env.Var>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, t}:
      Bool.and(env_var_fits(x), env_vars_fit(t))

def env_req_fits(q: FEnv.Req) -> Bool:
  match q:
    case FEnv.Req{+r, +k, +b, +o}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, String, r)), env_strs_fit(r)), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, String, k)), env_strs_fit(k)), Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Env.Var, b)), env_vars_fit(b)), Bool.and(LawsBase.wire_fits(List.length(&2, Env.Var, o)), env_vars_fit(o)))))

law env_ffi_round_trip:
  for +q: FEnv.Req
  for +rest: String
  for h: {env_req_fits(q) == True{} : Bool}
  {FEnv.get_req(FEnv.put_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FEnv.Req>}

law env_ffi_is_child:
  for +r: List<&2, String>
  for +k: List<&2, String>
  for +b: List<&2, Env.Var>
  for +o: List<&2, Env.Var>
  for h: {env_req_fits(FEnv.Req{r, k, b, o}) == True{} : Bool}
  {FEnv.ffi(FEnv.put_req(FEnv.Req{r, k, b, o}, "")) == Wr.put_list(~Env.Var, ~FEnv.put_var, Env.child(r, k, b, o), "") : String}

law env_ffi_left_over:
  for +s: String
  for +q: FEnv.Req
  for +r: String
  for h: {FEnv.get_req(s) == Wr.Got{q, r} : Wr.Dec<FEnv.Req>}
  for e: {String.is_empty(r) == False{} : Bool}
  {FEnv.ffi(s) == Wr.err("child_env: input left over") : String}

law env_req_fits_example:
  {env_req_fits(FEnv.Req{["OPENAI_API_KEY"], ["GITHUB_TOKEN"], [Env.Var{"PATH", "0"}], [Env.Var{"HOME", "1"}]}) == True{} : Bool}

def env_spell_var(v: Env.Var, rest: String) -> String:
  match v:
    case Env.Var{n, x}:
      Wr.put_str(n, Wr.put_str(x, rest))

def env_spell_vars.items(xs: List<&2, Env.Var>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Con{x, t}:
      env_spell_var(x, env_spell_vars.items(t, rest))

def env_spell_vars(+xs: List<&2, Env.Var>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Env.Var, xs), env_spell_vars.items(xs, rest))

def env_spell_req(q: FEnv.Req, rest: String) -> String:
  match q:
    case FEnv.Req{r, k, b, o}:
      LawsBase.wire_spell_strs(r, LawsBase.wire_spell_strs(k, env_spell_vars(b, env_spell_vars(o, rest))))

def env_spell_answer(q: FEnv.Req) -> String:
  match q:
    case FEnv.Req{r, k, b, o}:
      env_spell_vars(Env.child(r, k, b, o), "")

law env_ffi_answers_spelled:
  for +q: FEnv.Req
  for fits: {env_req_fits(q) == True{} : Bool}
  {FEnv.ffi(env_spell_req(q, "")) == env_spell_answer(q) : String}

law env_ffi_left_over_spelled:
  for +q: FEnv.Req
  for fits: {env_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FEnv.ffi(env_spell_req(q, SCon{c, t})) == Wr.err("child_env: input left over") : String}

law env_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FEnv.ffi(s)) == False{} : Bool}
  exs q: FEnv.Req
  {(s, (env_req_fits(q), FEnv.ffi(s))) == (env_spell_req(q, ""), (True{}, env_spell_answer(q))) : String & (Bool & String)}

law env_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FEnv.ffi(s), Wr.err("child_env: malformed request")) == False{} : Bool}
  exs q: FEnv.Req
  exs rest: String
  {(s, env_req_fits(q)) == (env_spell_req(q, rest), True{}) : String & Bool}

law env_ffi_tags_example:
  {[FEnv.ffi("1,1,X0,2,1,X1,01,P1,11,1,P1,2"), FEnv.ffi("0,0,0,0,"), FEnv.ffi("2,1,X"), FEnv.ffi("1,2,X"), FEnv.ffi("0,0,0,"), FEnv.ffi("0,0,0,0,x")] == ["1,1,P1,2", "0,", Wr.err("child_env: malformed request"), Wr.err("child_env: malformed request"), Wr.err("child_env: malformed request"), Wr.err("child_env: input left over")] : List<&2, String>}

def ce_has(ns: List<&2, String>, +u: String) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case r <> t:
      Bool.or(String.eq(r, u), ce_has(t, u))

def ce_hits(ps: List<&2, String>, +u: String) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> t:
      Bool.or(String.contains(u, p), ce_hits(t, u))

def ce_pats() -> List<&2, String>:
  ["API_KEY", "APIKEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "CREDENTIAL", "PRIVATE_KEY", "ACCESS_KEY"]

def ce_up(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{c, t}:
      SCon{Char.to_upper(c), ce_up(t)}

def ce_cred(+reg: List<&2, String>, n: String) -> Bool:
  +u = ce_up(n)
  Bool.or(ce_has(reg, u), ce_hits(ce_pats(), u))

def ce_in(+x: Env.Var, xs: List<&2, Env.Var>) -> Type:
  match xs:
    case Nil{}:
      Empty
    case +w <> t:
      Or({x == w : Env.Var}, ce_in(x, t))

def ce_hidden.pick(hit: Bool, v: Env.Var, r: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match hit:
    case True{}:
      r
    case False{}:
      v <> r

def ce_named(+n: String, xs: List<&2, Env.Var>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case Env.Var{m, x} <> t:
      Bool.or(String.eq(m, n), ce_named(n, t))

def ce_hidden(base: List<&2, Env.Var>, +over: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match base:
    case Nil{}:
      Nil{}
    case Env.Var{+m, +x} <> t:
      ce_hidden.pick(ce_named(m, over), Env.Var{m, x}, ce_hidden(t, over))

def ce_merge(base: List<&2, Env.Var>, +over: List<&2, Env.Var>) -> List<&2, Env.Var>:
  List.append(&2, Env.Var, over, ce_hidden(base, over))

def ce_provider(reg: List<&2, String>, n: String) -> Bool:
  ce_has(reg, ce_up(n))

law env_terms_exact:
  for +reg: List<&2, String>
  for +ns: List<&2, String>
  for +n: String
  for +base: List<&2, Env.Var>
  for +over: List<&2, Env.Var>
  for +v: Env.Var
  {Env.cred(reg, n) == ce_cred(reg, n) : Bool} & {Env.registered(reg, n) == ce_provider(reg, n) : Bool} & {Env.listed(ns, n) == ce_has(ns, n) : Bool} & {Env.merge(base, over) == ce_merge(base, over) : List<&2, Env.Var>} & {Env.In(v, over) == ce_in(v, over) : Type}

def ce_keep.pick(ok: Bool, v: Env.Var, r: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match ok:
    case True{}:
      v <> r
    case False{}:
      r

def ce_passes(+reg: List<&2, String>, keep: List<&2, String>, +n: String) -> Bool:
  Bool.or(Bool.not(ce_cred(reg, n)), Bool.and(Bool.not(ce_provider(reg, n)), ce_has(keep, n)))

def ce_keep(+reg: List<&2, String>, +keep: List<&2, String>, xs: List<&2, Env.Var>) -> List<&2, Env.Var>:
  match xs:
    case Nil{}:
      Nil{}
    case Env.Var{+m, +x} <> t:
      ce_keep.pick(ce_passes(reg, keep, m), Env.Var{m, x}, ce_keep(reg, keep, t))

def ce_child(+reg: List<&2, String>, +keep: List<&2, String>, base: List<&2, Env.Var>, over: List<&2, Env.Var>) -> List<&2, Env.Var>:
  ce_keep(reg, keep, ce_merge(base, over))

def ce_spell_var(v: Env.Var, rest: String) -> String:
  match v:
    case Env.Var{n, x}:
      Wr.put_str(n, Wr.put_str(x, rest))

def ce_reply(q: FEnv.Req) -> String:
  match q:
    case FEnv.Req{r, k, b, o}:
      Wr.put_list(~Env.Var, ~ce_spell_var, ce_child(r, k, b, o), "")

def ce_entry.end(done: Bool, q: FEnv.Req) -> String:
  match done:
    case True{}:
      ce_reply(q)
    case False{}:
      Wr.err("child_env: input left over")

def ce_entry.go(d: Wr.Dec<FEnv.Req>) -> String:
  match d:
    case Wr.Got{q, s}:
      ce_entry.end(Wr.end(s), q)
    case Wr.Bad{}:
      Wr.err("child_env: malformed request")

def ce_read_req.over(r: List<&2, String>, k: List<&2, String>, b: List<&2, Env.Var>, d: Wr.Dec<List<&2, Env.Var>>) -> Wr.Dec<FEnv.Req>:
  match d:
    case Wr.Got{o, s}:
      Wr.Got{FEnv.Req{r, k, b, o}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_var.value(n: String, d: Wr.Dec<String>) -> Wr.Dec<Env.Var>:
  match d:
    case Wr.Got{x, s}:
      Wr.Got{Env.Var{n, x}, s}
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_var.name(d: Wr.Dec<String>) -> Wr.Dec<Env.Var>:
  match d:
    case Wr.Got{n, s}:
      ce_read_var.value(n, Wr.get_str(s))
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_var(s: String) -> Wr.Dec<Env.Var>:
  ce_read_var.name(Wr.get_str(s))

def ce_read_req.base(r: List<&2, String>, k: List<&2, String>, d: Wr.Dec<List<&2, Env.Var>>) -> Wr.Dec<FEnv.Req>:
  match d:
    case Wr.Got{b, s}:
      ce_read_req.over(r, k, b, Wr.get_list(~Env.Var, ~ce_read_var, s))
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_req.keep(r: List<&2, String>, d: Wr.Dec<List<&2, String>>) -> Wr.Dec<FEnv.Req>:
  match d:
    case Wr.Got{k, s}:
      ce_read_req.base(r, k, Wr.get_list(~Env.Var, ~ce_read_var, s))
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_req.reg(d: Wr.Dec<List<&2, String>>) -> Wr.Dec<FEnv.Req>:
  match d:
    case Wr.Got{r, s}:
      ce_read_req.keep(r, Wr.get_list(~String, ~Wr.get_str, s))
    case Wr.Bad{}:
      Wr.Bad{}

def ce_read_req(s: String) -> Wr.Dec<FEnv.Req>:
  ce_read_req.reg(Wr.get_list(~String, ~Wr.get_str, s))

def ce_entry(s: String) -> String:
  ce_entry.go(ce_read_req(s))

def ce_spell_req(q: FEnv.Req, rest: String) -> String:
  match q:
    case FEnv.Req{r, k, b, o}:
      Wr.put_list(~String, ~Wr.put_str, r, Wr.put_list(~String, ~Wr.put_str, k, Wr.put_list(~Env.Var, ~ce_spell_var, b, Wr.put_list(~Env.Var, ~ce_spell_var, o, rest))))
