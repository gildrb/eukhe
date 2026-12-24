import Base
import ../bend/mcp_url.bend as Mu
import ../bend/ffi_mcp_url.bend as FMu
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def mu_quad(a: Nat, b: Nat, c: Nat, d: Nat) -> String:
  String.append(Nat.show(a), SCon{'.', String.append(Nat.show(b), SCon{'.', String.append(Nat.show(c), SCon{'.', Nat.show(d)})})})

def mu_pow2(n: Nat) -> Nat:
  match n:
    case 0n:
      1n
    case 1n+p:
      Nat.mul(2n, mu_pow2(p))

def mu_block(+a: Nat, +b: Nat, o1: Nat, +o2: Nat, +len: Nat) -> Bool:
  +k = mu_pow2(Nat.sub(16n, len))
  Bool.and(Nat.is_eq(a, o1), Bool.or(Nat.is_le(len, 8n), Nat.is_eq(Nat.div(b, k), Nat.div(o2, k))))

def mu_v4_reserved(+a: Nat, +b: Nat) -> Bool:
  Bool.or(mu_block(a, b, 0n, 0n, 8n), Bool.or(mu_block(a, b, 10n, 0n, 8n), Bool.or(mu_block(a, b, 127n, 0n, 8n), Bool.or(mu_block(a, b, 169n, 254n, 16n), Bool.or(mu_block(a, b, 172n, 16n, 12n), mu_block(a, b, 192n, 168n, 16n))))))

def mu_hex_char(d: Nat) -> Char:
  match d:
    case 0n:
      '0'
    case 1n:
      '1'
    case 2n:
      '2'
    case 3n:
      '3'
    case 4n:
      '4'
    case 5n:
      '5'
    case 6n:
      '6'
    case 7n:
      '7'
    case 8n:
      '8'
    case 9n:
      '9'
    case 10n:
      'a'
    case 11n:
      'b'
    case 12n:
      'c'
    case 13n:
      'd'
    case 14n:
      'e'
    case 15n+p:
      'f'

def mu_hex2(+n: Nat) -> String:
  SCon{mu_hex_char(Nat.div(n, 16n)), SCon{mu_hex_char(Nat.mod(n, 16n)), SNil{}}}

def mu_lacks(s: String, +c: Char) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{x, t}:
      Bool.and(Bool.not(Char.is_eq(x, c)), mu_lacks(t, c))

def mu_w_req(h: String, rest: String) -> String:
  Wr.put_str(h, rest)

def mu_w_reply(h: String) -> String:
  Wr.put_bool(Mu.refused(h), "")

law mcp_url_open_bracket:
  for +h: String
  {Mu.refused(SCon{'[', h}) == Mu.refused(h) : Bool}

law mcp_url_close_bracket:
  for +h: String
  {Mu.refused(String.append(h, "]")) == Mu.refused(h) : Bool}

law mcp_url_case:
  for +a: String
  for +u: Char
  for +l: Char
  for +b: String
  for same: {Char.to_lower(u) == Char.to_lower(l) : Char}
  for nu: {Bool.or(Char.is_eq(u, '['), Char.is_eq(u, ']')) == False{} : Bool}
  for nl: {Bool.or(Char.is_eq(l, '['), Char.is_eq(l, ']')) == False{} : Bool}
  {Mu.refused(String.append(a, SCon{u, b})) == Mu.refused(String.append(a, SCon{l, b})) : Bool}

law mcp_url_localhost:
  for +x: String
  {Mu.refused(String.append(x, ".localhost")) == True{} : Bool}

law mcp_url_v4_table:
  for +a: Nat
  for +b: Nat
  for +c: Nat
  for +d: Nat
  for oct: {Bool.and(Nat.is_le(a, 255n), Bool.and(Nat.is_le(b, 255n), Bool.and(Nat.is_le(c, 255n), Nat.is_le(d, 255n)))) == True{} : Bool}
  {Mu.refused(mu_quad(a, b, c, d)) == mu_v4_reserved(a, b) : Bool}

law mcp_url_v6_link_local:
  for +k: Nat
  for +rest: String
  for blk: {Nat.is_lt(k, 64n) == True{} : Bool}
  {Mu.refused(String.append(mu_hex2(254n), String.append(mu_hex2(Nat.add(128n, k)), SCon{':', rest}))) == True{} : Bool}

