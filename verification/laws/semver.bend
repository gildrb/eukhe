import Base
import ../bend/ffi_semver.bend as FSv
import ../bend/replace.bend as Rp
import ../bend/wire.bend as Wr
import ../bend/semver.bend as Sv
import ./base.bend as LawsBase

law semver_roundtrip:
  for v: Sv.Ver
  {Sv.Ver.parse(Sv.Ver.show(v)) == Some{v} : Maybe<&2, Sv.Ver>}

law semver_le_refl:
  for v: Sv.Ver
  {Sv.Ver.le(v, v) == True{} : Bool}

law semver_le_antisym:
  for u: Sv.Ver
  for v: Sv.Ver
  for uv: {Sv.Ver.le(u, v) == True{} : Bool}
  for vu: {Sv.Ver.le(v, u) == True{} : Bool}
  {u == v : Sv.Ver}

law semver_le_trans:
  for u: Sv.Ver
  for v: Sv.Ver
  for w: Sv.Ver
  for uv: {Sv.Ver.le(u, v) == True{} : Bool}
  for vw: {Sv.Ver.le(v, w) == True{} : Bool}
  {Sv.Ver.le(u, w) == True{} : Bool}

law semver_le_total:
  for u: Sv.Ver
  for v: Sv.Ver
  {Bool.or(Sv.Ver.le(u, v), Sv.Ver.le(v, u)) == True{} : Bool}

law semver_le_exact:
  for +a1: Nat
  for +b1: Nat
  for +c1: Nat
  for +a2: Nat
  for +b2: Nat
  for +c2: Nat
  {Sv.Ver.le(Sv.Ver{a1, b1, c1}, Sv.Ver{a2, b2, c2}) == Bool.or(Nat.is_lt(a1, a2), Bool.and(Nat.is_eq(a1, a2), Bool.or(Nat.is_lt(b1, b2), Bool.and(Nat.is_eq(b1, b2), Nat.is_le(c1, c2))))) : Bool}

law semver_next_newer:
  for s: Sv.Ver
  for +xs: List<&2, String>
  for +t: String
  for +ys: List<&2, String>
  for v: Sv.Ver
  for parsed: {Sv.Tag.ver(t) == Some{v} : Maybe<&2, Sv.Ver>}
  for ins: {Sv.Ver.in_series(s, v) == True{} : Bool}
  {Sv.Ver.lt(v, Sv.Rel.next(s, List.append(&2, String, xs, t <> ys))) == True{} : Bool}

law semver_next_not_tagged:
  for +s: Sv.Ver
  for +xs: List<&2, String>
  for +t: String
  for +ys: List<&2, String>
  for +v: Sv.Ver
  for parsed: {Sv.Tag.ver(t) == Some{v} : Maybe<&2, Sv.Ver>}
  {v != Sv.Rel.next(s, List.append(&2, String, xs, t <> ys)) : Sv.Ver}

law semver_next_tag_new:
  for +s: Sv.Ver
  for +xs: List<&2, String>
  for +t: String
  for +ys: List<&2, String>
  {Sv.Tag.of(Sv.Rel.next(s, List.append(&2, String, xs, t <> ys))) != t : String}

law semver_fresh_series:
  for +a: Nat
  for +b: Nat
  for +c: Nat
  for +tags: List<&2, String>
  for none: {Sv.Rel.none(Sv.Ver{a, b, c}, tags) == True{} : Bool}
  {Sv.Rel.next(Sv.Ver{a, b, c}, tags) == Sv.Ver{a, b, 0n} : Sv.Ver}

law semver_other_series:
  for s: Sv.Ver
  for +xs: List<&2, String>
  for +t: String
  for +ys: List<&2, String>
  for other: {Sv.Rel.ofs(s, t) == False{} : Bool}
  {Sv.Rel.next(s, List.append(&2, String, xs, t <> ys)) == Sv.Rel.next(s, List.append(&2, String, xs, ys)) : Sv.Ver}

