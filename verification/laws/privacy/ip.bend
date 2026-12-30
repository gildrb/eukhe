import Base
import ../../bend/privacy/ip.bend as Ip
import ../../bend/privacy/context.bend as Cx
import ../../spec/harness/privacy.bend as S
import ../../spec/harness/privacy_context.bend as Sv

law privacy_ipv6_decides:
  for +a: Ip.Addr
  for +before: String
  for +t: String
  for +sh: {S.shaped(a) == True{} : Bool}
  for +st: {S.stops6(t) == True{} : Bool}
  {Ip.v6(before, S.text6(a, t)) == S.take6(a, before, t) : Maybe<&2, Nat>}

law privacy_ipv6_exact:
  for +before: String
  for +s: String
  for +n: Nat
  for +h: {Ip.v6(before, s) == Some{n} : Maybe<&2, Nat>}
  exs a: Ip.Addr
  exs t: String
  {s == S.text6(a, t) : String} & ({S.shaped(a) == True{} : Bool} & ({S.stops6(t) == True{} : Bool} & {S.take6(a, before, t) == Some{n} : Maybe<&2, Nat>}))

law privacy_ipv6_needs_digit:
  for +a: Ip.Addr
  for +before: String
  for +t: String
  for +sh: {S.shaped(a) == True{} : Bool}
  for +st: {S.stops6(t) == True{} : Bool}
  for +nd: {S.digit(a) == False{} : Bool}
  {Ip.ip(before, S.text6(a, t)) == None{} : Maybe<&2, Nat>}

law privacy_ipv6_needs_three:
  for +l: List<&2, String>
  for +r: List<&2, String>
  for +q: Maybe<&2, Ip.Quad>
  for +before: String
  for +t: String
  for +sh: {S.shaped(Ip.Gap{l, r, q}) == True{} : Bool}
  for +st: {S.stops6(t) == True{} : Bool}
  for +few: {S.counted(Ip.Gap{l, r, q}) == False{} : Bool}
  {Ip.ip(before, S.text6(Ip.Gap{l, r, q}, t)) == None{} : Maybe<&2, Nat>}

law privacy_ipv6_loopback_any_form:
  for +a: Ip.Addr
  for +d: Char
  for +before: String
  for +t: String
  for +sh: {S.shaped(a) == True{} : Bool}
  for +st: {S.stops6(t) == True{} : Bool}
  for +lo: {S.value6(a) == String.append("0000000000000000000000000000000", SCon{d, SNil{}}) : String}
  {Ip.ip(before, S.text6(a, t)) == None{} : Maybe<&2, Nat>}

law privacy_ipv6_mapped_reserved:
  for +a: Ip.Addr
  for +mapped: Bool
  for +rest: String
  for +before: String
  for +t: String
  for +sh: {S.shaped(a) == True{} : Bool}
  for +st: {S.stops6(t) == True{} : Bool}
  ({S.value6(a) == String.append(S.prefix96(mapped), String.append("00", rest)) : String} -> {Ip.ip(before, S.text6(a, t)) == None{} : Maybe<&2, Nat>}) & (({S.value6(a) == String.append(S.prefix96(mapped), String.append("7f", rest)) : String} -> {Ip.ip(before, S.text6(a, t)) == None{} : Maybe<&2, Nat>}) & ({S.value6(a) == String.append(S.prefix96(mapped), String.append("ff", rest)) : String} -> {Ip.ip(before, S.text6(a, t)) == None{} : Maybe<&2, Nat>}))

law privacy_ip_boundary:
  for +p: String
  for +c: Char
  for +rest: String
  for +w: {S.k_word(S.kind(c)) == True{} : Bool}
  {Ip.ip(String.append(p, SCon{c, SNil{}}), rest) == None{} : Maybe<&2, Nat>}

law privacy_ipv4_decides:
  for +q: Ip.Quad
  for +before: String
  for +t: String
  for +ok: {S.quad_ok(q) == True{} : Bool}
  for +st: {S.stops4(t) == True{} : Bool}
  {Ip.v4(before, S.quad_text(q, t)) == S.take4(q, before, t, Cx.vctx(before)) : Maybe<&2, Nat>}

law privacy_ipv4_exact:
  for +before: String
  for +s: String
  for +n: Nat
  for +h: {Ip.v4(before, s) == Some{n} : Maybe<&2, Nat>}
  exs q: Ip.Quad
  exs t: String
  {s == S.quad_text(q, t) : String} & ({S.quad_ok(q) == True{} : Bool} & ({S.stops4(t) == True{} : Bool} & {S.take4(q, before, t, Cx.vctx(before)) == Some{n} : Maybe<&2, Nat>}))