law mcp_url_v6_unique_local:
  for +i: Nat
  for +j: Nat
  for +rest: String
  for blk: {Bool.and(Nat.is_lt(i, 2n), Nat.is_le(j, 255n)) == True{} : Bool}
  {Mu.refused(String.append(mu_hex2(Nat.add(252n, i)), String.append(mu_hex2(j), SCon{':', rest}))) == True{} : Bool}

law mcp_url_name_passes:
  for +x: String
  for plain: {Bool.and(mu_lacks(x, '['), Bool.and(mu_lacks(x, ']'), mu_lacks(x, ':'))) == True{} : Bool}
  for lower: {String.to_lower(x) == x : String}
  for named: {Bool.or(String.eq(x, "localhost"), String.ends_with(x, ".localhost")) == False{} : Bool}
  for parts: {Nat.is_eq(List.length(&2, String, String.split(x, '.')), 4n) == False{} : Bool}
  {Mu.refused(x) == False{} : Bool}

law mcp_url_refuses_example:
  {[Mu.refused("localhost"), Mu.refused("LocalHost"), Mu.refused("a.localhost"), Mu.refused("127.0.0.1"), Mu.refused("10.0.0.5"), Mu.refused("0.0.0.0"), Mu.refused("172.16.1.2"), Mu.refused("192.168.0.1"), Mu.refused("169.254.1.1"), Mu.refused("999.1.1.1"), Mu.refused("[::1]"), Mu.refused("[::]"), Mu.refused("[fe80::1]"), Mu.refused("[fc00::1]"), Mu.refused("[fd12::1]"), Mu.refused("[zz::1]"), Mu.refused("[::ffff:7f00:1]")] == [True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}, True{}] : List<&2, Bool>}

law mcp_url_passes_example:
  {[Mu.refused("mcp.linear.app"), Mu.refused("8.8.8.8"), Mu.refused("172.32.0.1"), Mu.refused("[2606:4700::6810:85e5]"), Mu.refused("[2001:db8::1]"), Mu.refused("x.999.1.1"), Mu.refused("+8.8.8.8"), Mu.refused("[::ffff:808:808]")] == [False{}, False{}, False{}, False{}, False{}, False{}, False{}, False{}] : List<&2, Bool>}

law mcp_url_entry_answers:
  for +h: String
  for fit: {LawsBase.wire_fits(String.length(h)) == True{} : Bool}
  {FMu.ffi(mu_w_req(h, "")) == mu_w_reply(h) : String}

law mcp_url_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FMu.ffi(s)) == False{} : Bool}
  exs h: String
  {s == mu_w_req(h, "") : String} & {LawsBase.wire_fits(String.length(h)) == True{} : Bool}

law mcp_url_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FMu.ffi(s)) == True{} : Bool}
  {FMu.ffi(s) == Wr.err("mcp_url: malformed request") : String}

law mcp_url_entry_left_over:
  for +h: String
  for +c: Char
  for +t: String
  for fit: {LawsBase.wire_fits(String.length(h)) == True{} : Bool}
  {FMu.ffi(mu_w_req(h, SCon{c, t})) == Wr.err("mcp_url: malformed request") : String}

law mcp_url_entry_example:
  {[FMu.ffi("9,127.0.0.1"), FMu.ffi("7,8.8.8.8"), FMu.ffi("7,8.8.8.8x"), FMu.ffi("x")] == ["T", "F", Wr.err("mcp_url: malformed request"), Wr.err("mcp_url: malformed request")] : List<&2, String>}

def mu_lead.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def mu_lead(s: String, +ch: Char) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      mu_lead.at(Char.is_eq(c, ch), c, t, mu_lead(t, ch))

def mu_trail.at(b: Bool, c: Char, r: String) -> String:
  match b:
    case True{}:
      match r:
        case SNil{}:
          SNil{}
        case SCon{x, u}:
          SCon{c, SCon{x, u}}
    case False{}:
      SCon{c, r}

def mu_trail(s: String, +ch: Char) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      mu_trail.at(Char.is_eq(c, ch), c, mu_trail(t, ch))

def mu_bare(h: String) -> String:
  String.to_lower(mu_trail(mu_lead(h, '['), ']'))

