import Base
import ../../bend/doc_lines.bend as Dl
import ../../laws/doc_lines.bend as DocLines

def ecn.app(a: List<&2, Dl.B>, +b: List<&2, Dl.B>) -> {Dl.lfs(List.append(&2, Dl.B, a, b)) == Nat.add(Dl.lfs(a), Dl.lfs(b)) : Nat}:
  match a:
    case Nil{}:
      {==}
    case x <> t:
      match x:
        case Dl.A{}:
          ecn.app(t, b)
        case Dl.R{}:
          ecn.app(t, b)
        case Dl.N{}:
          %ecn.app(t, b) : {1n+Dl.lfs(List.append(&2, Dl.B, t, b)) == 1n+_ : Nat}
          {==}

def DocLines.edit_count_is_newlines(a, b):
  (ecn.app(a, b), {==})
