import Base
import ../bend/aws_text.bend as A
import ../bend/ffi_aws_text.bend as FA
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./phrase.bend as Phrase
import ./model_name.bend as ModelName

def sp_code(x: Char) -> U32:
  Char.to_u32(x)

def sp_words0(w: String) -> Bool:
  match w:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Phrase.sp_word(x), sp_words0(t))

def sp_words(w: String) -> Bool:
  match w:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(Phrase.sp_word(x), sp_words0(t))

def sp_digs(n: String) -> Bool:
  match n:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(ModelName.sp_digit(x), ModelName.sp_digits(t))

def sp_aws_prefix(k: Nat) -> String:
  match k:
    case 0n:
      "us"
    case 1n:
      "eu"
    case 2n:
      "ap"
    case 3n:
      "sa"
    case 4n:
      "ca"
    case 5n:
      "me"
    case 6n:
      "af"
    case 7n:
      "il"
    case 8n:
      "mx"
    case 9n:
      "cn"
    case 10n:
      "eusc-de"
    case 11n:
      "us-iso"
    case 12n:
      "us-isob"
    case 13n:
      "eu-isoe"
    case 14n:
      "us-isof"
    case 15n:
      "us-gov"
    case 16n+j:
      ""

def sp_aws_part(k: Nat) -> Nat:
  match k:
    case 0n:
      0n
    case 1n:
      0n
    case 2n:
      0n
    case 3n:
      0n
    case 4n:
      0n
    case 5n:
      0n
    case 6n:
      0n
    case 7n:
      0n
    case 8n:
      0n
    case 9n:
      1n
    case 10n:
      2n
    case 11n:
      3n
    case 12n:
      4n
    case 13n:
      5n
    case 14n:
      6n
    case 15n:
      7n
    case 16n+j:
      0n

def sp_wd(+x: Char) -> Bool:
  Bool.or(Phrase.sp_word(x), U32.is_eq(sp_code(x), 45))

def sp_wds0(m: String) -> Bool:
  match m:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_wd(x), sp_wds0(t))

def sp_wds(m: String) -> Bool:
  match m:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(sp_wd(x), sp_wds0(t))

def sp_rid_tail(k: Bool) -> String:
  match k:
    case True{}:
      "-request-id"
    case False{}:
      "-requestid"

def sp_rid_at(names: List<&2, String>, k: Nat) -> Bool:
  match names:
    case Nil{}:
      False{}
    case n <> t:
      match k:
        case 0n:
          A.is_rid(n)
        case 1n+j:
          sp_rid_at(t, j)

def sp_cat(cs: List<&2, String>) -> String:
  match cs:
    case Nil{}:
      SNil{}
    case c <> more:
      String.append(c, sp_cat(more))

def sp_unit.at(wide: Bool) -> Nat:
  match wide:
    case True{}:
      2n
    case False{}:
      1n

def sp_unit(x: Char) -> Nat:
  sp_unit.at(U32.is_lt(65535, sp_code(x)))

def sp_units(t: String) -> Nat:
  match t:
    case SNil{}:
      0n
    case SCon{x, rest}:
      Nat.add(sp_unit(x), sp_units(rest))

def sp_mult4(n: Nat) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n:
      False{}
    case 2n:
      False{}
    case 3n:
      False{}
    case 4n+k:
      sp_mult4(k)

def sp_b64c(x: Char) -> Bool:
  +v = sp_code(x)
  Bool.or(Bool.and(U32.is_le(65, v), U32.is_le(v, 90)), Bool.or(Bool.and(U32.is_le(97, v), U32.is_le(v, 122)), Bool.or(Bool.and(U32.is_le(48, v), U32.is_le(v, 57)), Bool.or(U32.is_eq(v, 43), U32.is_eq(v, 47)))))

def sp_eqc(x: Char) -> Bool:
  U32.is_eq(sp_code(x), 61)

def sp_all_b64(b: String) -> Bool:
  match b:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_b64c(x), sp_all_b64(t))

def sp_pad(e: String) -> Bool:
  match e:
    case SNil{}:
      True{}
    case SCon{+x, t}:
      match t:
        case SNil{}:
          sp_eqc(x)
        case SCon{y, u}:
          Bool.and(Bool.and(sp_eqc(x), sp_eqc(y)), String.is_empty(u))

