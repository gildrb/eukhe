import Base
import ../../bend/color.bend as Co
import ../../bend/ffi_color.bend as FCo

def th.rises(k: Nat, +c: U32) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(U32.is_lt(Co.lin(c), Co.lin((c + 1 : U32))), th.rises(p, (c + 1 : U32)))

law color_lin_rises:
  {th.rises(255n, 0) == True{} : Bool}

law color_lin_example:
  {[Co.lin(0), Co.lin(1), Co.lin(10), Co.lin(11), Co.lin(50), Co.lin(100), Co.lin(128), Co.lin(200), Co.lin(254), Co.lin(255)] == [0, 3, 30, 33, 319, 1274, 2159, 5776, 9911, 10000] : List<&2, U32>}

law color_light_example:
  {[Co.light(Co.Rgb{187, 187, 187}), Co.light(Co.Rgb{188, 188, 188}), Co.light(Co.Rgb{255, 255, 255}), Co.light(Co.Rgb{0, 0, 0}), Co.light(Co.Rgb{0, 0, 255}), Co.light(Co.Rgb{0, 255, 0})] == [False{}, True{}, True{}, False{}, False{}, True{}] : List<&2, Bool>}

def th.lin_spec() -> List<&2, U32>:
  [0, 3, 6, 9, 12, 15, 18, 21, 24, 27, 30, 33, 37, 40, 44, 48, 52, 56, 60, 65, 70, 75, 80, 86, 91, 97, 103, 110, 116, 123, 130, 137, 144, 152, 160, 168, 176, 185, 194, 203, 212, 222, 232, 242, 252, 262, 273, 284, 296, 307, 319, 331, 343, 356, 369, 382, 395, 409, 423, 437, 452, 467, 482, 497, 513, 529, 545, 561, 578, 595, 612, 630, 648, 666, 685, 704, 723, 742, 762, 782, 802, 823, 844, 865, 887, 908, 931, 953, 976, 999, 1022, 1046, 1070, 1095, 1119, 1144, 1170, 1195, 1221, 1248, 1274, 1301, 1329, 1356, 1384, 1413, 1441, 1470, 1500, 1529, 1559, 1590, 1620, 1651, 1683, 1714, 1746, 1779, 1812, 1845, 1878, 1912, 1946, 1981, 2016, 2051, 2086, 2122, 2159, 2195, 2232, 2270, 2307, 2346, 2384, 2423, 2462, 2502, 2542, 2582, 2623, 2664, 2705, 2747, 2789, 2831, 2874, 2918, 2961, 3005, 3050, 3095, 3140, 3185, 3231, 3278, 3325, 3372, 3419, 3467, 3515, 3564, 3613, 3663, 3712, 3763, 3813, 3864, 3916, 3968, 4020, 4072, 4125, 4179, 4233, 4287, 4342, 4397, 4452, 4508, 4564, 4621, 4678, 4735, 4793, 4851, 4910, 4969, 5029, 5089, 5149, 5210, 5271, 5333, 5395, 5457, 5520, 5583, 5647, 5711, 5776, 5841, 5906, 5972, 6038, 6105, 6172, 6240, 6308, 6376, 6445, 6514, 6584, 6654, 6724, 6795, 6867, 6939, 7011, 7084, 7157, 7231, 7305, 7379, 7454, 7529, 7605, 7682, 7758, 7835, 7913, 7991, 8070, 8148, 8228, 8308, 8388, 8469, 8550, 8632, 8714, 8796, 8879, 8963, 9047, 9131, 9216, 9301, 9387, 9473, 9560, 9647, 9734, 9823, 9911, 10000]

def th.lins(k: Nat, +c: U32) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(U32.is_eq(Co.lin(c), Maybe.default(&2, U32, List.get(&2, U32, th.lin_spec(), U32.to_nat(c)), 0)), th.lins(p, (c + 1 : U32)))

law color_lin_low:
  {th.lins(128n, 0) == True{} : Bool}

law color_lin_high:
  {th.lins(128n, 128) == True{} : Bool}

def th.lum(c: Co.Rgb) -> U32:
  match c:
    case Co.Rgb{r, g, b}:
      (2126 * Co.lin(r) + 7152 * Co.lin(g) + 722 * Co.lin(b) : U32)

law color_light_rises:
  for +a: Co.Rgb
  for +b: Co.Rgb
  for le: {U32.is_le(Co.lum(a), Co.lum(b)) == True{} : Bool}
  for la: {Co.light(a) == True{} : Bool}
  {Co.light(b) == True{} : Bool}

