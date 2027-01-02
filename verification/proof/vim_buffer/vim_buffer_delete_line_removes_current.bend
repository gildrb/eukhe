import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_delete_line_removes_current(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text:
        case V.Txt{above, left, right, below}:
          match above:
            case Nil{}:
              match below:
                case Nil{}:
                  {==}
                case h <> tail:
                  {==}
            case +h <> +tail:
              match below:
                case Nil{}:
                  +rev = B.vb.rev_cons(h, tail)
                  +rhs_unfold = (Equal.cong(List<&2, Nat>, List<&2, Nat>, z => List.append(&2, Nat, z, Nil{}),
                    List.reverse(&2, Nat, h <> tail),
                    List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> Nil{}),
                    rev))
                  +app = B.vb.app_nil(List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> Nil{}))
                  Equal.sym(List<&2, Nat>, List.append(&2, Nat, List.reverse(&2, Nat, h <> tail), Nil{}),
                    List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> Nil{}),
                    Equal.trans(List<&2, Nat>,
                      List.append(&2, Nat, List.reverse(&2, Nat, h <> tail), Nil{}),
                      List.append(&2, Nat, List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> Nil{}), Nil{}),
                      List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> Nil{}),
                      rhs_unfold,
                      app))
                case hb <> tb:
                  {==}