law semver_tag_roundtrip:
  for v: Sv.Ver
  {Sv.Tag.ver(Sv.Tag.of(v)) == Some{v} : Maybe<&2, Sv.Ver>}

law semver_release_newest:
  for c: String
  for +xs: List<&2, String>
  for +t: String
  for +ys: List<&2, String>
  for r: Sv.Ver
  for rel: {Sv.Rel.release(c, List.append(&2, String, xs, t <> ys)) == Some{r} : Maybe<&2, Sv.Ver>}
  for +v: Sv.Ver
  for parsed: {Sv.Tag.ver(t) == Some{v} : Maybe<&2, Sv.Ver>}
  {Sv.Ver.lt(v, r) == True{} : Bool}

law semver_release_progress:
  for c: String
  for +a: Nat
  for +b: Nat
  for +tags: List<&2, String>
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 0n}} : Maybe<&2, Sv.Ver>}
  for only: {Sv.Rel.only(Sv.Ver{a, b, 0n}, tags) == True{} : Bool}
  {Sv.Rel.release(c, tags) == Some{Sv.Rel.next(Sv.Ver{a, b, 0n}, tags)} : Maybe<&2, Sv.Ver>}

law semver_release_refuses_patch_workspace:
  for c: String
  for +a: Nat
  for +b: Nat
  for +z: Nat
  for +tags: List<&2, String>
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 1n+z}} : Maybe<&2, Sv.Ver>}
  {Sv.Rel.release(c, tags) == None{} : Maybe<&2, Sv.Ver>}

law semver_release_refuses_unparsed_workspace:
  for c: String
  for +tags: List<&2, String>
  for unparsed: {Sv.Ver.parse(c) == None{} : Maybe<&2, Sv.Ver>}
  {Sv.Rel.release(c, tags) == None{} : Maybe<&2, Sv.Ver>}

law semver_parse_patch_example:
  {Sv.Ver.parse("0.10.1") == Some{Sv.Ver{0n, 10n, 1n}} : Maybe<&2, Sv.Ver>}

law semver_parse_two_fields_example:
  {Sv.Ver.parse("0.10") == None{} : Maybe<&2, Sv.Ver>}

law semver_parse_exact:
  for +s: String
  for +v: Sv.Ver
  for h: {Sv.Ver.parse(s) == Some{v} : Maybe<&2, Sv.Ver>}
  {s == Sv.Ver.show(v) : String}

law semver_in_series_order:
  for +a: Nat
  for +b: Nat
  for c: Nat
  for +v: Sv.Ver
  {Sv.Ver.in_series(Sv.Ver{a, b, c}, v) == Bool.and(Sv.Ver.le(Sv.Ver{a, b, 0n}, v), Sv.Ver.lt(v, Sv.Ver{a, 1n+b, 0n})) : Bool}

law semver_next_in_series:
  for +s: Sv.Ver
  for tags: List<&2, String>
  {Sv.Ver.in_series(s, Sv.Rel.next(s, tags)) == True{} : Bool}

law semver_next_no_skip:
  for +s: Sv.Ver
  for +tags: List<&2, String>
  for +x: Nat
  for +y: Nat
  for +p: Nat
  for nx: {Sv.Rel.next(s, tags) == Sv.Ver{x, y, 1n+p} : Sv.Ver}
  exs xs: List<&2, String>
  exs t: String
  exs ys: List<&2, String>
  {tags == List.append(&2, String, xs, t <> ys) : List<&2, String>} & {Sv.Tag.ver(t) == Some{Sv.Ver{x, y, p}} : Maybe<&2, Sv.Ver>}

law semver_release_is_next:
  for c: String
  for +a: Nat
  for +b: Nat
  for +tags: List<&2, String>
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 0n}} : Maybe<&2, Sv.Ver>}
  for +r: Sv.Ver
  for rel: {Sv.Rel.release(c, tags) == Some{r} : Maybe<&2, Sv.Ver>}
  {r == Sv.Rel.next(Sv.Ver{a, b, 0n}, tags) : Sv.Ver}

