import Base
import ../bend/doc_glob.bend as Gb
import ../bend/ffi_doc_glob.bend as FGb
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

type glob.Hit is Data:
  glob.Hit{m: Nat, p: String}

def glob.If(-A: Data, b: Bool, x: A, y: A) -> A:
  match b:
    case True{}:
      x
    case False{}:
      y

def glob.When(b: Bool, v: Nat) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{v}
    case False{}:
      None{}

def glob.code(c: Char) -> Nat:
  match c:
    case Chr{x}:
      U32.to_nat(x)

def glob.Lt(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      False{}
    case SNil{} SCon{y, u}:
      True{}
    case SCon{x, t} SNil{}:
      False{}
    case SCon{+x, t} SCon{+y, u}:
      Bool.or(Nat.is_lt(glob.code(x), glob.code(y)), Bool.and(Nat.is_eq(glob.code(x), glob.code(y)), glob.Lt(t, u)))

def glob.Eq(a: String, b: String) -> Bool:
  match a b:
    case SNil{} SNil{}:
      True{}
    case SNil{} SCon{y, u}:
      False{}
    case SCon{x, t} SNil{}:
      False{}
    case SCon{x, t} SCon{y, u}:
      Bool.and(Nat.is_eq(glob.code(x), glob.code(y)), glob.Eq(t, u))

def glob.Before(x: glob.Hit, y: glob.Hit) -> Bool:
  match x y:
    case glob.Hit{+a, p} glob.Hit{+b, q}:
      Bool.or(Nat.is_gt(a, b), Bool.and(Nat.is_eq(a, b), glob.Lt(p, q)))

def glob.Same(x: glob.Hit, y: glob.Hit) -> Bool:
  match x y:
    case glob.Hit{a, p} glob.Hit{b, q}:
      glob.Eq(p, q)

def glob.Unsame(+x: glob.Hit, ys: List<&2, glob.Hit>) -> List<&2, glob.Hit>:
  match ys:
    case Nil{}:
      Nil{}
    case +y <> +t:
      glob.If(List<&2, glob.Hit>, glob.Same(x, y), t, y <> glob.Unsame(x, t))

def glob.Put(+x: glob.Hit, ys: List<&2, glob.Hit>) -> List<&2, glob.Hit>:
  match ys:
    case Nil{}:
      [x]
    case +y <> +t:
      glob.If(List<&2, glob.Hit>, glob.Before(x, y), x <> glob.Unsame(x, y <> t), glob.If(List<&2, glob.Hit>, glob.Same(x, y), y <> t, y <> glob.Put(x, t)))

def glob.Ranked(ws: List<&2, glob.Hit>, rs: List<&2, glob.Hit>) -> List<&2, glob.Hit>:
  match ws:
    case Nil{}:
      rs
    case +w <> t:
      glob.Ranked(t, glob.Put(w, rs))

def glob.First(rs: List<&2, glob.Hit>, c: Nat) -> List<&2, glob.Hit>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match c:
        case 0n:
          Nil{}
        case 1n+d:
          r <> glob.First(t, d)

def glob.Drop(rs: List<&2, glob.Hit>, s: Nat) -> List<&2, glob.Hit>:
  match rs:
    case Nil{}:
      Nil{}
    case r <> t:
      match s:
        case 0n:
          r <> t
        case 1n+j:
          glob.Drop(t, j)

def glob.Len(rs: List<&2, glob.Hit>) -> Nat:
  match rs:
    case Nil{}:
      0n
    case r <> t:
      1n+glob.Len(t)

def glob.Low.go(t: List<&2, glob.Hit>, +m: Nat) -> Nat:
  match t:
    case Nil{}:
      m
    case y <> u:
      match y:
        case glob.Hit{a, q}:
          Nat.min(m, glob.Low.go(u, a))

def glob.Low(rs: List<&2, glob.Hit>) -> Nat:
  match rs:
    case Nil{}:
      0n
    case y <> t:
      match y:
        case glob.Hit{a, q}:
          glob.Low.go(t, a)

def glob.Size(lim: Maybe<&2, Nat>) -> Nat:
  match lim:
    case None{}:
      200n
    case Some{l}:
      Nat.min(l, 200n)

def glob.Window(rs: List<&2, glob.Hit>, s: Nat, k: Nat) -> List<&2, glob.Hit>:
  glob.First(glob.Drop(rs, s), k)

def glob.More(+n: Nat, +s: Nat, +k: Nat) -> Maybe<&2, Nat>:
  glob.When(Bool.and(Nat.is_lt(0n, k), Nat.is_lt(Nat.add(s, k), n)), Nat.add(s, k))

def glob.Past(+n: Nat, +s: Nat) -> Maybe<&2, Nat>:
  glob.When(Bool.and(Nat.is_le(n, s), Nat.is_lt(0n, n)), n)

def glob.Wants(x: glob.Hit, +c: Nat, +rs: List<&2, glob.Hit>) -> Bool:
  match x:
    case glob.Hit{m, p}:
      Bool.not(Bool.and(Nat.is_le(c, glob.Len(glob.First(rs, c))), Nat.is_lt(m, glob.Low(glob.First(rs, c)))))

def glob.spell_opt(m: Maybe<&2, Nat>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{v}:
      Wr.put_nat(1n, Wr.put_nat(v, rest))

def glob.spell_hit(h: glob.Hit, rest: String) -> String:
  match h:
    case glob.Hit{m, p}:
      Wr.put_nat(m, Wr.put_str(p, rest))

def glob.spell_open(s: Nat, lim: Maybe<&2, Nat>) -> String:
  Wr.put_nat(s, glob.spell_opt(lim, ""))

def glob.spell_met(h: glob.Hit) -> String:
  match h:
    case glob.Hit{m, p}:
      Wr.put_nat(0n, Wr.put_nat(m, ""))

def glob.spell_add(h: glob.Hit) -> String:
  Wr.put_nat(1n, glob.spell_hit(h, ""))

def glob.spell_show() -> String:
  Wr.put_nat(2n, "")

def glob.spell_page(+rs: List<&2, glob.Hit>, +s: Nat, +k: Nat) -> String:
  glob.spell_opt(glob.More(glob.Len(rs), s, k), glob.spell_opt(glob.Past(glob.Len(rs), s), Wr.put_list(~glob.Hit, ~glob.spell_hit, glob.Window(rs, s, k), "")))

def glob.HitsFit(ws: List<&2, glob.Hit>) -> Bool:
  match ws:
    case Nil{}:
      True{}
    case w <> t:
      match w:
        case glob.Hit{+m, +p}:
          Bool.and(Bool.and(LawsBase.wire_fits(m), LawsBase.wire_fits(String.length(p))), glob.HitsFit(t))

def glob.Fits(+s: Nat, lim: Maybe<&2, Nat>, ws: List<&2, glob.Hit>) -> Bool:
  Bool.and(LawsBase.wire_fits(s), Bool.and(LawsBase.core_mfits(lim), glob.HitsFit(ws)))

def glob.Fst(r: FGb.St & String) -> FGb.St:
  match r:
    case (st, out):
      st

def glob.Snd(r: FGb.St & String) -> String:
  match r:
    case (st, out):
      out

def glob.Open(+s: Nat, +lim: Maybe<&2, Nat>) -> FGb.St & String:
  FGb.open(glob.spell_open(s, lim))

def glob.Yes.of(d: Wr.Dec<Bool>) -> Bool:
  match d:
    case Wr.Got{b, rest}:
      Bool.and(b, String.is_empty(rest))
    case Wr.Bad{}:
      False{}

def glob.Yes(reply: String) -> Bool:
  glob.Yes.of(Wr.get_bool(reply))

def glob.Drive(ws: List<&2, glob.Hit>, +st: FGb.St) -> List<&2, String>:
  match ws:
    case Nil{}:
      [glob.Snd(FGb.step(st, glob.spell_show()))]
    case +w <> t:
      +said = glob.Snd(FGb.step(st, glob.spell_met(w)))
      +met = glob.Fst(FGb.step(st, glob.spell_met(w)))
      +y = glob.Yes(said)
      List.append(&2, String, glob.If(List<&2, String>, y, [said, glob.Snd(FGb.step(met, glob.spell_add(w)))], [said]), glob.Drive(t, glob.If(FGb.St, y, glob.Fst(FGb.step(met, glob.spell_add(w))), met)))

def glob.Trace(ws: List<&2, glob.Hit>, +s: Nat, +k: Nat, +c: Nat, +rs: List<&2, glob.Hit>) -> List<&2, String>:
  match ws:
    case Nil{}:
      [glob.spell_page(rs, s, k)]
    case +w <> t:
      +y = glob.Wants(w, c, rs)
      List.append(&2, String, glob.If(List<&2, String>, y, [Wr.put_bool(True{}, ""), ""], [Wr.put_bool(False{}, "")]), glob.Trace(t, s, k, c, glob.Put(w, rs)))

law glob_walk_runs:
  for +s: Nat
  for +lim: Maybe<&2, Nat>
  for +ws: List<&2, glob.Hit>
  for +h: {glob.Fits(s, lim, ws) == True{} : Bool}
  {glob.Snd(glob.Open(s, lim)) <> glob.Drive(ws, glob.Fst(glob.Open(s, lim))) == "" <> glob.Trace(ws, s, glob.Size(lim), 1n+Nat.add(s, glob.Size(lim)), Nil{}) : List<&2, String>}

type glob.Ev is Data:
  glob.EMet{h: glob.Hit}
  glob.EAdd{h: glob.Hit}
  glob.EShow{}

def glob.spell_ev(e: glob.Ev) -> String:
  match e:
    case glob.EMet{h}:
      glob.spell_met(h)
    case glob.EAdd{h}:
      glob.spell_add(h)
    case glob.EShow{}:
      glob.spell_show()

def glob.EvsFit(es: List<&2, glob.Ev>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> t:
      match e:
        case glob.EMet{h}:
          Bool.and(glob.HitsFit([h]), glob.EvsFit(t))
        case glob.EAdd{h}:
          Bool.and(glob.HitsFit([h]), glob.EvsFit(t))
        case glob.EShow{}:
          glob.EvsFit(t)

def glob.Steps(es: List<&2, glob.Ev>, +st: FGb.St) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case +e <> t:
      glob.Snd(FGb.step(st, glob.spell_ev(e))) <> glob.Steps(t, glob.Fst(FGb.step(st, glob.spell_ev(e))))

def glob.Answers(es: List<&2, glob.Ev>, +s: Nat, +k: Nat, +c: Nat, +rs: List<&2, glob.Hit>) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case glob.EMet{h}:
          Wr.put_bool(glob.Wants(h, c, rs), "") <> glob.Answers(t, s, k, c, rs)
        case glob.EAdd{h}:
          "" <> glob.Answers(t, s, k, c, glob.Put(h, rs))
        case glob.EShow{}:
          glob.spell_page(rs, s, k) <> glob.Answers(t, s, k, c, rs)

law glob_events_answer:
  for +s: Nat
  for +lim: Maybe<&2, Nat>
  for +es: List<&2, glob.Ev>
  for +h: {Bool.and(Bool.and(LawsBase.wire_fits(s), LawsBase.core_mfits(lim)), glob.EvsFit(es)) == True{} : Bool}
  {glob.Snd(glob.Open(s, lim)) <> glob.Steps(es, glob.Fst(glob.Open(s, lim))) == "" <> glob.Answers(es, s, glob.Size(lim), 1n+Nat.add(s, glob.Size(lim)), Nil{}) : List<&2, String>}

def glob.Texts(xs: List<&2, String>, r: FGb.St & String) -> List<&2, String>:
  match xs:
    case Nil{}:
      [glob.Snd(r)]
    case x <> t:
      match r:
        case (st, out):
          out <> glob.Texts(t, FGb.step(st, x))

def glob.Rep(n: Nat, +t: String) -> List<&2, String>:
  match n:
    case 0n:
      Nil{}
    case 1n+m:
      t <> glob.Rep(m, t)

law glob_open_malformed_unless_open:
  for +x: String
  for other: {String.eq(glob.Snd(FGb.open(x)), Wr.err("doc_glob: malformed open")) == False{} : Bool}
  exs s: Nat
  exs lim: Maybe<&2, Nat>
  {x == glob.spell_open(s, lim) : String} & {Bool.and(LawsBase.wire_fits(s), LawsBase.core_mfits(lim)) == True{} : Bool}

law glob_refused_open_stays_refused:
  for +x: String
  for +ts: List<&2, String>
  for refused: {String.eq(glob.Snd(FGb.open(x)), Wr.err("doc_glob: malformed open")) == True{} : Bool}
  {glob.Texts(ts, FGb.open(x)) == Wr.err("doc_glob: malformed open") <> glob.Rep(List.length(&2, String, ts), Wr.err("doc_glob: the open was refused")) : List<&2, String>}

law glob_step_malformed_unless_event:
  for +s: Nat
  for +k: Nat
  for +c: Nat
  for +len: Nat
  for +low: Nat
  for +xs: List<&2, Gb.It>
  for +x: String
  for other: {String.eq(glob.Snd(FGb.step(FGb.Gl{s, k, c, len, low, xs}, x)), Wr.err("doc_glob: malformed event")) == False{} : Bool}
  exs e: glob.Ev
  {x == glob.spell_ev(e) : String} & {glob.EvsFit([e]) == True{} : Bool}

law glob_step_malformed_keeps:
  for +s: Nat
  for +k: Nat
  for +c: Nat
  for +len: Nat
  for +low: Nat
  for +xs: List<&2, Gb.It>
  for +x: String
  for bad: {String.eq(glob.Snd(FGb.step(FGb.Gl{s, k, c, len, low, xs}, x)), Wr.err("doc_glob: malformed event")) == True{} : Bool}
  {glob.Fst(FGb.step(FGb.Gl{s, k, c, len, low, xs}, x)) == FGb.Gl{s, k, c, len, low, xs} : FGb.St}

law glob_walk_example:
  {glob.Texts(["0,5,", "1,5,1,b", "0,5,", "1,5,1,a", "0,9,", "1,9,1,c", "0,5,", "1,5,1,b", "0,1,", "2,"], FGb.open("1,1,1,")) == ["", "T", "", "T", "", "T", "", "T", "", "F", "1,2,0,1,5,1,a"] : List<&2, String>}

law glob_refuses_example:
  {FGb.open("1,2,") == (FGb.Shut{}, Wr.err("doc_glob: malformed open")) : FGb.St & String} & {FGb.open("1,0,x") == (FGb.Shut{}, Wr.err("doc_glob: malformed open")) : FGb.St & String} & {glob.Texts(["1,5,2,a", "3,", "2,"], FGb.open("0,0,")) == ["", Wr.err("doc_glob: malformed event"), Wr.err("doc_glob: malformed event"), "0,0,0,"] : List<&2, String>}

law glob_fits_example:
  {glob.Fits(1n, Some{1n}, [glob.Hit{5n, "b"}, glob.Hit{9n, "c"}]) == True{} : Bool}
