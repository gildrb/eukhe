import Base
import ../bend/facts.bend as Fx
import ../bend/ffi_model_facts.bend as FMF
import ../bend/infer.bend as If
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def mf.ans(a: If.Ans, rest: String) -> String:
  match a:
    case If.Known{v}:
      Wr.put_nat(0n, Wr.put_nat(v, rest))
    case If.Unknown{}:
      Wr.put_nat(1n, rest)

def mf.mbool(m: Maybe<&2, Bool>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{b}:
      Wr.put_nat(1n, Wr.put_bool(b, rest))

def mf.ent(e: Maybe<&2, Maybe<&2, Nat>>, rest: String) -> String:
  match e:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{w}:
      match w:
        case None{}:
          Wr.put_nat(1n, Wr.put_nat(0n, rest))
        case Some{v}:
          Wr.put_nat(1n, Wr.put_nat(1n, Wr.put_nat(v, rest)))

def mf.elv(l: Fx.ELv, rest: String) -> String:
  match l:
    case Fx.EMinimal{}:
      Wr.put_nat(0n, rest)
    case Fx.ELow{}:
      Wr.put_nat(1n, rest)
    case Fx.EMedium{}:
      Wr.put_nat(2n, rest)
    case Fx.EHigh{}:
      Wr.put_nat(3n, rest)
    case Fx.EXhigh{}:
      Wr.put_nat(4n, rest)
    case Fx.EMax{}:
      Wr.put_nat(5n, rest)

def mf.map(m: Fx.EMap, rest: String) -> String:
  match m:
    case Fx.EMap{mi, lo, me, hi, xh, mx}:
      mf.ent(mi, mf.ent(lo, mf.ent(me, mf.ent(hi, mf.ent(xh, mf.ent(mx, rest))))))

def mf.mnat(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{k}:
      Wr.put_nat(1n, Wr.put_nat(k, rest))

def mf.row(r: Fx.PRow, rest: String) -> String:
  match r:
    case Fx.PRow{m, t, k}:
      mf.mnat(m, Wr.put_nat(t, Wr.put_nat(k, rest)))

def mf.items(rows: List<&2, Fx.PRow>, rest: String) -> String:
  match rows:
    case Nil{}:
      rest
    case r <> more:
      mf.row(r, mf.items(more, rest))

def spell_flag(a: If.Ans, d: Bool) -> String:
  Wr.put_nat(0n, mf.ans(a, Wr.put_bool(d, "")))

def spell_adaptive(c: Maybe<&2, Bool>, a: If.Ans) -> String:
  Wr.put_nat(1n, mf.mbool(c, mf.ans(a, "")))

def spell_effort(m: Fx.EMap, l: Fx.ELv) -> String:
  Wr.put_nat(2n, mf.map(m, mf.elv(l, "")))

def spell_price(+rows: List<&2, Fx.PRow>, m: Nat, t: Nat) -> String:
  Wr.put_nat(3n, Wr.put_nat(List.length(&2, Fx.PRow, rows), mf.items(rows, Wr.put_nat(m, Wr.put_nat(t, "")))))

def mf.shape(s: Maybe<&2, Fx.Shape>, rest: String) -> String:
  match s:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      match x:
        case Fx.SClaude{}:
          Wr.put_nat(1n, rest)
        case Fx.SGpt{}:
          Wr.put_nat(2n, rest)

def spell_reasoning(s: Maybe<&2, Fx.Shape>, e: Maybe<&2, Maybe<&2, Nat>>, l: Fx.ELv) -> String:
  Wr.put_nat(4n, mf.shape(s, mf.ent(e, mf.elv(l, ""))))

def mf.rfields(f: Fx.RFields) -> String:
  match f:
    case Fx.RThinking{}:
      Wr.put_nat(1n, "")
    case Fx.RNested{e}:
      Wr.put_nat(2n, Wr.put_nat(e, ""))

def mf.ans_fits(a: If.Ans) -> Bool:
  match a:
    case If.Known{v}:
      LawsBase.wire_fits(v)
    case If.Unknown{}:
      True{}

def mf.ent_fits(e: Maybe<&2, Maybe<&2, Nat>>) -> Bool:
  match e:
    case None{}:
      True{}
    case Some{w}:
      LawsBase.wire_mfits(w)

def mf.map_fits(m: Fx.EMap) -> Bool:
  match m:
    case Fx.EMap{mi, lo, me, hi, xh, mx}:
      Bool.and(mf.ent_fits(mi), Bool.and(mf.ent_fits(lo), Bool.and(mf.ent_fits(me), Bool.and(mf.ent_fits(hi), Bool.and(mf.ent_fits(xh), mf.ent_fits(mx))))))

def mf.rows_fit(rows: List<&2, Fx.PRow>) -> Bool:
  match rows:
    case Nil{}:
      True{}
    case r <> more:
      match r:
        case Fx.PRow{m, t, k}:
          Bool.and(LawsBase.wire_mfits(m), Bool.and(LawsBase.wire_fits(t), Bool.and(LawsBase.wire_fits(k), mf.rows_fit(more))))

def mf.price_fits(+rows: List<&2, Fx.PRow>, m: Nat, t: Nat) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Fx.PRow, rows)), Bool.and(mf.rows_fit(rows), Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(t))))