law color_light_edge_example:
  {[Co.lum(Co.Rgb{223, 177, 169}), Co.lum(Co.Rgb{78, 213, 93})] == [49999994, 50000010] : List<&2, U32>} & {[Co.light(Co.Rgb{223, 177, 169}), Co.light(Co.Rgb{78, 213, 93})] == [False{}, True{}] : List<&2, Bool>}

law color_light_orange_example:
  {Co.light(Co.Rgb{255, 165, 0}) == False{} : Bool}

law color_lum_grey:
  for +c: U32
  {Co.lum(Co.Rgb{c, c, c}) == (10000 * Co.lin(c) : U32) : U32}

law color_lum_order:
  for +c: U32
  {Bool.and(U32.is_le(Co.lum(Co.Rgb{0, 0, c}), Co.lum(Co.Rgb{c, 0, 0})), U32.is_le(Co.lum(Co.Rgb{c, 0, 0}), Co.lum(Co.Rgb{0, c, 0}))) == True{} : Bool}

law color_lum_rises:
  for +r: U32
  for +g: U32
  for +b: U32
  for +r2: U32
  for +g2: U32
  for +b2: U32
  for hr: {U32.is_le(Co.lin(r), Co.lin(r2)) == True{} : Bool}
  for hg: {U32.is_le(Co.lin(g), Co.lin(g2)) == True{} : Bool}
  for hb: {U32.is_le(Co.lin(b), Co.lin(b2)) == True{} : Bool}
  {U32.is_le(Co.lum(Co.Rgb{r, g, b}), Co.lum(Co.Rgb{r2, g2, b2})) == True{} : Bool}

law color_lum_weights:
  for +r: U32
  for +g: U32
  for +b: U32
  {Nat.mul(U32.to_nat(Co.lum(Co.Rgb{r, g, b})), 10000n) == Nat.add(Nat.add(Nat.mul(U32.to_nat(Co.lum(Co.Rgb{r, r, r})), 2126n), Nat.mul(U32.to_nat(Co.lum(Co.Rgb{g, g, g})), 7152n)), Nat.mul(U32.to_nat(Co.lum(Co.Rgb{b, b, b})), 722n)) : Nat}

law color_lum_wcag_example:
  {[Co.lum(Co.Rgb{255, 0, 0}), Co.lum(Co.Rgb{0, 255, 0}), Co.lum(Co.Rgb{0, 0, 255})] == [21260000, 71520000, 7220000] : List<&2, U32>} & {[Bool.and(U32.is_le(21581050, Co.lum(Co.Rgb{128, 128, 128})), U32.is_le(Co.lum(Co.Rgb{128, 128, 128}), 21591050)), Bool.and(U32.is_le(12501457, Co.lum(Co.Rgb{51, 102, 153})), U32.is_le(Co.lum(Co.Rgb{51, 102, 153}), 12511457)), Bool.and(U32.is_le(48165267, Co.lum(Co.Rgb{255, 165, 0})), U32.is_le(Co.lum(Co.Rgb{255, 165, 0}), 48175267))] == [True{}, True{}, True{}] : List<&2, Bool>}

law color_contrast_wcag_example:
  {[Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 21, 1), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{0, 0, 0}, 21, 1), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 2100001, 100000), Co.contrast_ge(Co.Rgb{118, 118, 118}, Co.Rgb{255, 255, 255}, 9, 2), Co.contrast_ge(Co.Rgb{119, 119, 119}, Co.Rgb{255, 255, 255}, 9, 2)] == [True{}, True{}, False{}, True{}, False{}] : List<&2, Bool>}

law color_flare_example:
  {[Co.lum(Co.Rgb{0, 0, 0}), Co.lum(Co.Rgb{255, 255, 255}), Co.lum(Co.Rgb{128, 64, 200}), (Co.lum(Co.Rgb{0, 0, 0}) + Co.flare() : U32), (Co.lum(Co.Rgb{255, 255, 255}) + Co.flare() : U32), (Co.lum(Co.Rgb{128, 64, 200}) + Co.flare() : U32)] == [0, 100000000, 12429282, 5000000, 105000000, 17429282] : List<&2, U32>}

def th.absd.if(ge: Bool, +a: U32, +b: U32) -> U32:
  match ge:
    case True{}:
      (a - b : U32)
    case False{}:
      (b - a : U32)

def th.absd(+a: U32, +b: U32) -> U32:
  th.absd.if(U32.is_ge(a, b), a, b)

def th.farther(+v: U32, +x: U32, ys: List<&2, U32>) -> Bool:
  match ys:
    case Nil{}:
      True{}
    case y <> t:
      Bool.and(U32.is_lt(th.absd(v, x), th.absd(v, y)), th.farther(v, x, t))

def th.as_far(+v: U32, +x: U32, ys: List<&2, U32>) -> Bool:
  match ys:
    case Nil{}:
      True{}
    case y <> t:
      Bool.and(U32.is_le(th.absd(v, x), th.absd(v, y)), th.as_far(v, x, t))

