import Base

type Text is Data:
  Txt{above: List<&2, Nat>, left: Nat, right: Nat, below: List<&2, Nat>}

type Buffer is Data:
  Buf{text: Text, clip: Maybe<&2, Nat>, undo: List<&2, Text>, redo: List<&2, Text>}

type Motion is Data:
  MoveLeft{}
  MoveRight{}
  MoveUp{}
  MoveDown{}
  MoveLineStart{}
  MoveLineEnd{}

def text_len(t: Text) -> Nat:
  match t:
    case Txt{_, left, right, _}:
      Nat.add(left, right)

def move_left_text(t: Text) -> Text:
  match t:
    case Txt{above, 0n, right, below}:
      Txt{above, 0n, right, below}
    case Txt{above, 1n+p, right, below}:
      Txt{above, p, 1n+right, below}

def move_right_text(t: Text) -> Text:
  match t:
    case Txt{above, left, 0n, below}:
      Txt{above, left, 0n, below}
    case Txt{above, left, 1n+p, below}:
      Txt{above, 1n+left, p, below}

def move_start_text(t: Text) -> Text:
  match t:
    case Txt{above, left, right, below}:
      Txt{above, 0n, Nat.add(left, right), below}

def move_end_text(t: Text) -> Text:
  match t:
    case Txt{above, left, right, below}:
      Txt{above, Nat.add(left, right), 0n, below}

def move_up_text(t: Text) -> Text:
  match t:
    case Txt{above, left, right, below}:
      match above:
        case Nil{}:
          Txt{Nil{}, left, right, below}
        case h <> tail:
          Txt{tail, 0n, h, Nat.add(left, right) <> below}

def move_down_text(t: Text) -> Text:
  match t:
    case Txt{above, left, right, below}:
      match below:
        case Nil{}:
          Txt{above, left, right, Nil{}}
        case h <> tail:
          Txt{Nat.add(left, right) <> above, 0n, h, tail}

def motion(b: Buffer, m: Motion) -> Buffer:
  match b m:
    case Buf{text, clip, undo, redo} MoveLeft{}:
      Buf{move_left_text(text), clip, undo, redo}
    case Buf{text, clip, undo, redo} MoveRight{}:
      Buf{move_right_text(text), clip, undo, redo}
    case Buf{text, clip, undo, redo} MoveUp{}:
      Buf{move_up_text(text), clip, undo, redo}
    case Buf{text, clip, undo, redo} MoveDown{}:
      Buf{move_down_text(text), clip, undo, redo}
    case Buf{text, clip, undo, redo} MoveLineStart{}:
      Buf{move_start_text(text), clip, undo, redo}
    case Buf{text, clip, undo, redo} MoveLineEnd{}:
      Buf{move_end_text(text), clip, undo, redo}

def text_of(b: Buffer) -> Text:
  match b:
    case Buf{text, _, _, _}:
      text

def delete_char_text(t: Text) -> Maybe<&2, Text>:
  match t:
    case Txt{above, left, 0n, below}:
      None{}
    case Txt{above, left, 1n+r, below}:
      Some{Txt{above, left, r, below}}

def delete_before_text(t: Text) -> Maybe<&2, Text>:
  match t:
    case Txt{above, 0n, right, below}:
      None{}
    case Txt{above, 1n+l, right, below}:
      Some{Txt{above, l, right, below}}

def delete_to_end_text(t: Text) -> Maybe<&2, Text>:
  match t:
    case Txt{above, left, 0n, below}:
      None{}
    case Txt{above, left, 1n+r, below}:
      Some{Txt{above, left, 0n, below}}

def record(b: Buffer, t: Text) -> Buffer:
  match b:
    case Buf{text, clip, undo, _}:
      Buf{t, clip, text <> undo, Nil{}}

def apply_text_change(b: Buffer, m: Maybe<&2, Text>) -> Buffer:
  match m:
    case None{}:
      b
    case Some{t}:
      record(b, t)

def delete_char(+b: Buffer) -> Buffer:
  apply_text_change(b, delete_char_text(text_of(b)))

def delete_before(+b: Buffer) -> Buffer:
  apply_text_change(b, delete_before_text(text_of(b)))

def delete_to_end(+b: Buffer) -> Buffer:
  apply_text_change(b, delete_to_end_text(text_of(b)))

def delete_line(+b: Buffer) -> Buffer:
  match b:
    case Buf{+text, _, undo, _}:
      match text:
        case Txt{above, left, right, below}:
          match above:
            case Nil{}:
              match below:
                case Nil{}:
                  Buf{Txt{Nil{}, 0n, 0n, Nil{}}, Some{Nat.add(left, right)}, text <> undo, Nil{}}
                case h <> tail:
                  Buf{Txt{Nil{}, 0n, h, tail}, Some{Nat.add(left, right)}, text <> undo, Nil{}}
            case h <> tail:
              match below:
                case Nil{}:
                  Buf{Txt{tail, 0n, h, Nil{}}, Some{Nat.add(left, right)}, text <> undo, Nil{}}
                case hb <> tb:
                  Buf{Txt{h <> tail, 0n, hb, tb}, Some{Nat.add(left, right)}, text <> undo, Nil{}}

def yank_line(b: Buffer) -> Buffer:
  match b:
    case Buf{+text, _, undo, redo}:
      Buf{text, Some{text_len(text)}, undo, redo}

def put_line(+b: Buffer) -> Buffer:
  match b:
    case Buf{+text, clip, undo, redo}:
      match text clip:
        case Txt{above, left, right, below} None{}:
          Buf{text, None{}, undo, redo}
        case Txt{above, left, right, below} Some{len}:
          record(Buf{text, clip, undo, redo}, Txt{Nat.add(left, right) <> above, 0n, len, below})

def undo_step(b: Buffer) -> Buffer:
  match b:
    case Buf{text, clip, undo, redo}:
      match undo:
        case Nil{}:
          Buf{text, clip, Nil{}, redo}
        case prev <> rest:
          Buf{prev, clip, rest, text <> redo}

def redo_step(b: Buffer) -> Buffer:
  match b:
    case Buf{text, clip, undo, redo}:
      match redo:
        case Nil{}:
          Buf{text, clip, undo, Nil{}}
        case next <> rest:
          Buf{next, clip, text <> undo, rest}