law semver_release_blocked:
  for c: String
  for +a: Nat
  for +b: Nat
  for +tags: List<&2, String>
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 0n}} : Maybe<&2, Sv.Ver>}
  for none: {Sv.Rel.release(c, tags) == None{} : Maybe<&2, Sv.Ver>}
  exs xs: List<&2, String>
  exs t: String
  exs ys: List<&2, String>
  exs v: Sv.Ver
  {tags == List.append(&2, String, xs, t <> ys) : List<&2, String>} & ({Sv.Tag.ver(t) == Some{v} : Maybe<&2, Sv.Ver>} & {Sv.Ver.le(Sv.Rel.next(Sv.Ver{a, b, 0n}, tags), v) == True{} : Bool})

def num_digit(c: Char) -> Nat:
  Nat.sub(U32.to_nat(Char.to_u32(c)), 48n)

def num_val(s: String, acc: Nat) -> Nat:
  match s:
    case SNil{}:
      acc
    case SCon{c, t}:
      num_val(t, Nat.add(num_digit(c), Nat.mul(acc, 10n)))

def num_digits(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Char.is_digit(c), num_digits(t))

def num_lead(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(Bool.not(Char.is_eq(c, '0')), String.is_empty(t))

def numeral(+s: String, n: Nat) -> Bool:
  Bool.and(num_digits(s), Bool.and(num_lead(s), Nat.is_eq(num_val(s, 0n), n)))

law semver_show_value:
  for +a: Nat
  for +b: Nat
  for +c: Nat
  exs x: String
  exs y: String
  exs z: String
  {Sv.Ver.show(Sv.Ver{a, b, c}) == String.append(x, SCon{'.', String.append(y, SCon{'.', z})}) : String} & {Bool.and(numeral(x, a), Bool.and(numeral(y, b), numeral(z, c))) == True{} : Bool}

def rank_spec.in_range(xs: List<&2, Nat>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case a <> r1:
      match r1:
        case Nil{}:
          False{}
        case b <> r2:
          match r2:
            case Nil{}:
              False{}
            case t <> r3:
              match r3:
                case Nil{}:
                  False{}
                case c <> r4:
                  match r4:
                    case Nil{}:
                      Bool.and(LawsBase.rank_spec.short(a), Bool.and(LawsBase.rank_spec.short(b), LawsBase.rank_spec.short(c)))
                    case e <> r5:
                      False{}

law replace_rank_in_range:
  for +s: String
  {rank_spec.in_range(Rp.rank(s)) == True{} : Bool}

def spell_tags(ts: List<&2, String>, rest: String) -> String:
  Wr.put_list(~String, ~Wr.put_str, ts, rest)

def spell_release(c: String, ts: List<&2, String>) -> String:
  Wr.put_nat(0n, Wr.put_str(c, spell_tags(ts, "")))

def spell_series(w: String, r: String) -> String:
  Wr.put_nat(1n, Wr.put_str(w, Wr.put_str(r, "")))

def spell_req(q: FSv.Req) -> String:
  match q:
    case FSv.QRelease{c, ts}:
      spell_release(c, ts)
    case FSv.QSeries{w, r}:
      spell_series(w, r)

def spell_rel(v: Sv.Ver) -> String:
  +t = Sv.Ver.show(v)
  Wr.put_nat(3n, Wr.put_str(t, Wr.put_str(String.append("eukhe-v", t), Wr.put_str(String.append("Eukhe v", t), ""))))

def behind_spec.of(m: Maybe<&2, Sv.Ver>, +n: Sv.Ver) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{v}:
      Sv.Ver.le(n, v)

def behind_spec(+n: Sv.Ver, t: String) -> Bool:
  behind_spec.of(Sv.Tag.ver(t), n)

def behind_all(+n: Sv.Ver, ts: List<&2, String>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> r:
      Bool.and(behind_spec(n, t), behind_all(n, r))

def behind_count.add(b: Bool, k: Nat) -> Nat:
  match b:
    case True{}:
      1n+k
    case False{}:
      k

def behind_count(+n: Sv.Ver, ts: List<&2, String>) -> Nat:
  match ts:
    case Nil{}:
      0n
    case t <> r:
      behind_count.add(behind_spec(n, t), behind_count(n, r))

def pick_spec.at(m: Bool, t: String, rest: List<&2, String>) -> List<&2, String>:
  match m:
    case True{}:
      t <> rest
    case False{}:
      rest

def pick_spec(ts: List<&2, String>, ms: List<&2, Bool>) -> List<&2, String>:
  match ts:
    case Nil{}:
      Nil{}
    case t <> r:
      match ms:
        case Nil{}:
          Nil{}
        case m <> mr:
          pick_spec.at(m, t, pick_spec(r, mr))

def series_spec.in(b: Bool) -> String:
  match b:
    case True{}:
      Wr.put_nat(2n, "")
    case False{}:
      Wr.put_nat(1n, "")

def series_spec.of(r: Maybe<&2, Sv.Ver>, w: Maybe<&2, Sv.Ver>) -> String:
  match r:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{v}:
      match w:
        case None{}:
          Wr.put_nat(1n, "")
        case Some{s}:
          series_spec.in(Sv.Ver.in_series(s, v))

def series_spec(w: String, r: String) -> String:
  series_spec.of(Sv.Ver.parse(r), Sv.Ver.parse(w))

def digit_spec.of(y: Sv.Sym) -> Bool:
  match y:
    case Sv.Digit{d}:
      True{}
    case Sv.Dot{}:
      False{}
    case Sv.Other{}:
      False{}

def seven_spec.marks(s: String) -> List<&2, Bool>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      digit_spec.of(Sv.Sym.of(c)) <> seven_spec.marks(t)

def seven_spec.go(ds: List<&2, Bool>, need: Nat) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case d <> t:
      match d:
        case False{}:
          seven_spec.go(t, 7n)
        case True{}:
          match need:
            case 0n:
              True{}
            case 1n+m:
              match m:
                case 0n:
                  True{}
                case 1n+k:
                  seven_spec.go(t, 1n+k)

def seven_spec(s: String) -> Bool:
  seven_spec.go(seven_spec.marks(s), 7n)

def seven_tag.of(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{r}:
      seven_spec(r)

def seven_tag(t: String) -> Bool:
  seven_tag.of(Sv.Tag.strip(t))

def seven_tags(ts: List<&2, String>) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> r:
      Bool.or(seven_tag(t), seven_tags(r))

def strs_all(ts: List<&2, String>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case +t <> r:
      Bool.and(LawsBase.wire_fits(String.length(t)), strs_all(r))

def release_fits(c: String, +ts: List<&2, String>) -> Bool:
  Bool.and(LawsBase.wire_fits(String.length(c)), Bool.and(LawsBase.wire_fits(List.length(&2, String, ts)), strs_all(ts)))

def series_fits(w: String, r: String) -> Bool:
  Bool.and(LawsBase.wire_fits(String.length(w)), LawsBase.wire_fits(String.length(r)))

def long_err() -> String:
  Wr.err("semver: a version number of more than 6 digits")

law semver_ffi_release:
  for +c: String
  for +ts: List<&2, String>
  for fit: {release_fits(c, ts) == True{} : Bool}
  for few: {Bool.or(seven_spec(c), seven_tags(ts)) == False{} : Bool}
  for +r: Sv.Ver
  for rel: {Sv.Rel.release(c, ts) == Some{r} : Maybe<&2, Sv.Ver>}
  {FSv.ffi(spell_release(c, ts)) == spell_rel(r) : String}

law semver_ffi_release_unparsed:
  for +c: String
  for +ts: List<&2, String>
  for fit: {release_fits(c, ts) == True{} : Bool}
  for few: {Bool.or(seven_spec(c), seven_tags(ts)) == False{} : Bool}
  for unparsed: {Sv.Ver.parse(c) == None{} : Maybe<&2, Sv.Ver>}
  {FSv.ffi(spell_release(c, ts)) == Wr.put_nat(0n, "") : String}

law semver_ffi_release_patch:
  for +c: String
  for +ts: List<&2, String>
  for fit: {release_fits(c, ts) == True{} : Bool}
  for few: {Bool.or(seven_spec(c), seven_tags(ts)) == False{} : Bool}
  for +a: Nat
  for +b: Nat
  for +z: Nat
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 1n+z}} : Maybe<&2, Sv.Ver>}
  {FSv.ffi(spell_release(c, ts)) == Wr.put_nat(1n, "") : String}

law semver_ffi_release_behind:
  for +c: String
  for +ts: List<&2, String>
  for fit: {release_fits(c, ts) == True{} : Bool}
  for few: {Bool.or(seven_spec(c), seven_tags(ts)) == False{} : Bool}
  for +a: Nat
  for +b: Nat
  for parsed: {Sv.Ver.parse(c) == Some{Sv.Ver{a, b, 0n}} : Maybe<&2, Sv.Ver>}
  for none: {Sv.Rel.release(c, ts) == None{} : Maybe<&2, Sv.Ver>}
  exs ms: List<&2, Bool>
  {FSv.ffi(spell_release(c, ts)) == Wr.put_nat(2n, Wr.put_str(Sv.Ver.show(Sv.Rel.next(Sv.Ver{a, b, 0n}, ts)), spell_tags(pick_spec(ts, ms), ""))) : String} & {Bool.and(behind_all(Sv.Rel.next(Sv.Ver{a, b, 0n}, ts), pick_spec(ts, ms)), Nat.is_eq(List.length(&2, String, pick_spec(ts, ms)), behind_count(Sv.Rel.next(Sv.Ver{a, b, 0n}, ts), ts))) == True{} : Bool}

law semver_ffi_release_long:
  for +c: String
  for +ts: List<&2, String>
  for fit: {release_fits(c, ts) == True{} : Bool}
  for many: {Bool.or(seven_spec(c), seven_tags(ts)) == True{} : Bool}
  {FSv.ffi(spell_release(c, ts)) == long_err() : String}

law semver_ffi_series:
  for +w: String
  for +r: String
  for fit: {series_fits(w, r) == True{} : Bool}
  for few: {Bool.or(seven_spec(w), seven_spec(r)) == False{} : Bool}
  {FSv.ffi(spell_series(w, r)) == series_spec(w, r) : String}

law semver_ffi_series_long:
  for +w: String
  for +r: String
  for fit: {series_fits(w, r) == True{} : Bool}
  for many: {Bool.or(seven_spec(w), seven_spec(r)) == True{} : Bool}
  {FSv.ffi(spell_series(w, r)) == long_err() : String}

law semver_ffi_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSv.ffi(s)) == False{} : Bool}
  exs q: FSv.Req
  {s == spell_req(q) : String}

