import Base

type Sel is Data:
  Unset{}
  Same{}
  Other{s: Nat}

type Look is Data:
  Miss{r: Nat}
  Hit{w: Nat}

type Pass is Data:
  Pass{p: Nat, sel: Sel, ok: Bool, look: Look, need: Nat}

type Key is Data:
  K{p: Nat, s: Nat, r: Nat}

type Route is Data:
  Session{}
  Routed{}
  Fallback{k: Key}

type Ev is Data:
  Stay{}
  Went{}
  Sub{k: Key}
  Note{k: Key}

def fits(w: Nat, +need: Nat) -> Bool:
  match w:
    case 0n:
      True{}
    case 1n+x:
      Bool.not(Nat.is_lt(1n+x, need))

def fits.route(b: Bool, p: Nat, s: Nat) -> Route:
  match b:
    case True{}:
      Routed{}
    case False{}:
      Fallback{K{p, s, 5n}}

def found(+p: Nat, +s: Nat, look: Look, +need: Nat) -> Route:
  match look:
    case Miss{r}:
      Fallback{K{p, s, r}}
    case Hit{w}:
      fits.route(fits(w, need), p, s)

type Gate is Data:
  Known{r: Route}
  Lookup{p: Nat, s: Nat}

def gate(p: Nat, sel: Sel, ok: Bool) -> Gate:
  match sel:
    case Unset{}:
      Known{Session{}}
    case Same{}:
      Known{Session{}}
    case Other{s}:
      match ok:
        case True{}:
          Lookup{p, s}
        case False{}:
          Known{Fallback{K{p, s, 0n}}}

def settle(g: Gate, look: Look, +need: Nat) -> Route:
  match g:
    case Known{r}:
      r
    case Lookup{p, s}:
      found(p, s, look, need)

def decide(x: Pass) -> Route:
  match x:
    case Pass{p, sel, ok, look, need}:
      settle(gate(p, sel, ok), look, need)

def Key.eq(a: Key, b: Key) -> Bool:
  match a b:
    case K{ap, as1, ar} K{bp, bs1, br}:
      Bool.and(Nat.is_eq(ap, bp), Bool.and(Nat.is_eq(as1, bs1), Nat.is_eq(ar, br)))

def listed(ks: List<&2, Key>, +k: Key) -> Bool:
  match ks:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(Key.eq(x, k), listed(rest, k))

def noted(seen: Bool, k: Key, t: List<&2, Ev>) -> List<&2, Ev>:
  match seen:
    case True{}:
      t
    case False{}:
      Note{k} <> t

def shown(seen: Bool, k: Key, sh: List<&2, Key>) -> List<&2, Key>:
  match seen:
    case True{}:
      sh
    case False{}:
      k <> sh

def put(r: Route, +sh: List<&2, Key>, t: List<&2, Ev>) -> List<&2, Ev>:
  match r:
    case Session{}:
      Stay{} <> t
    case Routed{}:
      Went{} <> t
    case Fallback{+k}:
      Sub{k} <> noted(listed(sh, k), k, t)

def after(r: Route, +sh: List<&2, Key>) -> List<&2, Key>:
  match r:
    case Session{}:
      sh
    case Routed{}:
      sh
    case Fallback{+k}:
      shown(listed(sh, k), k, sh)

def go(ps: List<&2, Pass>, +sh: List<&2, Key>) -> List<&2, Ev>:
  match ps:
    case Nil{}:
      Nil{}
    case +x <> rest:
      put(decide(x), sh, go(rest, after(decide(x), sh)))

def run(ps: List<&2, Pass>) -> List<&2, Ev>:
  go(ps, Nil{})

def subs(es: List<&2, Ev>) -> List<&2, Key>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Stay{}:
          subs(rest)
        case Went{}:
          subs(rest)
        case Sub{k}:
          k <> subs(rest)
        case Note{k}:
          subs(rest)

def notes(es: List<&2, Ev>) -> List<&2, Key>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Stay{}:
          notes(rest)
        case Went{}:
          notes(rest)
        case Sub{k}:
          notes(rest)
        case Note{k}:
          k <> notes(rest)