def th.index(xs: List<&2, U32>, at: U32) -> U32:
  match xs:
    case Nil{}:
      at
    case x <> t:
      th.index(t, (at + 1 : U32))

law color_near_first_nearest:
  for +v: U32
  for +pre: List<&2, U32>
  for +x: U32
  for +post: List<&2, U32>
  for far: {th.farther(v, x, pre) == True{} : Bool}
  for rest: {th.as_far(v, x, post) == True{} : Bool}
  {Co.near(v, List.append(&2, U32, pre, x <> post)) == th.index(pre, 0) : U32}

law color_dist_symmetric:
  for +a: Co.Rgb
  for +b: Co.Rgb
  {Co.dist(a, b) == Co.dist(b, a) : U32}

law color_dist_example:
  {[Co.dist(Co.Rgb{1, 0, 0}, Co.Rgb{0, 0, 0}), Co.dist(Co.Rgb{0, 1, 0}, Co.Rgb{0, 0, 0}), Co.dist(Co.Rgb{0, 0, 1}, Co.Rgb{0, 0, 0}), Co.dist(Co.Rgb{0, 0, 0}, Co.Rgb{1, 0, 0}), Co.dist(Co.Rgb{0, 0, 0}, Co.Rgb{0, 1, 0}), Co.dist(Co.Rgb{0, 0, 0}, Co.Rgb{0, 0, 1}), Co.dist(Co.Rgb{3, 0, 0}, Co.Rgb{0, 0, 0}), Co.dist(Co.Rgb{10, 20, 30}, Co.Rgb{10, 23, 30}), Co.dist(Co.Rgb{10, 20, 33}, Co.Rgb{10, 20, 30}), Co.dist(Co.Rgb{1, 2, 3}, Co.Rgb{0, 0, 0}), Co.dist(Co.Rgb{7, 8, 9}, Co.Rgb{7, 8, 9})] == [299, 587, 114, 299, 587, 114, 2691, 5283, 1026, 3673, 0] : List<&2, U32>}

def th.gray_slots(n: Nat, +k: U32) -> Bool:
  match n:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(Bool.and(Co.eq(Co.ansi256((232 + k : U32)), Co.Rgb{Co.at(Co.grays(), k), Co.at(Co.grays(), k), Co.at(Co.grays(), k)}), U32.is_eq(Co.at(Co.gray.targets(), k), (299 * Co.at(Co.grays(), k) + 587 * Co.at(Co.grays(), k) + 114 * Co.at(Co.grays(), k) : U32))), th.gray_slots(p, (k + 1 : U32)))

law color_gray_slots:
  {th.gray_slots(24n, 0) == True{} : Bool}

law color_to256_example:
  {[Co.to256(Co.Rgb{250, 0, 0}), Co.to256(Co.Rgb{160, 155, 164}), Co.to256(Co.Rgb{255, 255, 255})] == [196, 247, 231] : List<&2, U32>} & {FCo.ffi("0,1,250,0,0,") == "1,196," : String}

law color_to256_edges_example:
  {[Co.to256(Co.Rgb{115, 0, 0}), Co.to256(Co.Rgb{4, 4, 4}), Co.to256(Co.Rgb{13, 13, 13}), Co.to256(Co.Rgb{15, 12, 13}), Co.to256(Co.Rgb{160, 154, 164})] == [52, 16, 232, 233, 139] : List<&2, U32>}

def th.ratio.if(lt: Bool, +la: U32, +lb: U32, +num: U32, +den: U32) -> Bool:
  match lt:
    case True{}:
      U32.is_le(((la + 5000000) * num : U32), ((lb + 5000000) * den : U32))
    case False{}:
      U32.is_le(((lb + 5000000) * num : U32), ((la + 5000000) * den : U32))

def th.contrast(+a: Co.Rgb, +b: Co.Rgb, +num: U32, +den: U32) -> Bool:
  th.ratio.if(U32.is_lt(th.lum(a), th.lum(b)), th.lum(a), th.lum(b), num, den)

law color_contrast_spec:
  for +a: Co.Rgb
  for +b: Co.Rgb
  for +num: U32
  for +den: U32
  for small: {Bool.and(U32.is_le(num, 40), U32.is_le(den, 40)) == True{} : Bool}
  {Co.contrast_ge(a, b, num, den) == th.contrast(a, b, num, den) : Bool}

law color_contrast_no_wrap_example:
  {[Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 45, 10), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 41, 40), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 40, 40), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 41, 40), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 4200000000, 200000000), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 4200000001, 200000000)] == [False{}, False{}, True{}, True{}, True{}, False{}] : List<&2, Bool>}

