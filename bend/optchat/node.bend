import Base
import ./bits.bend as OBits

type Node is Data:
  Node{l: Nat, i: List<&2, Bool>}

def Node.lvl(n: Node) -> Nat:
  match n:
    case Node{l, i}:
      l

def Node.start(n: Node) -> Nat:
  match n:
    case Node{l, i}:
      OBits.shl(l, OBits.Bits.val(i))

def Node.count(n: Node) -> Nat:
  match n:
    case Node{l, i}:
      OBits.pow2(l)

def Node.leaf(t: List<&2, Bool>) -> Node:
  Node{0n, t}

def Node.parent(n: Node) -> Node:
  match n:
    case Node{l, i}:
      Node{1n+l, OBits.Bits.up(i)}

def Node.sib(a: Node, b: Node) -> Bool:
  match a b:
    case Node{la, ia} Node{lb, ib}:
      +ja = ia
      +jb = ib
      Bool.and(Nat.is_eq(la, lb), Bool.and(Bool.not(OBits.Bits.low(ja)), Bool.and(OBits.Bits.low(jb), OBits.Bits.eq(OBits.Bits.up(ja), OBits.Bits.up(jb)))))

def Node.eq(a: Node, b: Node) -> Bool:
  match a b:
    case Node{la, ia} Node{lb, ib}:
      Bool.and(Nat.is_eq(la, lb), OBits.Bits.same(ia, ib))

def Node.lt(a: Node, b: Node) -> Bool:
  match a b:
    case Node{+la, ia} Node{+lb, ib}:
      Bool.or(Nat.is_lt(la, lb), Bool.and(Nat.is_eq(la, lb), Cmp.is_lt(OBits.Bits.cmp(ia, ib))))

def Nodes.has(xs: List<&2, Node>, +x: Node) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case h <> t:
      Bool.or(Node.eq(h, x), Nodes.has(t, x))

def Nodes.keep(k: Bool, +h: Node, t: List<&2, Node>) -> List<&2, Node>:
  match k:
    case False{}:
      t
    case True{}:
      h <> t

def Nodes.del(xs: List<&2, Node>, +x: Node) -> List<&2, Node>:
  match xs:
    case Nil{}:
      Nil{}
    case +h <> t:
      Nodes.keep(Bool.not(Node.eq(h, x)), h, Nodes.del(t, x))

def Nodes.ins.at(here: Bool, same: Bool, +x: Node, +h: Node, t: List<&2, Node>, rec: List<&2, Node>) -> List<&2, Node>:
  match here same:
    case True{} _:
      x <> h <> t
    case False{} True{}:
      h <> t
    case False{} False{}:
      h <> rec

def Nodes.ins(xs: List<&2, Node>, +x: Node) -> List<&2, Node>:
  match xs:
    case Nil{}:
      [x]
    case +h <> +t:
      Nodes.ins.at(Node.lt(x, h), Node.eq(x, h), x, h, t, Nodes.ins(t, x))

def Nodes.add(xs: List<&2, Node>, +x: Node) -> List<&2, Node>:
  +ys = xs
  Nodes.keep(Bool.not(Nodes.has(ys, x)), x, ys)

def Bits.flip(bs: List<&2, Bool>) -> List<&2, Bool>:
  match bs:
    case Nil{}:
      [True{}]
    case False{} <> t:
      True{} <> t
    case True{} <> t:
      match t:
        case Nil{}:
          Nil{}
        case h <> r:
          False{} <> h <> r

def Node.sibling(n: Node) -> Node:
  match n:
    case Node{l, i}:
      Node{l, Bits.flip(i)}