def sp_valid(t: String) -> Bool:
  match t:
    case SNil{}:
      True{}
    case SCon{+x, +rest}:
      Bool.or(Bool.and(sp_b64c(x), sp_valid(rest)), Bool.and(Bool.not(sp_b64c(x)), sp_pad(SCon{x, rest})))

def sp_b64_fin(m: Bool, v: Bool) -> Nat:
  match m:
    case True{}:
      match v:
        case True{}:
          0n
        case False{}:
          2n
    case False{}:
      1n

def sp_base64(+t: String) -> Nat:
  sp_b64_fin(sp_mult4(sp_units(t)), sp_valid(t))

def sp_lc(x: Char) -> Bool:
  +v = sp_code(x)
  Bool.or(Bool.and(U32.is_le(97, v), U32.is_le(v, 122)), Bool.or(Bool.and(U32.is_le(48, v), U32.is_le(v, 57)), U32.is_eq(v, 45)))

def sp_lcs0(r: String) -> Bool:
  match r:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(sp_lc(x), sp_lcs0(t))

def sp_lcs(r: String) -> Bool:
  match r:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.and(sp_lc(x), sp_lcs0(t))

def sp_fips(f: Bool) -> String:
  match f:
    case True{}:
      "-fips"
    case False{}:
      ""

def sp_cn(c: Bool) -> String:
  match c:
    case True{}:
      ".cn"
    case False{}:
      ""

def sp_host(f: Bool, r: String, c: Bool) -> String:
  String.append("bedrock-runtime", String.append(sp_fips(f), String.append(".", String.append(r, String.append(".amazonaws.com", sp_cn(c))))))

