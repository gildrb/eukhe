import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def VB.vim_buffer_put_inserts_line(b):
  match b:
    case V.Buf{text, clip, undo, redo}:
      match text clip:
        case V.Txt{above, left, right, below} None{}:
          {==}
        case V.Txt{+above, left, right, +below} Some{+len}:
          +cur = Nat.add(left, right)
          +lhs_to = (Equal.cong(List<&2, Nat>, List<&2, Nat>, z => List.append(&2, Nat, z, len <> below),
            List.reverse(&2, Nat, cur <> above),
            List.append(&2, Nat, List.reverse(&2, Nat, above), cur <> Nil{}),
            B.vb.rev_cons(cur, above)))
          Equal.trans(List<&2, Nat>, List.append(&2, Nat, List.reverse(&2, Nat, cur <> above), len <> below),
            List.append(&2, Nat, List.append(&2, Nat, List.reverse(&2, Nat, above), cur <> Nil{}), len <> below),
            List.append(&2, Nat, List.reverse(&2, Nat, above), cur <> (len <> below)),
            lhs_to,
            B.vb.app_assoc(List.reverse(&2, Nat, above), cur <> Nil{}, len <> below))
