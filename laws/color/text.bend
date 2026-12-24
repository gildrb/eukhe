import Base
import ../../bend/color.bend as Co

def th.is(m: Maybe<&2, U32>, +v: U32) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      U32.is_eq(x, v)

def th.nums(k: Nat, +v: U32) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(th.is(Co.num(U32.show(v)), v), th.nums(p, (v + 1 : U32)))

def th.sharp7(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{h, s1}:
      match s1:
        case SNil{}:
          False{}
        case SCon{a, s2}:
          match s2:
            case SNil{}:
              False{}
            case SCon{b, s3}:
              match s3:
                case SNil{}:
                  False{}
                case SCon{c, s4}:
                  match s4:
                    case SNil{}:
                      False{}
                    case SCon{d, s5}:
                      match s5:
                        case SNil{}:
                          False{}
                        case SCon{e, s6}:
                          match s6:
                            case SNil{}:
                              False{}
                            case SCon{f, s7}:
                              match s7:
                                case SNil{}:
                                  Char.is_eq(h, '#')
                                case SCon{g, s8}:
                                  False{}

def th.fixed(k: Nat, +i: U32) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(U32.is_eq(Co.to256(Co.ansi256(i)), i), th.fixed(p, (i + 1 : U32)))

law theme_hex_example:
  {[Co.hex("#0A0b0c"), Co.hex("#abc"), Co.hex("0a0b0c"), Co.hex("#0a0b0g"), Co.hex("#0a0b0c0"), Co.hex("#ffFF00")] == [Some{Co.Rgb{10, 11, 12}}, None{}, None{}, None{}, None{}, Some{Co.Rgb{255, 255, 0}}] : List<&2, Maybe<&2, Co.Rgb>>}

law theme_hex_digits:
  {[Co.hexd('0'), Co.hexd('1'), Co.hexd('2'), Co.hexd('3'), Co.hexd('4'), Co.hexd('5'), Co.hexd('6'), Co.hexd('7'), Co.hexd('8'), Co.hexd('9'), Co.hexd('a'), Co.hexd('b'), Co.hexd('c'), Co.hexd('d'), Co.hexd('e'), Co.hexd('f'), Co.hexd('A'), Co.hexd('B'), Co.hexd('C'), Co.hexd('D'), Co.hexd('E'), Co.hexd('F'), Co.hexd('/'), Co.hexd(':'), Co.hexd('@'), Co.hexd('G'), Co.hexd('`'), Co.hexd('g'), Co.hexd('#'), Co.hexd(' ')] == [Some{0}, Some{1}, Some{2}, Some{3}, Some{4}, Some{5}, Some{6}, Some{7}, Some{8}, Some{9}, Some{10}, Some{11}, Some{12}, Some{13}, Some{14}, Some{15}, Some{10}, Some{11}, Some{12}, Some{13}, Some{14}, Some{15}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}] : List<&2, Maybe<&2, U32>>}

law theme_hex_value:
  for +a1: Char
  for +a2: Char
  for +a3: Char
  for +a4: Char
  for +a5: Char
  for +a6: Char
  for +x1: U32
  for +x2: U32
  for +x3: U32
  for +x4: U32
  for +x5: U32
  for +x6: U32
  for h1: {Co.hexd(a1) == Some{x1} : Maybe<&2, U32>}
  for h2: {Co.hexd(a2) == Some{x2} : Maybe<&2, U32>}
  for h3: {Co.hexd(a3) == Some{x3} : Maybe<&2, U32>}
  for h4: {Co.hexd(a4) == Some{x4} : Maybe<&2, U32>}
  for h5: {Co.hexd(a5) == Some{x5} : Maybe<&2, U32>}
  for h6: {Co.hexd(a6) == Some{x6} : Maybe<&2, U32>}
  {Co.hex(SCon{'#', SCon{a1, SCon{a2, SCon{a3, SCon{a4, SCon{a5, SCon{a6, SNil{}}}}}}}}) == Some{Co.Rgb{(x1 * 16 + x2 : U32), (x3 * 16 + x4 : U32), (x5 * 16 + x6 : U32)}} : Maybe<&2, Co.Rgb>}

law theme_hex_shape:
  for +s: String
  for +c: Co.Rgb
  for h: {Co.hex(s) == Some{c} : Maybe<&2, Co.Rgb>}
  {th.sharp7(s) == True{} : Bool}

def th.all_some(ms: List<&2, Maybe<&2, U32>>) -> Bool:
  match ms:
    case Nil{}:
      True{}
    case m <> t:
      match m:
        case None{}:
          False{}
        case Some{x}:
          th.all_some(t)

law theme_hex_digits_only:
  for +a1: Char
  for +a2: Char
  for +a3: Char
  for +a4: Char
  for +a5: Char
  for +a6: Char
  for +c: Co.Rgb
  for h: {Co.hex(SCon{'#', SCon{a1, SCon{a2, SCon{a3, SCon{a4, SCon{a5, SCon{a6, SNil{}}}}}}}}) == Some{c} : Maybe<&2, Co.Rgb>}
  {th.all_some([Co.hexd(a1), Co.hexd(a2), Co.hexd(a3), Co.hexd(a4), Co.hexd(a5), Co.hexd(a6)]) == True{} : Bool}

law theme_num_bytes:
  {th.nums(128n, 0) == True{} : Bool}

law theme_num_bytes_128:
  {th.nums(128n, 128) == True{} : Bool}

law theme_num_example:
  {[Co.num("256"), Co.num("-1"), Co.num("1.5"), Co.num("007"), Co.num(""), Co.num("1000"), Co.num("1e2"), Co.num("255"), Co.num("0")] == [None{}, None{}, None{}, None{}, None{}, None{}, None{}, Some{255}, Some{0}] : List<&2, Maybe<&2, U32>>}

law theme_num_digits_example:
  {[Co.num("/"), Co.num(":"), Co.num("/0"), Co.num(":0"), Co.num("1/"), Co.num("1:"), Co.num("/00"), Co.num(":00"), Co.num("1/0"), Co.num("1:0"), Co.num("10/"), Co.num("10:"), Co.num("01"), Co.num("+1"), Co.num(" 1"), Co.num("1 ")] == [None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}, None{}] : List<&2, Maybe<&2, U32>>}

law theme_to256_palette_16:
  {th.fixed(60n, 16) == True{} : Bool}

law theme_to256_palette_76:
  {th.fixed(60n, 76) == True{} : Bool}

law theme_to256_palette_136:
  {th.fixed(60n, 136) == True{} : Bool}

law theme_to256_palette_196:
  {th.fixed(60n, 196) == True{} : Bool}

law theme_contrast_example:
  {[Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 9, 2), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{0, 0, 0}, 3, 1), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 3, 1)] == [True{}, True{}, False{}] : List<&2, Bool>}
