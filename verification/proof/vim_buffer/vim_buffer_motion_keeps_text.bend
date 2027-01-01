import Base
import ../../laws/vim_buffer.bend as VB
import ../../bend/vim_buffer.bend as V
import ./base.bend as B

def mt.left(t: V.Text) -> {VB.vb_text_lines(V.move_left_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{above, 0n, right, below}:
      {==}
    case V.Txt{above, 1n+p, right, below}:
      %B.vb.add_succ_r(p, right) :
        {List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(p, 1n+right) <> below)
         == List.append(&2, Nat, List.reverse(&2, Nat, above), _ <> below) : List<&2, Nat>}
      {==}

def mt.right(t: V.Text) -> {VB.vb_text_lines(V.move_right_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{above, left, 0n, below}:
      {==}
    case V.Txt{above, left, 1n+p, below}:
      %Equal.sym(Nat, Nat.add(left, 1n+p), 1n+Nat.add(left, p), B.vb.add_succ_r(left, p)) :
        {List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(1n+left, p) <> below)
         == List.append(&2, Nat, List.reverse(&2, Nat, above), _ <> below) : List<&2, Nat>}
      {==}

def mt.up(t: V.Text) -> {VB.vb_text_lines(V.move_up_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{above, left, right, below}:
      match above:
        case Nil{}:
          {==}
        case +h <> +tail:
          +r = List.reverse(&2, Nat, tail)
          +b0 = {Nat.add(left, right) <> below : List<&2, Nat>}
          +assoc_sym = (Equal.sym(List<&2, Nat>, List.append(&2, Nat, List.append(&2, Nat, r, h <> Nil{}), b0),
            List.append(&2, Nat, r, List.append(&2, Nat, h <> Nil{}, b0)),
            B.vb.app_assoc(r, h <> Nil{}, b0)))
          +cong_before = (Equal.cong(List<&2, Nat>, List<&2, Nat>, z => List.append(&2, Nat, z, b0),
            List.reverse(&2, Nat, h <> tail), List.append(&2, Nat, r, h <> Nil{}), B.vb.rev_cons(h, tail)))
          +sym_before = (Equal.sym(List<&2, Nat>, List.append(&2, Nat, List.reverse(&2, Nat, h <> tail), b0),
            List.append(&2, Nat, List.append(&2, Nat, r, h <> Nil{}), b0),
            cong_before))
          Equal.trans(List<&2, Nat>, List.append(&2, Nat, List.reverse(&2, Nat, tail), h <> b0),
            List.append(&2, Nat, List.append(&2, Nat, r, h <> Nil{}), b0),
            List.append(&2, Nat, List.reverse(&2, Nat, h <> tail), b0),
            assoc_sym,
            sym_before)

def mt.down(t: V.Text) -> {VB.vb_text_lines(V.move_down_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{+above, left, right, below}:
      match below:
        case Nil{}:
          {==}
        case +h <> +tail:
          +cur = Nat.add(left, right)
          +r = List.reverse(&2, Nat, above)
          +cong_after = (Equal.cong(List<&2, Nat>, List<&2, Nat>, z => List.append(&2, Nat, z, h <> tail),
            List.reverse(&2, Nat, cur <> above), List.append(&2, Nat, r, cur <> Nil{}), B.vb.rev_cons(cur, above)))
          Equal.trans(List<&2, Nat>, List.append(&2, Nat, List.reverse(&2, Nat, cur <> above), h <> tail),
            List.append(&2, Nat, List.append(&2, Nat, r, cur <> Nil{}), h <> tail),
            List.append(&2, Nat, r, cur <> (h <> tail)),
            cong_after,
            B.vb.app_assoc(r, cur <> Nil{}, h <> tail))

def mt.start(t: V.Text) -> {VB.vb_text_lines(V.move_start_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{above, left, right, below}:
      {==}

def mt.end(t: V.Text) -> {VB.vb_text_lines(V.move_end_text(t)) == VB.vb_text_lines(t) : List<&2, Nat>}:
  match t:
    case V.Txt{above, left, right, below}:
      +cur = Nat.add(left, right)
      %B.vb.add_zero(cur) :
        {List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(cur, 0n) <> below)
         == List.append(&2, Nat, List.reverse(&2, Nat, above), _ <> below) : List<&2, Nat>}
      {==}

def VB.vim_buffer_motion_keeps_text(b, m):
  match b m:
    case V.Buf{text, clip, undo, redo} V.MoveLeft{}:
      mt.left(text)
    case V.Buf{text, clip, undo, redo} V.MoveRight{}:
      mt.right(text)
    case V.Buf{text, clip, undo, redo} V.MoveUp{}:
      mt.up(text)
    case V.Buf{text, clip, undo, redo} V.MoveDown{}:
      mt.down(text)
    case V.Buf{text, clip, undo, redo} V.MoveLineStart{}:
      mt.start(text)
    case V.Buf{text, clip, undo, redo} V.MoveLineEnd{}:
      mt.end(text)
