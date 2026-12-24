import Base
import ../../../../bend/admission.bend as Ad
import ../../../../laws/admission.bend as Admission

def pat.get(pre: List<&2, Ad.Tk>, +t: Ad.Tk, +post: List<&2, Ad.Tk>) -> {Ad.get(List.append(&2, Ad.Tk, pre, t <> post), List.length(&2, Ad.Tk, pre)) == Some{t} : Maybe<&2, Ad.Tk>}:
  match pre:
    case Nil{}:
      {==}
    case h <> r:
      pat.get(r, t, post)

def pat.got(+pre: List<&2, Ad.Tk>, +t: Ad.Tk, +post: List<&2, Ad.Tk>) -> {Some{t} == Ad.get(List.append(&2, Ad.Tk, pre, t <> post), List.length(&2, Ad.Tk, pre)) : Maybe<&2, Ad.Tk>}:
  Equal.sym(Maybe<&2, Ad.Tk>, Ad.get(List.append(&2, Ad.Tk, pre, t <> post), List.length(&2, Ad.Tk, pre)), Some{t}, pat.get(pre, t, post))

def pat.put(pre: List<&2, Ad.Tk>, +c: Ad.Cls, +s: Ad.Sts, +post: List<&2, Ad.Tk>, +x: Ad.Sts) -> {Ad.put(List.append(&2, Ad.Tk, pre, Ad.Tk{c, s} <> post), List.length(&2, Ad.Tk, pre), x) == List.append(&2, Ad.Tk, pre, Ad.Tk{c, x} <> post) : List<&2, Ad.Tk>}:
  match pre:
    case Nil{}:
      {==}
    case h <> r:
      match h:
        case Ad.Tk{+hc, +hs}:
          %pat.put(r, c, s, post, x) : {Ad.Tk{hc, hs} <> Ad.put(List.append(&2, Ad.Tk, r, Ad.Tk{c, s} <> post), List.length(&2, Ad.Tk, r), x) == Ad.Tk{hc, hs} <> _ : List<&2, Ad.Tk>}
          {==}

def pat.last.go(r: List<&2, Ad.Tk>, a: Ad.Tk, +t: Ad.Tk) -> {Admission.adm_last.go(List.append(&2, Ad.Tk, r, [t]), a) == Some{t} : Maybe<&2, Ad.Tk>}:
  match r:
    case Nil{}:
      {==}
    case b <> v:
      pat.last.go(v, b, t)

def pat.last(a: List<&2, Ad.Tk>, +t: Ad.Tk) -> {Admission.adm_last(List.append(&2, Ad.Tk, a, [t])) == Some{t} : Maybe<&2, Ad.Tk>}:
  match a:
    case Nil{}:
      {==}
    case b <> v:
      pat.last.go(v, b, t)

def pat.lasted(+a: List<&2, Ad.Tk>, +t: Ad.Tk) -> {Some{t} == Admission.adm_last(List.append(&2, Ad.Tk, a, [t])) : Maybe<&2, Ad.Tk>}:
  Equal.sym(Maybe<&2, Ad.Tk>, Admission.adm_last(List.append(&2, Ad.Tk, a, [t])), Some{t}, pat.last(a, t))