def mu_in(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_ge(x, lo), U32.is_le(x, hi))

def mu_private(+a: U32, +b: U32) -> Bool:
  Bool.or(Bool.or(U32.is_eq(a, 127), Bool.or(U32.is_eq(a, 10), U32.is_eq(a, 0))), Bool.or(Bool.and(U32.is_eq(a, 172), mu_in(b, 16, 31)), Bool.or(Bool.and(U32.is_eq(a, 192), U32.is_eq(b, 168)), Bool.and(U32.is_eq(a, 169), U32.is_eq(b, 254)))))

def mu_any_empty(ps: List<&2, String>) -> Bool:
  match ps:
    case Nil{}:
      False{}
    case p <> t:
      Bool.or(String.is_empty(p), mu_any_empty(t))

def mu_hex_char_orig(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_ge(x, 48), U32.is_le(x, 57)), Bool.and(U32.is_ge(x, 97), U32.is_le(x, 102)))

def mu_hexs(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(mu_hex_char_orig(c), mu_hexs(t))

def mu_plus.at(b: Bool, c: Char, t: String) -> String:
  match b:
    case True{}:
      t
    case False{}:
      SCon{c, t}

def mu_plus(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      mu_plus.at(Char.is_eq(c, '+'), c, t)

def mu_hdigit.at(b: Bool, x: U32) -> U32:
  match b:
    case True{}:
      U32.sub(x, 48)
    case False{}:
      U32.sub(x, 87)

def mu_hdigit(c: Char) -> U32:
  match c:
    case Chr{+x}:
      mu_hdigit.at(U32.is_le(x, 57), x)

def mu_hval(s: String, v: U32) -> U32:
  match s:
    case SNil{}:
      v
    case SCon{c, t}:
      mu_hval(t, U32.add(U32.mul(v, 16), mu_hdigit(c)))

def mu_word.sig(b: Bool, g: String) -> Maybe<&2, U32>:
  match b:
    case True{}:
      Some{mu_hval(g, 0)}
    case False{}:
      None{}

def mu_word.at(b: Bool, d: String) -> Maybe<&2, U32>:
  match b:
    case True{}:
      +g = mu_lead(d, '0')
      mu_word.sig(Nat.is_le(String.length(g), 4n), g)
    case False{}:
      None{}

def mu_word(s: String) -> Maybe<&2, U32>:
  match s:
    case SNil{}:
      Some{0}
    case SCon{c, t}:
      +d = mu_plus(SCon{c, t})
      mu_word.at(Bool.and(Bool.not(String.is_empty(d)), mu_hexs(d)), d)

def mu_words.cons(m: Maybe<&2, U32>, r: Maybe<&2, List<&2, U32>>) -> Maybe<&2, List<&2, U32>>:
  match m:
    case None{}:
      None{}
    case Some{w}:
      match r:
        case None{}:
          None{}
        case Some{ws}:
          Some{w <> ws}

def mu_words(ps: List<&2, String>) -> Maybe<&2, List<&2, U32>>:
  match ps:
    case Nil{}:
      Some{Nil{}}
    case p <> t:
      mu_words.cons(mu_word(p), mu_words(t))

def mu_one.at(b: Bool, ps: List<&2, String>) -> Maybe<&2, List<&2, U32>>:
  match b:
    case True{}:
      mu_words(ps)
    case False{}:
      None{}

def mu_one(+ps: List<&2, String>) -> Maybe<&2, List<&2, U32>>:
  mu_one.at(Bool.and(Nat.is_eq(List.length(&2, String, ps), 8n), Bool.not(mu_any_empty(ps))), ps)

def mu_side(s: String) -> List<&2, String>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      String.split(SCon{c, t}, ':')

def mu_join(a: Maybe<&2, List<&2, U32>>, z: List<&2, U32>, b: Maybe<&2, List<&2, U32>>) -> Maybe<&2, List<&2, U32>>:
  match a:
    case None{}:
      None{}
    case Some{x}:
      match b:
        case None{}:
          None{}
        case Some{y}:
          Some{List.append(&2, U32, x, List.append(&2, U32, z, y))}

def mu_zeros(n: Nat) -> List<&2, U32>:
  match n:
    case 0n:
      Nil{}
    case 1n+p:
      0 <> mu_zeros(p)

def mu_two.at(b: Bool, hp: List<&2, String>, tp: List<&2, String>, n: Nat) -> Maybe<&2, List<&2, U32>>:
  match b:
    case True{}:
      mu_join(mu_words(hp), mu_zeros(Nat.sub(8n, n)), mu_words(tp))
    case False{}:
      None{}

def mu_two(+hp: List<&2, String>, +tp: List<&2, String>) -> Maybe<&2, List<&2, U32>>:
  +n = Nat.add(List.length(&2, String, hp), List.length(&2, String, tp))
  mu_two.at(Nat.is_le(n, 7n), hp, tp, n)

def mu_expand.of(h: Mu.Halves) -> Maybe<&2, List<&2, U32>>:
  match h:
    case Mu.One{a}:
      mu_one(mu_side(a))
    case Mu.Two{a, b}:
      mu_two(mu_side(a), mu_side(b))

def mu_halves.push(c: Char, h: Mu.Halves) -> Mu.Halves:
  match h:
    case Mu.One{a}:
      Mu.One{SCon{c, a}}
    case Mu.Two{a, b}:
      Mu.Two{SCon{c, a}, b}

def mu_halves.at(b: Bool, c: Char, t: String, r: Mu.Halves) -> Mu.Halves:
  match b:
    case True{}:
      Mu.Two{SNil{}, String.drop(t, 1n)}
    case False{}:
      mu_halves.push(c, r)

def mu_halves(s: String) -> Mu.Halves:
  match s:
    case SNil{}:
      Mu.One{SNil{}}
    case SCon{+c, +t}:
      mu_halves.at(Bool.and(Char.is_eq(c, ':'), String.starts_with(t, ":")), c, t, mu_halves(t))

def mu_expand(s: String) -> Maybe<&2, List<&2, U32>>:
  mu_expand.of(mu_halves(s))

def mu_ranges(+w0: U32, +w1: U32, +w2: U32, +w3: U32, +w4: U32, +w5: U32, +w6: U32, +w7: U32) -> Bool:
  +z5 = Bool.and(U32.is_eq(w0, 0), Bool.and(U32.is_eq(w1, 0), Bool.and(U32.is_eq(w2, 0), Bool.and(U32.is_eq(w3, 0), U32.is_eq(w4, 0)))))
  +z7 = Bool.and(z5, Bool.and(U32.is_eq(w5, 0), U32.is_eq(w6, 0)))
  Bool.or(Bool.and(z7, Bool.or(U32.is_eq(w7, 0), U32.is_eq(w7, 1))), Bool.or(Bool.and(z5, Bool.and(U32.is_eq(w5, 65535), mu_private(U32.shrn(w6, 8n), U32.and(w6, 255)))), Bool.or(mu_in(w0, 65152, 65215), mu_in(w0, 64512, 65023))))

def mu_eight(ws: List<&2, U32>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case w0 <> t0:
      match t0:
        case Nil{}:
          True{}
        case w1 <> t1:
          match t1:
            case Nil{}:
              True{}
            case w2 <> t2:
              match t2:
                case Nil{}:
                  True{}
                case w3 <> t3:
                  match t3:
                    case Nil{}:
                      True{}
                    case w4 <> t4:
                      match t4:
                        case Nil{}:
                          True{}
                        case w5 <> t5:
                          match t5:
                            case Nil{}:
                              True{}
                            case w6 <> t6:
                              match t6:
                                case Nil{}:
                                  True{}
                                case w7 <> t7:
                                  match t7:
                                    case Nil{}:
                                      mu_ranges(w0, w1, w2, w3, w4, w5, w6, w7)
                                    case x <> t8:
                                      True{}

def mu_v6(m: Maybe<&2, List<&2, U32>>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{ws}:
      mu_eight(ws)

def mu_v6.at(b: Bool, s: String) -> Bool:
  match b:
    case True{}:
      mu_v6(mu_expand(s))
    case False{}:
      False{}

def mu_after(v: Mu.V4, +s: String) -> Bool:
  match v:
    case Mu.V4No{}:
      mu_v6.at(String.contains(s, ":"), s)
    case Mu.V4Bad{}:
      True{}
    case Mu.V4Quad{a, b, c, d}:
      mu_private(a, b)

def mu_decs(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Char.is_digit(c), mu_decs(t))

def mu_dval(s: String, v: U32) -> U32:
  match s:
    case SNil{}:
      v
    case SCon{c, t}:
      mu_dval(t, U32.add(U32.mul(v, 10), U32.sub(Char.to_u32(c), 48)))

def mu_sig.ten(b: Bool) -> Mu.Part:
  match b:
    case True{}:
      Mu.PBig{}
    case False{}:
      Mu.PNone{}

def mu_sig.mid(b: Bool, +g: String) -> Mu.Part:
  match b:
    case True{}:
      Mu.PBig{}
    case False{}:
      mu_sig.ten(Bool.and(Nat.is_eq(String.length(g), 10n), String.is_le(g, "4294967295")))

def mu_sig.val(b: Bool, v: U32) -> Mu.Part:
  match b:
    case True{}:
      Mu.POct{v}
    case False{}:
      Mu.PBig{}

def mu_sig.short(b: Bool, +g: String) -> Mu.Part:
  match b:
    case True{}:
      +v = mu_dval(g, 0)
      mu_sig.val(U32.is_le(v, 255), v)
    case False{}:
      mu_sig.mid(Nat.is_le(String.length(g), 9n), g)

def mu_sig(+g: String) -> Mu.Part:
  mu_sig.short(Nat.is_le(String.length(g), 3n), g)

def mu_part.at(b: Bool, d: String) -> Mu.Part:
  match b:
    case True{}:
      mu_sig(mu_lead(d, '0'))
    case False{}:
      Mu.PNone{}

def mu_part(s: String) -> Mu.Part:
  +d = mu_plus(s)
  mu_part.at(Bool.and(Bool.not(String.is_empty(d)), mu_decs(d)), d)

def mu_quad.d(a: U32, b: U32, c: U32, s: Mu.Part) -> Mu.V4:
  match s:
    case Mu.POct{d}:
      Mu.V4Quad{a, b, c, d}
    case Mu.PBig{}:
      Mu.V4Bad{}
    case Mu.PNone{}:
      Mu.V4No{}

def mu_quad.c(a: U32, b: U32, r: Mu.Part, s: Mu.Part) -> Mu.V4:
  match r:
    case Mu.POct{c}:
      mu_quad.d(a, b, c, s)
    case Mu.PBig{}:
      Mu.V4Bad{}
    case Mu.PNone{}:
      Mu.V4No{}

def mu_quad.b(a: U32, q: Mu.Part, r: Mu.Part, s: Mu.Part) -> Mu.V4:
  match q:
    case Mu.POct{b}:
      mu_quad.c(a, b, r, s)
    case Mu.PBig{}:
      Mu.V4Bad{}
    case Mu.PNone{}:
      Mu.V4No{}

def mu_quad_orig(p: Mu.Part, q: Mu.Part, r: Mu.Part, s: Mu.Part) -> Mu.V4:
  match p:
    case Mu.POct{a}:
      mu_quad.b(a, q, r, s)
    case Mu.PBig{}:
      Mu.V4Bad{}
    case Mu.PNone{}:
      Mu.V4No{}

def mu_v4.parts(ps: List<&2, String>) -> Mu.V4:
  match ps:
    case Nil{}:
      Mu.V4No{}
    case p <> t1:
      match t1:
        case Nil{}:
          Mu.V4No{}
        case q <> t2:
          match t2:
            case Nil{}:
              Mu.V4No{}
            case r <> t3:
              match t3:
                case Nil{}:
                  Mu.V4No{}
                case s <> t4:
                  match t4:
                    case Nil{}:
                      mu_quad_orig(mu_part(p), mu_part(q), mu_part(r), mu_part(s))
                    case x <> t5:
                      Mu.V4No{}

def mu_refused.at(named: Bool, +s: String) -> Bool:
  match named:
    case True{}:
      True{}
    case False{}:
      mu_after(mu_v4.parts(String.split(s, '.')), s)

def mu_refused(h: String) -> Bool:
  +s = mu_bare(h)
  mu_refused.at(Bool.or(String.eq(s, "localhost"), String.ends_with(s, ".localhost")), s)

law mcp_url_spec:
  for +h: String
  {Mu.refused(h) == mu_refused(h) : Bool}
