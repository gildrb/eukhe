import Base
import ../../bend/refine_plan.bend as Rp

type RsMode is Data:
  RsOut{}
  RsStr{}
  RsEsc{}

def rs_lex.next(m: RsMode, bs: Bool, q: Bool) -> RsMode:
  match m:
    case RsOut{}:
      match q:
        case True{}:
          RsStr{}
        case False{}:
          RsOut{}
    case RsStr{}:
      match bs:
        case True{}:
          RsEsc{}
        case False{}:
          match q:
            case True{}:
              RsOut{}
            case False{}:
              RsStr{}
    case RsEsc{}:
      RsStr{}

def rs_lex.kept(m: RsMode, q: Bool) -> Bool:
  match m:
    case RsOut{}:
      Bool.not(q)
    case RsStr{}:
      False{}
    case RsEsc{}:
      False{}

def rs_lex.inside(m: RsMode) -> Bool:
  match m:
    case RsOut{}:
      False{}
    case RsStr{}:
      True{}
    case RsEsc{}:
      True{}

type RsLex is Data:
  RsLex{out: String, open: Bool}

def rs_lex.keep(k: Bool, c: Char, l: RsLex) -> RsLex:
  match k:
    case True{}:
      match l:
        case RsLex{o, op}:
          RsLex{SCon{c, o}, op}
    case False{}:
      l

def rs_lex(s: String, +m: RsMode) -> RsLex:
  match s:
    case SNil{}:
      RsLex{SNil{}, rs_lex.inside(m)}
    case SCon{+c, t}:
      +q = Char.is_eq(c, '"')
      rs_lex.keep(rs_lex.kept(m, q), c, rs_lex(t, rs_lex.next(m, Char.is_eq(c, '\\'), q)))

def rs_count.at(hit: Bool, r: Nat) -> Nat:
  match hit:
    case True{}:
      1n+r
    case False{}:
      r

def rs_count(s: String, +a: Char, +b: Char) -> Nat:
  match s:
    case SNil{}:
      0n
    case SCon{+c, t}:
      rs_count.at(Bool.or(Char.is_eq(c, a), Char.is_eq(c, b)), rs_count(t, a, b))

def rs_cut(l: RsLex) -> Bool:
  match l:
    case RsLex{+o, op}:
      Bool.or(op, Nat.is_gt(rs_count(o, '{', '['), rs_count(o, '}', ']')))

def rs_incomplete(text: String) -> Bool:
  rs_cut(rs_lex(text, RsOut{}))

def rs_reserve(sys: Nat) -> Nat:
  Nat.add(sys, 1024n)

def rs_fits(w: Rp.Win, +plen: Nat) -> Bool:
  match w:
    case Rp.Win{+cw, mx, res, sys}:
      +x = Nat.add(rs_reserve(sys), plen)
      Bool.or(Nat.is_le(Nat.add(x, mx), cw), Bool.or(Nat.is_le(Nat.add(x, res), cw), Nat.is_le(Nat.add(x, Nat.div(cw, 2n)), cw)))

def rs_mid(+lo: Nat, +hi: Nat, +m: Nat) -> Bool:
  Bool.or(Nat.is_eq(Nat.add(m, m), Nat.add(lo, hi)), Nat.is_eq(Nat.add(m, m), 1n+Nat.add(lo, hi)))

def rs_room(w: Rp.Win, +plen: Nat, +m: Nat) -> Bool:
  match w:
    case Rp.Win{+cw, +mx, res, sys}:
      +x = Nat.add(rs_reserve(sys), plen)
      Bool.and(Nat.is_lt(0n, m), Bool.and(Nat.is_le(m, mx), Bool.and(Nat.is_le(Nat.add(x, m), cw), Bool.or(Nat.is_eq(m, mx), Nat.is_eq(Nat.add(x, m), cw)))))