def req_fits(q: FSv.Req) -> Bool:
  match q:
    case FSv.QRelease{c, +ts}:
      release_fits(c, ts)
    case FSv.QSeries{w, r}:
      series_fits(w, r)

law semver_ffi_exact_fits:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSv.ffi(s)) == False{} : Bool}
  exs q: FSv.Req
  {s == spell_req(q) : String} & {req_fits(q) == True{} : Bool}

def spell_req_then(q: FSv.Req, rest: String) -> String:
  match q:
    case FSv.QRelease{c, ts}:
      Wr.put_nat(0n, Wr.put_str(c, spell_tags(ts, rest)))
    case FSv.QSeries{w, r}:
      Wr.put_nat(1n, Wr.put_str(w, Wr.put_str(r, rest)))

law semver_ffi_left_over_spelled:
  for +q: FSv.Req
  for fit: {req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FSv.ffi(spell_req_then(q, SCon{c, t})) == Wr.err("semver: input left after the request") : String}

law semver_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FSv.ffi(s), Wr.err("semver: malformed request")) == False{} : Bool}
  exs q: FSv.Req
  exs rest: String
  {(s, req_fits(q)) == (spell_req_then(q, rest), True{}) : String & Bool}

law semver_ffi_errors_example:
  {[FSv.ffi("2,"), FSv.ffi("0,6,0.10.00,x")] == [Wr.err("semver: malformed request"), Wr.err("semver: input left after the request")] : List<&2, String>}