def th.exact.if(lt: Bool, +la: U32, +lb: U32, +num: U32, +den: U32) -> Bool:
  match lt:
    case True{}:
      Nat.is_le(Nat.mul(U32.to_nat((la + 5000000 : U32)), U32.to_nat(num)), Nat.mul(U32.to_nat((lb + 5000000 : U32)), U32.to_nat(den)))
    case False{}:
      Nat.is_le(Nat.mul(U32.to_nat((lb + 5000000 : U32)), U32.to_nat(num)), Nat.mul(U32.to_nat((la + 5000000 : U32)), U32.to_nat(den)))

def th.contrast_exact(+a: Co.Rgb, +b: Co.Rgb, +num: U32, +den: U32) -> Bool:
  th.exact.if(U32.is_lt(th.lum(a), th.lum(b)), th.lum(a), th.lum(b), num, den)

law color_contrast_exact_wide:
  for +a: Co.Rgb
  for +b: Co.Rgb
  for +num: U32
  for +den: U32
  for wide: {Bool.and(U32.is_le(num, 40), U32.is_le(den, 40)) == False{} : Bool}
  {Co.contrast_ge(a, b, num, den) == th.contrast_exact(a, b, num, den) : Bool}

law color_contrast_carry_example:
  {[Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 65536, 65537), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 65536, 65536), Co.contrast_ge(Co.Rgb{255, 255, 255}, Co.Rgb{255, 255, 255}, 65537, 65536), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 1376256, 65536), Co.contrast_ge(Co.Rgb{0, 0, 0}, Co.Rgb{255, 255, 255}, 1376257, 65536)] == [True{}, True{}, False{}, True{}, False{}] : List<&2, Bool>}

law color_hex_letters_example:
  {[Co.hex("#hhhhhh"), Co.hex("#GGGGGG")] == [None{}, None{}] : List<&2, Maybe<&2, Co.Rgb>>}

law color_eq_same:
  for +a: Co.Rgb
  {Co.eq(a, a) == True{} : Bool}

law color_eq_sound:
  for +a: Co.Rgb
  for +b: Co.Rgb
  for same: {Co.eq(a, b) == True{} : Bool}
  {a == b : Co.Rgb}

law color_past_255_example:
  {[Co.lin(384), Co.lin(128)] == [2159, 2159] : List<&2, U32>} & {Co.ansi256(256) == Co.Rgb{248, 248, 248} : Co.Rgb}

def th.ansi16() -> List<&2, Co.Rgb>:
  [Co.Rgb{0, 0, 0}, Co.Rgb{128, 0, 0}, Co.Rgb{0, 128, 0}, Co.Rgb{128, 128, 0}, Co.Rgb{0, 0, 128}, Co.Rgb{128, 0, 128}, Co.Rgb{0, 128, 128}, Co.Rgb{192, 192, 192}, Co.Rgb{128, 128, 128}, Co.Rgb{255, 0, 0}, Co.Rgb{0, 255, 0}, Co.Rgb{255, 255, 0}, Co.Rgb{0, 0, 255}, Co.Rgb{255, 0, 255}, Co.Rgb{0, 255, 255}, Co.Rgb{255, 255, 255}]

def th.level.if(zero: Bool, +n: U32) -> U32:
  match zero:
    case True{}:
      0
    case False{}:
      (55 + 40 * n : U32)

def th.level(+n: U32) -> U32:
  th.level.if(U32.is_zero(n), n)

def th.ansi.if(low: Bool, cube: Bool, +i: U32) -> Co.Rgb:
  match low:
    case True{}:
      Maybe.default(&2, Co.Rgb, List.get(&2, Co.Rgb, th.ansi16(), U32.to_nat(i)), Co.Rgb{0, 0, 0})
    case False{}:
      match cube:
        case True{}:
          Co.Rgb{th.level(U32.div((i - 16 : U32), 36)), th.level(U32.mod(U32.div((i - 16 : U32), 6), 6)), th.level(U32.mod((i - 16 : U32), 6))}
        case False{}:
          Co.Rgb{(8 + 10 * (i - 232) : U32), (8 + 10 * (i - 232) : U32), (8 + 10 * (i - 232) : U32)}

def th.ansi(+i: U32) -> Co.Rgb:
  th.ansi.if(U32.is_lt(i, 16), U32.is_lt(i, 232), i)

def th.ansi_ok(k: Nat, +i: U32) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n+p:
      Bool.and(Co.eq(Co.ansi256(i), th.ansi(i)), th.ansi_ok(p, (i + 1 : U32)))

law color_ansi256_low:
  {th.ansi_ok(128n, 0) == True{} : Bool}

law color_ansi256_high:
  {th.ansi_ok(128n, 128) == True{} : Bool}