def rs_no_room(w: Rp.Win, +plen: Nat) -> Bool:
  match w:
    case Rp.Win{cw, mx, res, sys}:
      Bool.or(Nat.is_eq(mx, 0n), Nat.is_le(cw, Nat.add(rs_reserve(sys), plen)))

law refine_plan_incomplete_lex:
  for +text: String
  {Rp.incomplete(text) == rs_incomplete(text) : Bool}

law refine_plan_fit_final_room:
  for +w: Rp.Win
  for conv: Nat
  for +plen: Nat
  for +m: Nat
  for ok: {rs_room(w, plen, m) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SFinal{}, plen) == Rp.TOk{m} : Rp.Step}

law refine_plan_fit_final_no_room:
  for +w: Rp.Win
  for conv: Nat
  for +plen: Nat
  for no: {rs_no_room(w, plen) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SFinal{}, plen) == Rp.TNo{"Refinement prompt leaves no room for output in the model's context window; retry with a smaller request."} : Rp.Step}

law refine_plan_fit_full_keeps:
  for +w: Rp.Win
  for +conv: Nat
  for +plen: Nat
  for keep: {Bool.or(rs_fits(w, plen), Nat.is_eq(conv, 0n)) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SFull{}, plen) == Rp.fit(w, conv, Rp.SFinal{}, plen) : Rp.Step}

law refine_plan_fit_full_trims:
  for +w: Rp.Win
  for +conv: Nat
  for +plen: Nat
  for +m: Nat
  for over: {rs_fits(w, plen) == False{} : Bool}
  for some: {Nat.is_eq(conv, 0n) == False{} : Bool}
  for mid: {rs_mid(0n, conv, m) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SFull{}, plen) == Rp.TTry{m, Rp.SProbe{0n, conv, m}} : Rp.Step}

law refine_plan_fit_probe_up:
  for +w: Rp.Win
  for conv: Nat
  for lo: Nat
  for +hi: Nat
  for +len: Nat
  for +plen: Nat
  for +m: Nat
  for fits: {rs_fits(w, plen) == True{} : Bool}
  for more: {Nat.is_lt(len, hi) == True{} : Bool}
  for mid: {rs_mid(len, hi, m) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SProbe{lo, hi, len}, plen) == Rp.TTry{m, Rp.SProbe{len, hi, m}} : Rp.Step}

law refine_plan_fit_probe_up_last:
  for +w: Rp.Win
  for conv: Nat
  for lo: Nat
  for +hi: Nat
  for +len: Nat
  for +plen: Nat
  for fits: {rs_fits(w, plen) == True{} : Bool}
  for last: {Nat.is_lt(len, hi) == False{} : Bool}
  {Rp.fit(w, conv, Rp.SProbe{lo, hi, len}, plen) == Rp.TTry{len, Rp.SFinal{}} : Rp.Step}

law refine_plan_fit_probe_down:
  for +w: Rp.Win
  for conv: Nat
  for +lo: Nat
  for hi: Nat
  for +len: Nat
  for +plen: Nat
  for +m: Nat
  for over: {rs_fits(w, plen) == False{} : Bool}
  for more: {Nat.is_lt(lo, Nat.sub(len, 1n)) == True{} : Bool}
  for mid: {rs_mid(lo, Nat.sub(len, 1n), m) == True{} : Bool}
  {Rp.fit(w, conv, Rp.SProbe{lo, hi, len}, plen) == Rp.TTry{m, Rp.SProbe{lo, Nat.sub(len, 1n), m}} : Rp.Step}

law refine_plan_fit_probe_down_last:
  for +w: Rp.Win
  for conv: Nat
  for +lo: Nat
  for hi: Nat
  for +len: Nat
  for +plen: Nat
  for over: {rs_fits(w, plen) == False{} : Bool}
  for last: {Nat.is_lt(lo, Nat.sub(len, 1n)) == False{} : Bool}
  {Rp.fit(w, conv, Rp.SProbe{lo, hi, len}, plen) == Rp.TTry{lo, Rp.SFinal{}} : Rp.Step}
