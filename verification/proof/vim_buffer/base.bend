import Base
import ../../bend/vim_buffer.bend as V

def vb.add_zero(a: Nat) -> {Nat.add(a, 0n) == a : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %vb.add_zero(p) : {1n+Nat.add(p, 0n) == 1n+_ : Nat}
      {==}

def vb.add_succ_r(a: Nat, -b: Nat) -> {Nat.add(a, 1n+b) == 1n+Nat.add(a, b) : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      %vb.add_succ_r(p, b) : {1n+Nat.add(p, 1n+b) == 1n+_ : Nat}
      {==}

def vb.sub_zero(a: Nat) -> {Nat.sub(a, 0n) == a : Nat}:
  match a:
    case 0n:
      {==}
    case 1n+p:
      {==}

def vb.drop_succ_r(+a: Nat, +b: Nat) -> {Nat.add(a, b) == Nat.sub(Nat.add(a, 1n+b), 1n) : Nat}:
  %Equal.sym(Nat, Nat.add(a, 1n+b), 1n+Nat.add(a, b), vb.add_succ_r(a, b)) :
    {Nat.add(a, b) == Nat.sub(_, 1n) : Nat}
  %vb.sub_zero(Nat.add(a, b)) : {_ == Nat.sub(Nat.add(a, b), 0n) : Nat}
  {==}

def vb.drop_succ_l(+a: Nat, +b: Nat) -> {Nat.add(a, b) == Nat.sub(Nat.add(1n+a, b), 1n) : Nat}:
  %vb.sub_zero(Nat.add(a, b)) : {_ == Nat.sub(Nat.add(a, b), 0n) : Nat}
  {==}

def vb.NZ(n: Nat, G: Type) -> Type:
  match n:
    case 0n:
      Unit
    case 1n+p:
      G

def vb.zero_succ(-G: Type, -n: Nat, e: {0n == 1n+n : Nat}) -> G:
  %e : vb.NZ(_, G)
  Unit{}

def vb.NZ2(n: Nat, G: Type) -> Type:
  match n:
    case 0n:
      G
    case 1n+p:
      Unit

def vb.succ_zero(-G: Type, -n: Nat, e: {1n+n == 0n : Nat}) -> G:
  %e : vb.NZ2(_, G)
  Unit{}

def vb.MN(m: Maybe<&2, Nat>, G: Type) -> Type:
  match m:
    case None{}:
      Unit
    case Some{x}:
      G

def vb.none_some(-G: Type, -x: Nat, e: {None{} == Some{x} : Maybe<&2, Nat>}) -> G:
  %e : vb.MN(_, G)
  Unit{}

def vb.MS(m: Maybe<&2, Nat>, G: Type) -> Type:
  match m:
    case None{}:
      G
    case Some{x}:
      Unit

def vb.some_none(-G: Type, -x: Nat, e: {Some{x} == None{} : Maybe<&2, Nat>}) -> G:
  %e : vb.MS(_, G)
  Unit{}

def vb.LC(xs: List<&2, Nat>, G: Type) -> Type:
  match xs:
    case Nil{}:
      Unit
    case h <> t:
      G

def vb.nil_cons(-G: Type, -h: Nat, -t: List<&2, Nat>, e: {Nil{} == h <> t : List<&2, Nat>}) -> G:
  %e : vb.LC(_, G)
  Unit{}

def vb.LC2(xs: List<&2, Nat>, G: Type) -> Type:
  match xs:
    case Nil{}:
      G
    case h <> t:
      Unit

def vb.cons_nil(-G: Type, -h: Nat, -t: List<&2, Nat>, e: {h <> t == Nil{} : List<&2, Nat>}) -> G:
  %e : vb.LC2(_, G)
  Unit{}

def vb.TLC(xs: List<&2, V.Text>, G: Type) -> Type:
  match xs:
    case Nil{}:
      Unit
    case h <> t:
      G

def vb.tnil_cons(-G: Type, -h: V.Text, -t: List<&2, V.Text>, e: {Nil{} == h <> t : List<&2, V.Text>}) -> G:
  %e : vb.TLC(_, G)
  Unit{}

def vb.TLC2(xs: List<&2, V.Text>, G: Type) -> Type:
  match xs:
    case Nil{}:
      G
    case h <> t:
      Unit

def vb.tcons_nil(-G: Type, -h: V.Text, -t: List<&2, V.Text>, e: {h <> t == Nil{} : List<&2, V.Text>}) -> G:
  %e : vb.TLC2(_, G)
  Unit{}

def vb.app_nil(xs: List<&2, Nat>) -> {List.append(&2, Nat, xs, Nil{}) == xs : List<&2, Nat>}:
  match xs:
    case Nil{}:
      {==}
    case h <> t:
      %vb.app_nil(t) : {h <> List.append(&2, Nat, t, Nil{}) == h <> _ : List<&2, Nat>}
      {==}

def vb.app_assoc(a: List<&2, Nat>, -b: List<&2, Nat>, -c: List<&2, Nat>) ->
  {List.append(&2, Nat, List.append(&2, Nat, a, b), c) == List.append(&2, Nat, a, List.append(&2, Nat, b, c)) : List<&2, Nat>}:
  match a:
    case Nil{}:
      {==}
    case +h <> t:
      Equal.cong(List<&2, Nat>, List<&2, Nat>, z => h <> z,
        List.append(&2, Nat, List.append(&2, Nat, t, b), c),
        List.append(&2, Nat, t, List.append(&2, Nat, b, c)),
        vb.app_assoc(t, b, c))

def vb.rev_go_app(a: List<&2, Nat>, -b: List<&2, Nat>, -acc: List<&2, Nat>) ->
  {List.reverse.go(&2, Nat, List.append(&2, Nat, a, b), acc) == List.reverse.go(&2, Nat, b, List.reverse.go(&2, Nat, a, acc)) : List<&2, Nat>}:
  match a:
    case Nil{}:
      {==}
    case h <> t:
      vb.rev_go_app(t, b, h <> acc)

def vb.rev_acc(x: List<&2, Nat>, -acc: List<&2, Nat>) ->
  {List.reverse.go(&2, Nat, x, acc) == List.append(&2, Nat, List.reverse.go(&2, Nat, x, Nil{}), acc) : List<&2, Nat>}:
  match x:
    case Nil{}:
      {==}
    case +h <> +t:
      +r = List.reverse.go(&2, Nat, t, Nil{})
      +left = vb.rev_acc(t, h <> acc)
      +right = vb.rev_acc(t, h <> Nil{})
      +e_lr = Equal.cong(List<&2, Nat>, List<&2, Nat>, z => List.append(&2, Nat, z, acc),
        List.reverse.go(&2, Nat, t, h <> Nil{}),
        List.append(&2, Nat, r, h <> Nil{}),
        right)
      Equal.trans(List<&2, Nat>, List.reverse.go(&2, Nat, h <> t, acc),
        List.append(&2, Nat, r, h <> acc),
        List.append(&2, Nat, List.reverse.go(&2, Nat, h <> t, Nil{}), acc),
        left,
        Equal.trans(List<&2, Nat>, List.append(&2, Nat, r, h <> acc),
          List.append(&2, Nat, List.append(&2, Nat, r, [h]), acc),
          List.append(&2, Nat, List.reverse.go(&2, Nat, h <> t, Nil{}), acc),
          Equal.sym(List<&2, Nat>, List.append(&2, Nat, List.append(&2, Nat, r, [h]), acc),
            List.append(&2, Nat, r, h <> acc),
            vb.app_assoc(r, [h], acc)),
          Equal.sym(List<&2, Nat>, List.append(&2, Nat, List.reverse.go(&2, Nat, h <> t, Nil{}), acc),
            List.append(&2, Nat, List.append(&2, Nat, r, [h]), acc),
            e_lr)))

def vb.rev_cons(+h: Nat, +t: List<&2, Nat>) ->
  {List.reverse(&2, Nat, h <> t) == List.append(&2, Nat, List.reverse(&2, Nat, t), [h]) : List<&2, Nat>}:
  %vb.rev_acc(t, h <> Nil{}) :
    {List.reverse.go(&2, Nat, t, h <> Nil{}) == _ : List<&2, Nat>}
  {==}
