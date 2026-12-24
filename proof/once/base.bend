import Base
import ../../bend/once.bend as O
import ../../spec/once/life.bend as S

def ob.TF(b: Bool, G: Type) -> Type:
  match b:
    case True{}:
      Unit
    case False{}:
      G

def ob.FT(b: Bool, G: Type) -> Type:
  match b:
    case True{}:
      G
    case False{}:
      Unit

def ob.true_false(-G: Type, h: {True{} == False{} : Bool}) -> G:
  %h : ob.TF(_, G)
  Unit{}

def ob.false_true(-G: Type, h: {False{} == True{} : Bool}) -> G:
  %h : ob.FT(_, G)
  Unit{}

def ob.mp(a: Bool, -b: Bool, ha: {a == True{} : Bool}, hab: {Bool.or(Bool.not(a), b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case True{}:
      hab
    case False{}:
      ob.false_true({b == True{} : Bool}, ha)

def ob.and_l(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {a == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      h

def ob.and_r(a: Bool, -b: Bool, h: {Bool.and(a, b) == True{} : Bool}) -> {b == True{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      ob.false_true({b == True{} : Bool}, h)

def ob.self(a: Bool) -> {Bool.or(Bool.not(a), a) == True{} : Bool}:
  match a:
    case True{}:
      {==}
    case False{}:
      {==}

def ob.drop_guard(a: Bool, b: Bool) -> {Bool.or(Bool.not(Bool.and(a, b)), b) == True{} : Bool}:
  match a:
    case True{}:
      ob.self(b)
    case False{}:
      {==}

def ob.under(a: Bool, b: Bool, c: Bool, h: {Bool.or(Bool.not(b), c) == True{} : Bool}) -> {Bool.or(Bool.not(Bool.and(a, b)), c) == True{} : Bool}:
  match a:
    case True{}:
      h
    case False{}:
      {==}

def ob.zero_bound(n: Nat) -> {Bool.or(Bool.not(Nat.is_eq(n, 0n)), Nat.is_le(n, 1n)) == True{} : Bool}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      {==}

def ob.MD(-A: Data, m: Maybe<&2, A>, G: Type) -> Type:
  match m:
    case None{}:
      Unit
    case Some{x}:
      G

def ob.none_some(-A: Data, -G: Type, -r: A, h: {None{} == Some{r} : Maybe<&2, A>}) -> G:
  %h : ob.MD(A, _, G)
  Unit{}

def ob.or_true(x: Bool) -> {Bool.or(x, True{}) == True{} : Bool}:
  match x:
    case True{}:
      {==}
    case False{}:
      {==}

def ob.eq_zero(a: Nat, h: {Nat.is_eq(a, 0n) == True{} : Bool}) -> {a == 0n : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      ob.false_true({1n+p == 0n : Nat}, h)

def ob.le_one(c: Nat) -> {Nat.is_le(1n, 1n+c) == True{} : Bool}:
  match c:
    case 0n:
      {==}
    case 1n+q:
      {==}

def ob.add_zero(a: Nat) -> {Nat.add(a, 0n) == a : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %ob.add_zero(p) : {1n+Nat.add(p, 0n) == 1n+_ : Nat}
      {==}

def ob.add_succ(a: Nat, -b: Nat) -> {Nat.add(a, 1n+b) == 1n+Nat.add(a, b) : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %ob.add_succ(p, b) : {1n+Nat.add(p, 1n+b) == 1n+_ : Nat}
      {==}

def ob.go_ran(j: List<&2, O.Rec>) -> {O.life.go(j, O.Ran{}) == O.Ran{} : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> t:
      ob.go_ran(t)

def ob.go_lost(j: List<&2, O.Rec>) -> {O.life.go(j, O.Unsure{}) == O.Unsure{} : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> t:
      ob.go_lost(t)

def ob.go_void(j: List<&2, O.Rec>) -> {O.life.go(j, O.Void{}) == O.Void{} : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> t:
      ob.go_void(t)

def ob.go_run(j: List<&2, O.Rec>, +n: Nat, -b: Bool) -> {O.life.go(j, O.Running{n}) == S.life_spec.of(S.first_end(j), 1n+Nat.add(S.starts(j), n), b) : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> +t:
      match r:
        case O.Intended{}:
          ob.go_run(t, n, b)
        case O.Started{}:
          %ob.add_succ(S.starts(t), n) : {O.life.go(t, O.Running{1n+n}) == S.life_spec.of(S.first_end(t), 1n+_, b) : O.Life}
          ob.go_run(t, 1n+n, b)
        case O.Finished{}:
          ob.go_ran(t)
        case O.Unknown{}:
          ob.go_lost(t)
        case O.Unstarted{}:
          ob.go_void(t)

def ob.go_first(+t: List<&2, O.Rec>, -b: Bool) -> {O.life.go(t, O.Running{0n}) == S.life_spec.of(S.first_end(t), 1n+S.starts(t), b) : O.Life}:
  %ob.add_zero(S.starts(t)) : {O.life.go(t, O.Running{0n}) == S.life_spec.of(S.first_end(t), 1n+_, b) : O.Life}
  ob.go_run(t, 0n, b)

def ob.go_pending(j: List<&2, O.Rec>) -> {O.life.go(j, O.Pending{}) == S.life_spec.of(S.first_end(j), S.starts(j), True{}) : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> +t:
      match r:
        case O.Intended{}:
          ob.go_pending(t)
        case O.Started{}:
          ob.go_first(t, True{})
        case O.Finished{}:
          ob.go_ran(t)
        case O.Unknown{}:
          ob.go_lost(t)
        case O.Unstarted{}:
          ob.go_void(t)

def ob.go_append(j: List<&2, O.Rec>, -rest: List<&2, O.Rec>, l: O.Life) -> {O.life.go(List.append(&2, O.Rec, j, rest), l) == O.life.go(rest, O.life.go(j, l)) : O.Life}:
  match j:
    case Nil{}:
      {==}
    case r <> t:
      ob.go_append(t, rest, O.life.step(l, r))

def ob.go_snoc(j: List<&2, O.Rec>, -r: O.Rec) -> {O.life(List.append(&2, O.Rec, j, [r])) == O.life.step(O.life(j), r) : O.Life}:
  ob.go_append(j, [r], O.Absent{})

def ob.stays(x: O.Life, rest: List<&2, O.Rec>, e: {S.settled(x) == True{} : Bool}) -> {O.life.go(rest, x) == x : O.Life}:
  match x:
    case O.Absent{}:
      ob.false_true({O.life.go(rest, O.Absent{}) == O.Absent{} : O.Life}, e)
    case O.Pending{}:
      ob.false_true({O.life.go(rest, O.Pending{}) == O.Pending{} : O.Life}, e)
    case O.Running{again}:
      ob.false_true({O.life.go(rest, O.Running{again}) == O.Running{again} : O.Life}, e)
    case O.Ran{}:
      ob.go_ran(rest)
    case O.Unsure{}:
      ob.go_lost(rest)
    case O.Void{}:
      ob.go_void(rest)

def ob.keyed(cap: Nat, again: Nat) -> {O.keyed(cap, again) == S.more_spec(Nat.is_lt(again, cap)) : O.Verdict}:
  match cap:
    case 0n:
      match again:
        case 0n:
          {==}
        case 1n+a:
          {==}
    case 1n+c:
      match again:
        case 0n:
          {==}
        case 1n+a:
          ob.keyed(c, a)

def ob.keyed_launch(cap: Nat, again: Nat, h: {Nat.is_lt(again, cap) == True{} : Bool}) -> {O.keyed(cap, again) == O.Launch{} : O.Verdict}:
  match cap:
    case 0n:
      match again:
        case 0n:
          ob.false_true({O.keyed(0n, 0n) == O.Launch{} : O.Verdict}, h)
        case 1n+a:
          ob.false_true({O.keyed(0n, 1n+a) == O.Launch{} : O.Verdict}, h)
    case 1n+c:
      match again:
        case 0n:
          {==}
        case 1n+a:
          ob.keyed_launch(c, a, h)

def ob.keyed_stop(cap: Nat, again: Nat, h: {Nat.is_lt(again, cap) == False{} : Bool}) -> {O.keyed(cap, again) == O.Interrupt{} : O.Verdict}:
  match cap:
    case 0n:
      match again:
        case 0n:
          {==}
        case 1n+a:
          {==}
    case 1n+c:
      match again:
        case 0n:
          ob.true_false({O.keyed(1n+c, 0n) == O.Interrupt{} : O.Verdict}, h)
        case 1n+a:
          ob.keyed_stop(c, a, h)

def ob.recover_spec(l: O.Life, s: O.Seen, m: O.Mode, p: O.Policy) -> {O.recover(l, s, m, p) == S.verdict_spec(l, s, m, p) : O.Verdict}:
  match l:
    case O.Absent{}:
      {==}
    case O.Pending{}:
      match m:
        case O.Resume{}:
          {==}
        case O.Stop{}:
          {==}
    case O.Running{again}:
      match s:
        case O.Dark{}:
          match m:
            case O.Resume{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  match d:
                    case O.Undeclared{}:
                      {==}
                    case O.Lasting{}:
                      ob.keyed(cap, again)
            case O.Stop{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  {==}
        case O.Landed{}:
          match m:
            case O.Resume{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  {==}
            case O.Stop{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  {==}
        case O.Clean{}:
          match m:
            case O.Resume{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  {==}
            case O.Stop{}:
              match p:
                case O.Never{}:
                  {==}
                case O.Safe{}:
                  {==}
                case O.Keyed{d, cap}:
                  {==}
    case O.Ran{}:
      {==}
    case O.Unsure{}:
      {==}
    case O.Void{}:
      {==}

def ob.keyed_cases(cap: Nat, again: Nat, -P: O.Verdict -> Type, launch: P(O.Launch{}), interrupt: P(O.Interrupt{})) -> P(O.keyed(cap, again)):
  match cap:
    case 0n:
      interrupt
    case 1n+c:
      match again:
        case 0n:
          launch
        case 1n+a:
          ob.keyed_cases(c, a, P, launch, interrupt)

def ob.keyed_within(cap: Nat, again: Nat, -P: O.Verdict -> Type, launch: {Nat.is_le(1n+again, cap) == True{} : Bool} -> P(O.Launch{}), interrupt: P(O.Interrupt{})) -> P(O.keyed(cap, again)):
  match cap:
    case 0n:
      interrupt
    case 1n+c:
      match again:
        case 0n:
          launch(ob.le_one(c))
        case 1n+a:
          ob.keyed_within(c, a, P, launch, interrupt)

def ob.dedup_cases(d: O.Dedup, cap: Nat, again: Nat, -P: O.Verdict -> Type, launch: P(O.Launch{}), interrupt: P(O.Interrupt{})) -> P(O.dedup(d, cap, again)):
  match d:
    case O.Undeclared{}:
      interrupt
    case O.Lasting{}:
      ob.keyed_cases(cap, again, P, launch, interrupt)

def ob.dedup_within(d: O.Dedup, cap: Nat, again: Nat, -P: O.Verdict -> Type, launch: {Nat.is_le(1n+again, cap) == True{} : Bool} -> P(O.Launch{}), interrupt: P(O.Interrupt{})) -> P(O.dedup(d, cap, again)):
  match d:
    case O.Undeclared{}:
      interrupt
    case O.Lasting{}:
      ob.keyed_within(cap, again, P, launch, interrupt)
