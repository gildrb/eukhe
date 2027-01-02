import Base
import ../bend/vim_buffer.bend as V

type Sides is Data:
  Sd{above: List<&2, Nat>, below: List<&2, Nat>}

type Frame is Data:
  Fr{clip: Maybe<&2, Nat>, undo: List<&2, V.Text>, redo: List<&2, V.Text>}

type History is Data:
  Hs{undo: List<&2, V.Text>, redo: List<&2, V.Text>}

def vb_text(b: V.Buffer) -> V.Text:
  match b:
    case V.Buf{text, _, _, _}:
      text

def vb_clip(b: V.Buffer) -> Maybe<&2, Nat>:
  match b:
    case V.Buf{_, clip, _, _}:
      clip

def vb_undo(b: V.Buffer) -> List<&2, V.Text>:
  match b:
    case V.Buf{_, _, undo, _}:
      undo

def vb_redo(b: V.Buffer) -> List<&2, V.Text>:
  match b:
    case V.Buf{_, _, _, redo}:
      redo

def vb_frame(b: V.Buffer) -> Frame:
  match b:
    case V.Buf{_, clip, undo, redo}:
      Fr{clip, undo, redo}

def vb_history(b: V.Buffer) -> History:
  match b:
    case V.Buf{_, _, undo, redo}:
      Hs{undo, redo}

def vb_line_len(b: V.Buffer) -> Nat:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{_, left, right, _}:
          Nat.add(left, right)

def vb_cursor_col(b: V.Buffer) -> Nat:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{_, left, _, _}:
          left

def vb_chars_after(b: V.Buffer) -> Nat:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{_, _, right, _}:
          right

def vb_lines_above(b: V.Buffer) -> List<&2, Nat>:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{above, _, _, _}:
          above

def vb_lines_below(b: V.Buffer) -> List<&2, Nat>:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{_, _, _, below}:
          below

def vb_cursor_row(b: V.Buffer) -> Nat:
  List.length(&2, Nat, vb_lines_above(b))

def vb_sides(+b: V.Buffer) -> Sides:
  Sd{vb_lines_above(b), vb_lines_below(b)}

def vb_down_row(+b: V.Buffer) -> Nat:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{above, _, _, below}:
          match below:
            case Nil{}:
              List.length(&2, Nat, above)
            case h <> tail:
              1n+List.length(&2, Nat, above)

def vb_text_lines(t: V.Text) -> List<&2, Nat>:
  match t:
    case V.Txt{above, left, right, below}:
      List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(left, right) <> below)

def vb_lines_of(b: V.Buffer) -> List<&2, Nat>:
  match b:
    case V.Buf{text, _, _, _}:
      vb_text_lines(text)

def vb_dd_lines(b: V.Buffer) -> List<&2, Nat>:
  match b:
    case V.Buf{text, _, _, _}:
      match text:
        case V.Txt{above, _, _, below}:
          match above:
            case Nil{}:
              match below:
                case Nil{}:
                  [0n]
                case h <> tail:
                  h <> tail
            case h <> tail:
              List.append(&2, Nat, List.reverse(&2, Nat, h <> tail), below)

def vb_put_expected(b: V.Buffer) -> List<&2, Nat>:
  match b:
    case V.Buf{text, clip, _, _}:
      match text clip:
        case V.Txt{above, left, right, below} None{}:
          List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(left, right) <> below)
        case V.Txt{above, left, right, below} Some{len}:
          List.append(&2, Nat, List.reverse(&2, Nat, above), Nat.add(left, right) <> (len <> below))