def sp_acct(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      "aws"
    case Some{x}:
      String.append("aws-", x)

def sp_acct_ok(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{x}:
      sp_lcs(x)

def sp_arn(a: Maybe<&2, String>, r: String, rest: String) -> String:
  String.append("arn:", String.append(sp_acct(a), String.append(":bedrock:", String.append(r, String.append(":", rest)))))

def sp_cut(k: Nat) -> String:
  match k:
    case 0n:
      "fips-dkr-"
    case 1n:
      "fips-prod-"
    case 2n:
      "fips-"
    case 3n+j:
      "-fips"

def sp_cut_ok(k: Nat, +r: String) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n:
      True{}
    case 2n:
      Bool.and(Bool.not(ModelName.sp_pre("dkr-", r)), Bool.not(ModelName.sp_pre("prod-", r)))
    case 3n+j:
      True{}

def sp_begins(+u: String) -> Bool:
  Bool.or(ModelName.sp_pre("fips-", u), ModelName.sp_pre("-fips", u))

def sp_clear(a: String, +t: String) -> Bool:
  match a:
    case SNil{}:
      True{}
    case SCon{x, +rest}:
      Bool.and(Bool.not(sp_begins(SCon{x, String.append(rest, t)})), sp_clear(rest, t))

def sp_w_req(q: FA.Req, rest: String) -> String:
  match q:
    case FA.QPart{r}:
      Wr.put_nat(0n, Wr.put_str(r, rest))
    case FA.QRid{ns}:
      Wr.put_nat(1n, LawsBase.wire_spell_strs(ns, rest))
    case FA.QB64{cs}:
      Wr.put_nat(2n, LawsBase.wire_spell_strs(cs, rest))
    case FA.QHost{h}:
      Wr.put_nat(3n, Wr.put_str(h, rest))
    case FA.QArn{i}:
      Wr.put_nat(4n, Wr.put_str(i, rest))
    case FA.QFips{r}:
      Wr.put_nat(5n, Wr.put_str(r, rest))

def sp_w_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{n}:
      Wr.put_nat(1n, Wr.put_nat(n, ""))

def sp_w_mstr(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, ""))

def sp_w_reply(q: FA.Req) -> String:
  match q:
    case FA.QPart{r}:
      sp_w_mnat(A.partition(r))
    case FA.QRid{ns}:
      sp_w_mnat(A.request_id(ns))
    case FA.QB64{cs}:
      Wr.put_nat(A.base64(cs), "")
    case FA.QHost{h}:
      sp_w_mstr(A.endpoint(h))
    case FA.QArn{i}:
      sp_w_mstr(A.arn(i))
    case FA.QFips{r}:
      Wr.put_str(A.without_fips(r), "")

def sp_fit_req(q: FA.Req) -> Bool:
  match q:
    case FA.QPart{r}:
      LawsBase.wire_fits(String.length(r))
    case FA.QRid{ns}:
      LawsBase.wire_strs_fit(ns)
    case FA.QB64{cs}:
      LawsBase.wire_strs_fit(cs)
    case FA.QHost{h}:
      LawsBase.wire_fits(String.length(h))
    case FA.QArn{i}:
      LawsBase.wire_fits(String.length(i))
    case FA.QFips{r}:
      LawsBase.wire_fits(String.length(r))

law aws_partition_found:
  for +r: String
  for +i: Nat
  for h: {A.partition(r) == Some{i} : Maybe<&2, Nat>}
  exs k: Nat
  {Nat.is_lt(k, 16n) == True{} : Bool} & ({A.shape(sp_aws_prefix(k), r) == True{} : Bool} & {sp_aws_part(k) == i : Nat})

law aws_partition_least:
  for +r: String
  for +k: Nat
  for hk: {Nat.is_lt(k, 16n) == True{} : Bool}
  for hs: {A.shape(sp_aws_prefix(k), r) == True{} : Bool}
  exs i: Nat
  {A.partition(r) == Some{i} : Maybe<&2, Nat>} & {Nat.is_le(i, sp_aws_part(k)) == True{} : Bool}

law aws_shape_complete:
  for +p: String
  for +w: String
  for +n: String
  for hw: {sp_words(w) == True{} : Bool}
  for hn: {sp_digs(n) == True{} : Bool}
  {A.shape(p, String.append(p, String.append("-", String.append(w, String.append("-", n))))) == True{} : Bool}

law aws_shape_sound:
  for +p: String
  for +r: String
  for h: {A.shape(p, r) == True{} : Bool}
  exs w: String
  exs n: String
  {r == String.append(p, String.append("-", String.append(w, String.append("-", n)))) : String} & ({sp_words(w) == True{} : Bool} & {sp_digs(n) == True{} : Bool})

law aws_request_id_found:
  for +names: List<&2, String>
  for +i: Nat
  for h: {A.request_id(names) == Some{i} : Maybe<&2, Nat>}
  {sp_rid_at(names, i) == True{} : Bool}

law aws_request_id_least:
  for +names: List<&2, String>
  for +k: Nat
  for h: {sp_rid_at(names, k) == True{} : Bool}
  exs i: Nat
  {A.request_id(names) == Some{i} : Maybe<&2, Nat>} & {Nat.is_le(i, k) == True{} : Bool}

law aws_rid_complete:
  for +m: String
  for +k: Bool
  for h: {sp_wds(m) == True{} : Bool}
  {A.is_rid(String.append("x-", String.append(m, sp_rid_tail(k)))) == True{} : Bool}

law aws_rid_sound:
  for +name: String
  for h: {A.is_rid(name) == True{} : Bool}
  exs m: String
  exs k: Bool
  {name == String.append("x-", String.append(m, sp_rid_tail(k))) : String} & {sp_wds(m) == True{} : Bool}

law aws_base64_decides:
  for +cs: List<&2, String>
  {A.base64(cs) == sp_base64(sp_cat(cs)) : Nat}

law aws_base64_valid_complete:
  for +cs: List<&2, String>
  for +b: String
  for +e: String
  for hc: {sp_cat(cs) == String.append(b, e) : String}
  for hb: {sp_all_b64(b) == True{} : Bool}
  for he: {sp_pad(e) == True{} : Bool}
  for hm: {sp_mult4(sp_units(String.append(b, e))) == True{} : Bool}
  {A.base64(cs) == 0n : Nat}

law aws_base64_valid_sound:
  for +cs: List<&2, String>
  for h: {A.base64(cs) == 0n : Nat}
  exs b: String
  exs e: String
  {sp_cat(cs) == String.append(b, e) : String} & ({sp_all_b64(b) == True{} : Bool} & ({sp_pad(e) == True{} : Bool} & {sp_mult4(sp_units(sp_cat(cs))) == True{} : Bool}))

law aws_endpoint_complete:
  for +f: Bool
  for +r: String
  for +c: Bool
  for h: {sp_lcs(r) == True{} : Bool}
  {A.endpoint(sp_host(f, r, c)) == Some{r} : Maybe<&2, String>}

law aws_endpoint_sound:
  for +host: String
  for +r: String
  for h: {A.endpoint(host) == Some{r} : Maybe<&2, String>}
  exs f: Bool
  exs c: Bool
  {host == sp_host(f, r, c) : String} & {sp_lcs(r) == True{} : Bool}

law aws_arn_complete:
  for +a: Maybe<&2, String>
  for +r: String
  for +rest: String
  for ha: {sp_acct_ok(a) == True{} : Bool}
  for hr: {sp_lcs(r) == True{} : Bool}
  {A.arn(sp_arn(a, r, rest)) == Some{r} : Maybe<&2, String>}

law aws_arn_sound:
  for +id: String
  for +r: String
  for h: {A.arn(id) == Some{r} : Maybe<&2, String>}
  exs a: Maybe<&2, String>
  exs rest: String
  {id == sp_arn(a, r, rest) : String} & ({sp_acct_ok(a) == True{} : Bool} & {sp_lcs(r) == True{} : Bool})

law aws_fips_first:
  for +a: String
  for +k: Nat
  for +r: String
  for ha: {sp_clear(a, String.append(sp_cut(k), r)) == True{} : Bool}
  for hk: {sp_cut_ok(k, r) == True{} : Bool}
  {A.without_fips(String.append(a, String.append(sp_cut(k), r))) == String.append(a, r) : String}

law aws_fips_none:
  for +s: String
  for h: {sp_clear(s, "") == True{} : Bool}
  {A.without_fips(s) == s : String}

law aws_text_example:
  {([A.partition("us-east-1"), A.partition("us-gov-west-1"), A.partition("eusc-de-east-1"), A.partition("us-east"), A.request_id(["x-request-id", "x-amzn-requestid"])], ([A.base64(["QUJD"]), A.base64(["QUJ"]), A.base64(["Q=Q="]), A.base64([]), A.base64(["QU", "J="]), A.base64([SCon{Chr{128512}, "QQ"}])], ([A.endpoint("bedrock-runtime-fips.us-east-1.amazonaws.com"), A.endpoint("bedrock.us-east-1.amazonaws.com"), A.arn("arn:aws-cn:bedrock:cn-north-1:1"), A.arn("arn:aws:bedrock:us-east-1")], [A.without_fips("fips-dkr-us-east-1"), A.without_fips("us-east-1-fips"), A.without_fips("fips-us-fips"), A.without_fips("us-west-2")]))) == ([Some{0n}, Some{7n}, Some{2n}, None{}, Some{1n}], ([0n, 1n, 2n, 0n, 0n, 2n], ([Some{"us-east-1"}, None{}, Some{"cn-north-1"}, None{}], ["us-east-1", "us-east-1", "us-fips", "us-west-2"]))) : List<&2, Maybe<&2, Nat>> & (List<&2, Nat> & (List<&2, Maybe<&2, String>> & List<&2, String>))}

law aws_text_entry_decides:
  for +q: FA.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FA.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law aws_text_entry_left_over:
  for +q: FA.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FA.ffi(sp_w_req(q, rest)) == Wr.err("aws_text: malformed request") : String}