law semver_ffi_release_example:
  {FSv.ffi("0,6,0.10.02,13,eukhe-v0.10.36,v1.2.3") == "3,6,0.10.413,eukhe-v0.10.413,Eukhe v0.10.4" : String}

law semver_ffi_behind_example:
  {FSv.ffi("0,6,0.10.02,13,eukhe-v0.11.313,eukhe-v0.10.3") == "2,6,0.10.41,13,eukhe-v0.11.3" : String}

law semver_ffi_why_example:
  {FSv.ffi("0,6,0.10.20,") == "1," : String} & {FSv.ffi("0,4,0.100,") == "0," : String}

law semver_ffi_series_example:
  {FSv.ffi("1,6,0.10.06,0.10.7") == "2," : String} & {FSv.ffi("1,6,0.10.06,0.11.7") == "1," : String} & {FSv.ffi("1,6,0.10.07,0.10.07") == "0," : String}

law semver_ffi_long_example:
  {FSv.ffi("0,6,0.10.01,19,eukhe-v0.10.1234567") == long_err() : String} & {FSv.ffi("0,6,0.10.01,14,build-12345678") == "3,6,0.10.013,eukhe-v0.10.013,Eukhe v0.10.0" : String}

law semver_ffi_malformed_example:
  {LawsBase.wire_opens_err(FSv.ffi("2,")) == True{} : Bool} & {LawsBase.wire_opens_err(FSv.ffi("0,6,0.10.00,x")) == True{} : Bool}

