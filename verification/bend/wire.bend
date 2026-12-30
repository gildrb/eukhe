import Base

type Dec<-A: Data> is Data:
  Got{value: A, rest: String}
  Bad{}

type Tok is Data:
  Dig{d: Nat}
  Comma{}
  Other{}

def dchar(d: Nat) -> Char:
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
    case 10n+p:
      '9'

def tok.end(comma: Bool) -> Tok:
  match comma:
    case True{}:
      Comma{}
    case False{}:
      Other{}

def tok.is(ok: Bool, d: Nat, comma: Bool) -> Tok:
  match ok:
    case True{}:
      Dig{d}
    case False{}:
      tok.end(comma)

def tok.code(+x: U32, +d: Nat) -> Tok:
  tok.is(Bool.and(Nat.is_lt(d, 10n), U32.is_eq(x, U32.from_nat(Nat.add(48n, d)))), d, U32.is_eq(x, 44))

def tok(c: Char) -> Tok:
  match c:
    case Chr{+x}:
      tok.code(x, Nat.sub(U32.to_nat(x), 48n))

def put_nat.go(g: Nat, n: Nat, acc: String) -> String:
  match g:
    case 0n:
      acc
    case 1n+f:
      match n:
        case 0n:
          acc
        case 1n+p:
          +m = {1n+p : Nat}
          put_nat.go(f, Nat.div(m, 10n), SCon{dchar(Nat.mod(m, 10n)), acc})

def put_nat(n: Nat, rest: String) -> String:
  +m = n
  put_nat.go(m, Nat.div(m, 10n), SCon{dchar(Nat.mod(m, 10n)), SCon{',', rest}})

def get_nat.end(t: Tok, s: String, v: Nat) -> Dec<Nat>:
  match t:
    case Dig{d}:
      Bad{}
    case Comma{}:
      Got{v, s}
    case Other{}:
      Bad{}

def get_nat.go(k: Nat, t: Tok, s: String, v: Nat) -> Dec<Nat>:
  match k:
    case 0n:
      get_nat.end(t, s, v)
    case 1n+j:
      match t:
        case Dig{d}:
          match s:
            case SNil{}:
              Bad{}
            case SCon{c, r}:
              get_nat.go(j, tok(c), r, Nat.add(d, Nat.mul(10n, v)))
        case Comma{}:
          Got{v, s}
        case Other{}:
          Bad{}

def get_nat.lead(d: Nat, t: Tok, s: String) -> Dec<Nat>:
  match d:
    case 0n:
      get_nat.end(t, s, 0n)
    case 1n+p:
      get_nat.go(13n, t, s, 1n+p)

def get_nat.first(t: Tok, s: String) -> Dec<Nat>:
  match t:
    case Dig{d}:
      match s:
        case SNil{}:
          Bad{}
        case SCon{c, r}:
          get_nat.lead(d, tok(c), r)
    case Comma{}:
      Bad{}
    case Other{}:
      Bad{}

def get_nat(s: String) -> Dec<Nat>:
  match s:
    case SNil{}:
      Bad{}
    case SCon{c, r}:
      get_nat.first(tok(c), r)

def put_u32(x: U32, rest: String) -> String:
  put_nat(U32.to_nat(x), rest)

def get_u32.in(ok: Bool, x: U32, s: String) -> Dec<U32>:
  match ok:
    case True{}:
      Got{x, s}
    case False{}:
      Bad{}

def get_u32.fit(r: Dec<Nat>) -> Dec<U32>:
  match r:
    case Got{+n, s}:
      +x = U32.from_nat(n)
      get_u32.in(Nat.is_eq(U32.to_nat(x), n), x, s)
    case Bad{}:
      Bad{}

def get_u32(s: String) -> Dec<U32>:
  get_u32.fit(get_nat(s))

def put_bool(b: Bool, rest: String) -> String:
  match b:
    case True{}:
      SCon{'T', rest}
    case False{}:
      SCon{'F', rest}