law vim_buffer_motion_keeps_text:
  for +b: V.Buffer
  for +m: V.Motion
  {vb_lines_of(V.motion(b, m)) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_motion_keeps_frame:
  for +b: V.Buffer
  for +m: V.Motion
  {vb_frame(V.motion(b, m)) == vb_frame(b) : Frame}

law vim_buffer_move_left_column:
  for +b: V.Buffer
  {vb_cursor_col(V.motion(b, V.MoveLeft{})) == Nat.sub(vb_cursor_col(b), 1n) : Nat}

law vim_buffer_move_right_column:
  for +b: V.Buffer
  for +r: Nat
  for h: {vb_chars_after(b) == 1n+r : Nat}
  {vb_cursor_col(V.motion(b, V.MoveRight{})) == 1n+vb_cursor_col(b) : Nat}

law vim_buffer_move_right_at_end_stays:
  for +b: V.Buffer
  for h: {vb_chars_after(b) == 0n : Nat}
  {V.motion(b, V.MoveRight{}) == b : V.Buffer}

law vim_buffer_move_left_at_start_stays:
  for +b: V.Buffer
  for h: {vb_cursor_col(b) == 0n : Nat}
  {V.motion(b, V.MoveLeft{}) == b : V.Buffer}

law vim_buffer_move_home_column:
  for +b: V.Buffer
  {vb_cursor_col(V.motion(b, V.MoveLineStart{})) == 0n : Nat}

law vim_buffer_move_end_column:
  for +b: V.Buffer
  {vb_cursor_col(V.motion(b, V.MoveLineEnd{})) == vb_line_len(b) : Nat}

law vim_buffer_move_down_row:
  for +b: V.Buffer
  {vb_cursor_row(V.motion(b, V.MoveDown{})) == vb_down_row(b) : Nat}

law vim_buffer_move_up_row:
  for +b: V.Buffer
  {vb_cursor_row(V.motion(b, V.MoveUp{})) == Nat.sub(vb_cursor_row(b), 1n) : Nat}

law vim_buffer_move_up_at_top_stays:
  for +b: V.Buffer
  for h: {vb_lines_above(b) == Nil{} : List<&2, Nat>}
  {V.motion(b, V.MoveUp{}) == b : V.Buffer}

law vim_buffer_move_down_at_bottom_stays:
  for +b: V.Buffer
  for h: {vb_lines_below(b) == Nil{} : List<&2, Nat>}
  {V.motion(b, V.MoveDown{}) == b : V.Buffer}

law vim_buffer_x_deletes_one:
  for +b: V.Buffer
  for +r: Nat
  for h: {vb_chars_after(b) == 1n+r : Nat}
  {vb_line_len(V.delete_char(b)) == Nat.sub(vb_line_len(b), 1n) : Nat}

law vim_buffer_x_at_end_stays:
  for +b: V.Buffer
  for h: {vb_chars_after(b) == 0n : Nat}
  {V.delete_char(b) == b : V.Buffer}

law vim_buffer_x_keeps_flanks:
  for +b: V.Buffer
  {vb_sides(V.delete_char(b)) == vb_sides(b) : Sides}

law vim_buffer_x_keeps_cursor:
  for +b: V.Buffer
  {vb_cursor_col(V.delete_char(b)) == vb_cursor_col(b) : Nat}

law vim_buffer_X_deletes_one:
  for +b: V.Buffer
  for +l: Nat
  for h: {vb_cursor_col(b) == 1n+l : Nat}
  {vb_line_len(V.delete_before(b)) == Nat.sub(vb_line_len(b), 1n) : Nat}

law vim_buffer_X_steps_left:
  for +b: V.Buffer
  {vb_cursor_col(V.delete_before(b)) == Nat.sub(vb_cursor_col(b), 1n) : Nat}

law vim_buffer_X_at_start_stays:
  for +b: V.Buffer
  for h: {vb_cursor_col(b) == 0n : Nat}
  {V.delete_before(b) == b : V.Buffer}

law vim_buffer_X_keeps_flanks:
  for +b: V.Buffer
  {vb_sides(V.delete_before(b)) == vb_sides(b) : Sides}

law vim_buffer_delete_to_end_truncates:
  for +b: V.Buffer
  {vb_line_len(V.delete_to_end(b)) == vb_cursor_col(b) : Nat}

law vim_buffer_delete_to_end_no_tail_stays:
  for +b: V.Buffer
  for h: {vb_chars_after(b) == 0n : Nat}
  {V.delete_to_end(b) == b : V.Buffer}

law vim_buffer_delete_to_end_clears_tail:
  for +b: V.Buffer
  {vb_chars_after(V.delete_to_end(b)) == 0n : Nat}

law vim_buffer_delete_to_end_keeps_cursor:
  for +b: V.Buffer
  {vb_cursor_col(V.delete_to_end(b)) == vb_cursor_col(b) : Nat}

law vim_buffer_delete_to_end_keeps_flanks:
  for +b: V.Buffer
  {vb_sides(V.delete_to_end(b)) == vb_sides(b) : Sides}

law vim_buffer_delete_line_yanks:
  for +b: V.Buffer
  {vb_clip(V.delete_line(b)) == Some{vb_line_len(b)} : Maybe<&2, Nat>}

law vim_buffer_delete_line_removes_current:
  for +b: V.Buffer
  {vb_lines_of(V.delete_line(b)) == vb_dd_lines(b) : List<&2, Nat>}

law vim_buffer_yank_line_keeps_text:
  for +b: V.Buffer
  {vb_text(V.yank_line(b)) == vb_text(b) : V.Text}

law vim_buffer_yank_line_sets_clip:
  for +b: V.Buffer
  {vb_clip(V.yank_line(b)) == Some{vb_line_len(b)} : Maybe<&2, Nat>}

law vim_buffer_yank_line_keeps_history:
  for +b: V.Buffer
  {vb_history(V.yank_line(b)) == vb_history(b) : History}

law vim_buffer_put_keeps_clip:
  for +b: V.Buffer
  {vb_clip(V.put_line(b)) == vb_clip(b) : Maybe<&2, Nat>}

law vim_buffer_put_inserts_line:
  for +b: V.Buffer
  {vb_lines_of(V.put_line(b)) == vb_put_expected(b) : List<&2, Nat>}

law vim_buffer_undo_empty_stays:
  for +b: V.Buffer
  for h: {vb_undo(b) == Nil{} : List<&2, V.Text>}
  {V.undo_step(b) == b : V.Buffer}

law vim_buffer_redo_empty_stays:
  for +b: V.Buffer
  for h: {vb_redo(b) == Nil{} : List<&2, V.Text>}
  {V.redo_step(b) == b : V.Buffer}

law vim_buffer_undo_redo_round_trip:
  for +b: V.Buffer
  for +prev: V.Text
  for +rest: List<&2, V.Text>
  for h: {vb_undo(b) == prev <> rest : List<&2, V.Text>}
  {V.redo_step(V.undo_step(b)) == b : V.Buffer}

law vim_buffer_redo_undo_round_trip:
  for +b: V.Buffer
  for +next: V.Text
  for +rest: List<&2, V.Text>
  for h: {vb_redo(b) == next <> rest : List<&2, V.Text>}
  {V.undo_step(V.redo_step(b)) == b : V.Buffer}

law vim_buffer_put_undo_restores:
  for +b: V.Buffer
  for +len: Nat
  for h: {vb_clip(b) == Some{len} : Maybe<&2, Nat>}
  {vb_lines_of(V.undo_step(V.put_line(b))) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_put_redo_restores:
  for +b: V.Buffer
  for +len: Nat
  for h: {vb_clip(b) == Some{len} : Maybe<&2, Nat>}
  {vb_lines_of(V.redo_step(V.undo_step(V.put_line(b)))) == vb_lines_of(V.put_line(b)) : List<&2, Nat>}

law vim_buffer_two_puts_undo_restores:
  for +b: V.Buffer
  for +len: Nat
  for h: {vb_clip(b) == Some{len} : Maybe<&2, Nat>}
  {vb_lines_of(V.undo_step(V.undo_step(V.put_line(V.put_line(b))))) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_two_puts_redo_restores:
  for +b: V.Buffer
  for +len: Nat
  for h: {vb_clip(b) == Some{len} : Maybe<&2, Nat>}
  {vb_lines_of(V.redo_step(V.redo_step(V.undo_step(V.undo_step(V.put_line(V.put_line(b))))))) == vb_lines_of(V.put_line(V.put_line(b))) : List<&2, Nat>}

law vim_buffer_x_undo_restores:
  for +b: V.Buffer
  for +r: Nat
  for h: {vb_chars_after(b) == 1n+r : Nat}
  {vb_lines_of(V.undo_step(V.delete_char(b))) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_X_undo_restores:
  for +b: V.Buffer
  for +l: Nat
  for h: {vb_cursor_col(b) == 1n+l : Nat}
  {vb_lines_of(V.undo_step(V.delete_before(b))) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_delete_to_end_undo_restores:
  for +b: V.Buffer
  for +r: Nat
  for h: {vb_chars_after(b) == 1n+r : Nat}
  {vb_lines_of(V.undo_step(V.delete_to_end(b))) == vb_lines_of(b) : List<&2, Nat>}

law vim_buffer_delete_line_undo_restores:
  for +b: V.Buffer
  {vb_lines_of(V.undo_step(V.delete_line(b))) == vb_lines_of(b) : List<&2, Nat>}
