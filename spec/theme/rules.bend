import Base
import ../../bend/color.bend as Co
import ../../bend/theme/file.bend as TFile
import ../../bend/theme/bundled.bend as TBundled

def get(xs: List<&2, Co.Rgb>, k: Nat) -> Co.Rgb:
  match xs k:
    case Nil{} _:
      Co.Rgb{0, 0, 0}
    case Con{x, t} 0n:
      x
    case Con{x, t} 1n+p:
      get(t, p)

def meets(+xs: List<&2, Co.Rgb>, p: TBundled.Duo) -> Bool:
  match p:
    case TBundled.Duo{fg, bg, num, den}:
      Co.contrast_ge(get(xs, fg), get(xs, bg), num, den)

def all_meet(+xs: List<&2, Co.Rgb>, ps: List<&2, TBundled.Duo>) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case Con{p, rest}:
      Bool.and(meets(xs, p), all_meet(xs, rest))

def pairs() -> List<&2, TBundled.Duo>:
  [TBundled.Duo{9n, 57n, 9, 2}, TBundled.Duo{58n, 57n, 9, 2}, TBundled.Duo{18n, 57n, 9, 2}, TBundled.Duo{7n, 57n, 9, 2},
  TBundled.Duo{8n, 57n, 9, 2}, TBundled.Duo{10n, 57n, 9, 2}, TBundled.Duo{16n, 57n, 9, 2}, TBundled.Duo{17n, 57n, 9, 2},
  TBundled.Duo{19n, 57n, 9, 2}, TBundled.Duo{20n, 57n, 9, 2}, TBundled.Duo{21n, 57n, 9, 2}, TBundled.Duo{22n, 57n, 9, 2},
  TBundled.Duo{23n, 57n, 9, 2}, TBundled.Duo{25n, 57n, 9, 2}, TBundled.Duo{28n, 57n, 9, 2}, TBundled.Duo{4n, 57n, 9, 2},
  TBundled.Duo{5n, 57n, 9, 2}, TBundled.Duo{6n, 57n, 9, 2}, TBundled.Duo{0n, 57n, 9, 2}, TBundled.Duo{13n, 57n, 9, 2},
  TBundled.Duo{14n, 57n, 9, 2}, TBundled.Duo{15n, 57n, 9, 2}, TBundled.Duo{29n, 57n, 9, 2}, TBundled.Duo{30n, 57n, 9, 2},
  TBundled.Duo{31n, 57n, 9, 2}, TBundled.Duo{32n, 57n, 9, 2}, TBundled.Duo{33n, 57n, 9, 2}, TBundled.Duo{34n, 57n, 9, 2},
  TBundled.Duo{35n, 57n, 9, 2}, TBundled.Duo{36n, 57n, 9, 2}, TBundled.Duo{37n, 57n, 9, 2}, TBundled.Duo{38n, 57n, 9, 2},
  TBundled.Duo{39n, 57n, 9, 2}, TBundled.Duo{40n, 57n, 9, 2}, TBundled.Duo{41n, 57n, 9, 2}, TBundled.Duo{44n, 57n, 9, 2},
  TBundled.Duo{11n, 49n, 9, 2}, TBundled.Duo{12n, 50n, 9, 2}, TBundled.Duo{1n, 57n, 3, 1}, TBundled.Duo{2n, 57n, 3, 1},
  TBundled.Duo{3n, 57n, 3, 1}, TBundled.Duo{24n, 57n, 3, 1}, TBundled.Duo{26n, 57n, 3, 1}, TBundled.Duo{27n, 57n, 3, 1},
  TBundled.Duo{42n, 57n, 3, 1}, TBundled.Duo{43n, 57n, 3, 1}, TBundled.Duo{47n, 57n, 3, 1}]

def legible(+xs: List<&2, Co.Rgb>) -> Bool:
  all_meet(xs, pairs())

def notin(+x: U32, ys: List<&2, U32>) -> Bool:
  match ys:
    case Nil{}:
      True{}
    case Con{y, rest}:
      Bool.and(Bool.not(U32.is_eq(x, y)), notin(x, rest))

def distinct(xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case Con{+x, +rest}:
      Bool.and(notin(x, rest), distinct(rest))

def idxs(xs: List<&2, Co.Rgb>) -> List<&2, U32>:
  match xs:
    case Nil{}:
      Nil{}
    case Con{x, rest}:
      Co.to256(x) <> idxs(rest)

def status_distinct(+xs: List<&2, Co.Rgb>) -> Bool:
  distinct(idxs([get(xs, 0n), get(xs, 4n), get(xs, 6n), get(xs, 5n)]))