law semver_ffi_error_example:
  {[FSv.ffi("2,"), FSv.ffi("0,999999999999999,"), FSv.ffi("0,6,0.10.00,x"), FSv.ffi("0,6,0.10.01,19,eukhe-v0.10.1234567")] == [Wr.err("semver: malformed request"), Wr.err("semver: malformed request"), Wr.err("semver: input left after the request"), long_err()] : List<&2, String>}

law semver_ffi_left_over:
  for +q: FSv.Req
  for +rest: String
  for fit: {req_fits(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FSv.ffi(spell_req_then(q, rest)) == Wr.err("semver: input left after the request") : String}

law semver_lt_exact:
  for +a1: Nat
  for +b1: Nat
  for +c1: Nat
  for +a2: Nat
  for +b2: Nat
  for +c2: Nat
  {Sv.Ver.lt(Sv.Ver{a1, b1, c1}, Sv.Ver{a2, b2, c2}) == Bool.or(Nat.is_lt(a1, a2), Bool.and(Nat.is_eq(a1, a2), Bool.or(Nat.is_lt(b1, b2), Bool.and(Nat.is_eq(b1, b2), Nat.is_lt(c1, c2))))) : Bool}

law semver_digit_only:
  for +c: Char
  for d: Sv.Dig
  for h: {Sv.Sym.of(c) == Sv.Digit{d} : Sv.Sym}
  {c == Sv.Dig.chr(d) : Char}

law semver_tag_strip_spelled:
  for +r: String
  {Sv.Tag.strip(String.append("eukhe-v", r)) == Some{r} : Maybe<&2, String>}

law semver_tag_strip_exact:
  for +t: String
  for +r: String
  for h: {Sv.Tag.strip(t) == Some{r} : Maybe<&2, String>}
  {t == String.append("eukhe-v", r) : String}

law semver_tag_ver_exact:
  for +t: String
  for +v: Sv.Ver
  for h: {Sv.Tag.ver(t) == Some{v} : Maybe<&2, Sv.Ver>}
  {t == String.append("eukhe-v", Sv.Ver.show(v)) : String}