law aws_text_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FA.ffi(s)) == False{} : Bool}
  exs q: FA.Req
  {(s, (sp_fit_req(q), FA.ffi(s))) == (sp_w_req(q, ""), (True{}, sp_w_reply(q))) : String & (Bool & String)}

law aws_text_entry_unknown_request:
  for +n: Nat
  for +rest: String
  {FA.ffi(Wr.put_nat(6n+n, rest)) == Wr.err("aws_text: malformed request") : String}

law aws_text_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FA.ffi(s), Wr.err("aws_text: malformed request")) == False{} : Bool}
  exs q: FA.Req
  exs rest: String
  {(s, sp_fit_req(q)) == (sp_w_req(q, rest), True{}) : String & Bool}

law aws_text_entry_example:
  {[FA.ffi("0,9,us-east-1"), FA.ffi("1,2,1,a16,x-amzn-requestid"), FA.ffi("2,1,4,QUJ="), FA.ffi("3,1,x"), FA.ffi("5,7,fips-us"), FA.ffi("6,"), FA.ffi("0,1,ab")] == ["1,0,", "1,1,", "0,", "0,", "2,us", Wr.err("aws_text: malformed request"), Wr.err("aws_text: malformed request")] : List<&2, String>}

law aws_text_entry_premises_witness:
  {(sp_fit_req(FA.QPart{"x"}), FA.ffi("")) == (True{}, Wr.err("aws_text: malformed request")) : Bool & String}