law privacy_ipv4_reserved:
  for +b: String
  for +c: String
  for +d: String
  for +before: String
  for +t: String
  {Ip.ip(before, S.quad_text(Ip.Quad{"0", b, c, d}, t)) == None{} : Maybe<&2, Nat>} & ({Ip.ip(before, S.quad_text(Ip.Quad{"127", b, c, d}, t)) == None{} : Maybe<&2, Nat>} & {Ip.ip(before, S.quad_text(Ip.Quad{"255", b, c, d}, t)) == None{} : Maybe<&2, Nat>})

law privacy_ipv4_version_context:
  for +p: String
  for +s: String
  {Ip.v4(String.append(p, "version "), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "Version: \""), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "=="), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, ">="), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "<="), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "~="), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "!="), s) == None{} : Maybe<&2, Nat>} & ({Ip.v4(String.append(p, "^"), s) == None{} : Maybe<&2, Nat>} & {Ip.v4(String.append(p, "~"), s) == None{} : Maybe<&2, Nat>})))))))

law privacy_ipv4_version_context_spec:
  for +before: String
  {Cx.vctx(before) == Sv.vctx(before) : Bool}

law privacy_ipv4_three_parts:
  for +x: String
  for +y: String
  for +z: String
  for +before: String
  for +t: String
  for +ok: {Bool.and(S.octet(x), Bool.and(S.octet(y), S.octet(z))) == True{} : Bool}
  for +nd: {S.free(S.first(t)) == True{} : Bool}
  {Ip.ip(before, String.append(x, SCon{'.', String.append(y, SCon{'.', String.append(z, t)})})) == None{} : Maybe<&2, Nat>}

law privacy_ip_v6_or_v4:
  for +before: String
  for +rest: String
  {Ip.ip(before, rest) == Maybe.or(&2, Nat, Ip.v6(before, rest), Ip.v4(before, rest)) : Maybe<&2, Nat>}

law privacy_ip_code_example:
  {[Ip.ip("", "a::before {"), Ip.ip("a", "::before {"), Ip.ip("", "std::sync::Arc"), Ip.ip("std", "::sync::Arc"), Ip.ip("", "dead::beef"), Ip.ip("xs[1", "::2]"), Ip.ip("bind [", "::1]:9000"), Ip.ip("http://", "127.0.0.1:5180"), Ip.ip("", "1.2.3 x"), Ip.ip("v", "10.0.0.1"), Ip.ip("version = \"", "1.2.3.4\""), Ip.ip("Version: ", "10.0.0.1"), Ip.ip("Mozilla/5.0 Chrome/", "120.0.0.0 x"), Ip.ip("", "1.2.3.4.5")] == [None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}] : List<&2, Maybe<&2, Nat>>}

law privacy_ip_personal_example:
  {[Ip.ip("ssh deploy@", "203.0.113.7"), Ip.ip("server ", "10.0.0.7 refused"), Ip.ip("upstream [", "2001:db8::8a2e:370:7334]:443"), Ip.ip("mapped ", "::ffff:192.0.2.128 here"), Ip.ip("ping ", "192.168.1.20. ")] == [Some{11n}, Some{8n}, Some{23n}, Some{18n}, Some{12n}] : List<&2, Maybe<&2, Nat>>}

law privacy_ip_assignment_example:
  {[Ip.ip("host = ", "203.0.113.9"), Ip.ip("server_ip = ", "10.1.2.3"), Ip.ip("\"ip\" = ", "198.51.100.4"), Ip.ip("version = \"1.2.3\"\nx = ", "192.0.2.1")] == [Some{11n}, Some{8n}, Some{12n}, Some{9n}] : List<&2, Maybe<&2, Nat>>} & {[Sv.vctx("host = "), Sv.vctx("server_ip = "), Sv.vctx("\"ip\" = "), Sv.vctx("version = \""), Sv.vctx("numpy=="), Sv.vctx("ver ")] == [False{}, False{}, False{}, True{}, True{}, True{}] : List<&2, Bool>}

law privacy_ipv6_reserved_example:
  {[Ip.ip("connect ", "0:0:0:0:0:0:0:1 now"), Ip.ip("bind ", "0:0:0:0:0:0:0:0 now"), Ip.ip("connect ", "0:0:0::1 now"), Ip.ip("connect ", "::ffff:127.0.0.1 now"), Ip.ip("x ", "0000:0000:0000:0000:0000:0000:0000:0001"), Ip.ip("x ", "0:0::0:0:1"), Ip.ip("x ", "0:0:0:0:0:0:0.0.0.1"), Ip.ip("x ", "0:0:0:0:0:FFFF:7F00:1"), Ip.ip("x ", "::ffff:0.1.2.3"), Ip.ip("x ", "0:0::255.1.2.3"), Ip.ip("x ", "::ffff:c000:280"), Ip.ip("x ", "::ffff:126.0.0.1"), Ip.ip("x ", "::fffe:127.0.0.1")] == [None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, Some{15n}, Some{16n}, Some{16n}] : List<&2, Maybe<&2, Nat>>}