def get_bool.f(f: Bool, s: String) -> Dec<Bool>:
  match f:
    case True{}:
      Got{False{}, s}
    case False{}:
      Bad{}

def get_bool.pick(t: Bool, f: Bool, s: String) -> Dec<Bool>:
  match t:
    case True{}:
      Got{True{}, s}
    case False{}:
      get_bool.f(f, s)

def get_bool(s: String) -> Dec<Bool>:
  match s:
    case SNil{}:
      Bad{}
    case SCon{c, t}:
      match c:
        case Chr{+x}:
          get_bool.pick(U32.is_eq(x, 84), U32.is_eq(x, 70), t)

def put_str.go(a: String, acc: String, n: Nat) -> Nat & String:
  match a:
    case SNil{}:
      (n, acc)
    case SCon{c, t}:
      put_str.go(t, SCon{c, acc}, 1n+n)

def put_str.fin(r: Nat & String, rest: String) -> String:
  (n, b) = r
  put_nat(n, String.reverse.go(b, rest))

def put_str(a: String, rest: String) -> String:
  put_str.fin(put_str.go(a, SNil{}, 0n), rest)

def take.go(n: Nat, s: String, acc: String) -> Dec<String>:
  match n:
    case 0n:
      Got{String.reverse(acc), s}
    case 1n+m:
      match s:
        case SNil{}:
          Bad{}
        case SCon{c, t}:
          take.go(m, t, SCon{c, acc})

def take(n: Nat, s: String) -> Dec<String>:
  take.go(n, s, SNil{})

def get_str.go(r: Dec<Nat>) -> Dec<String>:
  match r:
    case Got{n, s}:
      take(n, s)
    case Bad{}:
      Bad{}

def get_str(s: String) -> Dec<String>:
  get_str.go(get_nat(s))

def put_list.step(~A: Data, ~put: A -> String -> String, x: A, r: Nat & String) -> Nat & String:
  (n, s) = r
  (1n+n, put(x, s))

def put_list.go(~A: Data, ~put: A -> String -> String, xs: List<&2, A>, rest: String) -> Nat & String:
  match xs:
    case Nil{}:
      (0n, rest)
    case Con{x, t}:
      put_list.step(~A, ~put, x, put_list.go(~A, ~put, t, rest))

def put_list.fin(r: Nat & String) -> String:
  (n, s) = r
  put_nat(n, s)

def put_list(~A: Data, ~put: A -> String -> String, xs: List<&2, A>, rest: String) -> String:
  put_list.fin(put_list.go(~A, ~put, xs, rest))

def get_list.cons(-A: Data, x: A, r: Dec<List<&2, A>>) -> Dec<List<&2, A>>:
  match r:
    case Got{xs, s}:
      Got{x <> xs, s}
    case Bad{}:
      Bad{}

def get_list.go(~A: Data, ~get: String -> Dec<A>, n: Nat, cur: Dec<A>) -> Dec<List<&2, A>>:
  match n:
    case 0n:
      match cur:
        case Got{x, s}:
          Got{[x], s}
        case Bad{}:
          Bad{}
    case 1n+m:
      match cur:
        case Got{x, s}:
          get_list.cons(A, x, get_list.go(~A, ~get, m, get(s)))
        case Bad{}:
          Bad{}

def get_list.start(~A: Data, ~get: String -> Dec<A>, r: Dec<Nat>) -> Dec<List<&2, A>>:
  match r:
    case Got{n, s}:
      match n:
        case 0n:
          Got{Nil{}, s}
        case 1n+m:
          get_list.go(~A, ~get, m, get(s))
    case Bad{}:
      Bad{}

def get_list(~A: Data, ~get: String -> Dec<A>, s: String) -> Dec<List<&2, A>>:
  get_list.start(~A, ~get, get_nat(s))

def err(text: String) -> String:
  SCon{'E', SCon{' ', text}}

def end(s: String) -> Bool:
  String.is_empty(s)