def mf.spell(q: FMF.Req) -> String:
  match q:
    case FMF.QFlag{a, d}:
      spell_flag(a, d)
    case FMF.QAdaptive{c, a}:
      spell_adaptive(c, a)
    case FMF.QEffort{m, l}:
      spell_effort(m, l)
    case FMF.QPrice{rows, m, t}:
      spell_price(rows, m, t)
    case FMF.QReasoning{x, e, l}:
      spell_reasoning(x, e, l)

def mf.fits(q: FMF.Req) -> Bool:
  match q:
    case FMF.QFlag{a, d}:
      mf.ans_fits(a)
    case FMF.QAdaptive{c, a}:
      mf.ans_fits(a)
    case FMF.QEffort{m, l}:
      mf.map_fits(m)
    case FMF.QPrice{rows, m, t}:
      mf.price_fits(rows, m, t)
    case FMF.QReasoning{x, e, l}:
      mf.ent_fits(e)

law model_facts_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FMF.ffi(s)) == False{} : Bool}
  exs q: FMF.Req
  {s == mf.spell(q) : String} & {mf.fits(q) == True{} : Bool}

law model_facts_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FMF.ffi(s)) == True{} : Bool}
  {FMF.ffi(s) == Wr.err("model facts: malformed request") : String}

law model_facts_ffi_flag_unknown_default:
  for +d: Bool
  {FMF.ffi(spell_flag(If.Unknown{}, d)) == Wr.put_bool(d, "") : String}

law model_facts_ffi_flag_known:
  for +v: Nat
  for +d: Bool
  for fits: {LawsBase.wire_fits(v) == True{} : Bool}
  {FMF.ffi(spell_flag(If.Known{v}, d)) == Wr.put_bool(Nat.is_eq(v, 1n), "") : String}

law model_facts_ffi_adaptive:
  for +c: Maybe<&2, Bool>
  for +a: If.Ans
  for fits: {mf.ans_fits(a) == True{} : Bool}
  {FMF.ffi(spell_adaptive(c, a)) == Wr.put_bool(Fx.adaptive(c, a), "") : String}

law model_facts_ffi_effort:
  for +m: Fx.EMap
  for +l: Fx.ELv
  for +fits: {mf.map_fits(m) == True{} : Bool}
  {FMF.ffi(spell_effort(m, l)) == Wr.put_nat(Fx.effort(m, l), "") : String}

law model_facts_ffi_price:
  for +rows: List<&2, Fx.PRow>
  for +m: Nat
  for +t: Nat
  for +fits: {mf.price_fits(rows, m, t) == True{} : Bool}
  {FMF.ffi(spell_price(rows, m, t)) == mf.mnat(Fx.price(rows, m, t), "") : String}

law model_facts_ffi_reasoning:
  for +s: Maybe<&2, Fx.Shape>
  for +e: Maybe<&2, Maybe<&2, Nat>>
  for +l: Fx.ELv
  for fits: {mf.ent_fits(e) == True{} : Bool}
  {FMF.ffi(spell_reasoning(s, e, l)) == mf.rfields(Fx.reasoning(s, e, l)) : String}

law model_facts_ffi_example:
  {FMF.ffi("0,1,F") == "F" : String} &
  {FMF.ffi("0,0,1,F") == "T" : String} &
  {FMF.ffi("1,1,F0,1,") == "F" : String} &
  {FMF.ffi("2,0,0,0,1,1,0,0,0,3,") == "0," : String} &
  {FMF.ffi("2,0,0,1,0,0,0,0,2,") == "3," : String} &
  {FMF.ffi("3,2,0,0,0,1,0,0,1,0,0,") == "1,1," : String} &
  {FMF.ffi("4,") == SCon{'E', SCon{' ', "model facts: malformed request"}} : String} &
  {FMF.ffi("0,1,Fx") == SCon{'E', SCon{' ', "model facts: malformed request"}} : String}

law model_facts_ffi_reasoning_example:
  {FMF.ffi("4,1,0,3,") == "1," : String} &
  {FMF.ffi("4,2,0,5,") == "2,6," : String} &
  {FMF.ffi("4,2,1,1,0,3,") == "2,0," : String} &
  {FMF.ffi("4,0,1,0,0,") == "1," : String} &
  {FMF.ffi("4,3,0,0,") == SCon{'E', SCon{' ', "model facts: malformed request"}} : String}
