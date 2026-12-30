import Base
import ../../bend/kin.bend as K

type Link is Data:
  Link{child: String, parent: String}

def links(cs: List<&2, String>, ps: List<&2, String>) -> List<&2, Link>:
  match cs ps:
    case Nil{} Nil{}:
      []
    case Nil{} Con{p, pt}:
      []
    case Con{c, ct} Nil{}:
      []
    case Con{c, ct} Con{p, pt}:
      Link{c, p} <> links(ct, pt)

def link_is(l: Link, +c: String, +p: String) -> Bool:
  match l:
    case Link{x, y}:
      Bool.and(String.eq(x, c), String.eq(y, p))

def linked(ls: List<&2, Link>, +c: String, +p: String) -> Bool:
  match ls:
    case Nil{}:
      False{}
    case l <> t:
      Bool.or(link_is(l, c, p), linked(t, c, p))

def has_edge(cs: List<&2, String>, ps: List<&2, String>, +c: String, +p: String) -> Bool:
  linked(links(cs, ps), c, p)

def mentions(xs: List<&2, String>, +a: String) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(String.eq(x, a), mentions(t, a))

def admits(+s: String, +t: String, +cs: List<&2, String>, +ps: List<&2, String>) -> Bool:
  Bool.and(Bool.not(String.eq(s, t)), Bool.or(has_edge(cs, ps, s, t), has_edge(cs, ps, t, s)))
