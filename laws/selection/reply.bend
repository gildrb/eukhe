import Base
import ../../bend/selection.bend as M
import ../../bend/ffi_selection.bend as F
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase
import ../selection.bend as Selection

type SlFrame is Data:
  SlFrame{row: Nat, from: Nat, nl: Bool, fwd: Bool}

def sl_frame(p: M.Piece) -> SlFrame:
  match p:
    case M.Piece{row, +from, to, nl}:
      SlFrame{row, from, nl, Nat.is_le(from, to)}

def sl_frame_list(ps: List<&2, M.Piece>) -> List<&2, SlFrame>:
  match ps:
    case Nil{}:
      Nil{}
    case Con{p, rest}:
      sl_frame(p) <> sl_frame_list(rest)

def sl_frames.m(c: Maybe<&2, List<&2, M.Piece>>) -> Maybe<&2, List<&2, SlFrame>>:
  match c:
    case None{}:
      None{}
    case Some{ps}:
      Some{sl_frame_list(ps)}

def sl_frames(r: M.Res) -> Maybe<&2, List<&2, SlFrame>>:
  match r:
    case M.Res{s, o}:
      match o:
        case M.Out{sel, c, p, e}:
          sl_frames.m(c)

def sl_before.k(b: Bool, n: Nat) -> Nat:
  match b:
    case True{}:
      1n+n
    case False{}:
      n

def sl_before(gs: List<&2, Nat>, +c: Nat, +x: Nat) -> Nat:
  match gs:
    case Nil{}:
      0n
    case Con{+g, rest}:
      sl_before.k(Nat.is_lt(Selection.sl_last(g, c), x), sl_before(rest, Selection.sl_next(g, c), x))

def sl_frames_later(rows: List<&2, M.Row>, +i: Nat) -> List<&2, SlFrame>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{row, rest}:
      match row:
        case M.Row{w, gs}:
          SlFrame{i, 0n, Selection.sl_brk(w), True{}} <> sl_frames_later(rest, 1n+i)

def sl_frames_first(rows: List<&2, M.Row>, +x: Nat) -> List<&2, SlFrame>:
  match rows:
    case Nil{}:
      Nil{}
    case Con{row, rest}:
      match row:
        case M.Row{w, gs}:
          SlFrame{0n, sl_before(gs, 0n, x), False{}, True{}} <> sl_frames_later(rest, 1n)

def sl_frames_of(+r1: Nat, +c1: Nat, +r2: Nat, rows: List<&2, M.Row>) -> List<&2, SlFrame>:
  Bool.pick(List<&2, SlFrame>, Nat.is_lt(r2, r1), Nil{}, sl_frames_first(List.take(&2, M.Row, rows, 1n+Nat.sub(r2, r1)), c1))

law sel_release_pieces_rows:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +rows: List<&2, M.Row>
  for +r1: Nat
  for +c1: Nat
  for +r2: Nat
  for +c2: Nat
  for held: {Selection.sl_held(m) == True{} : Bool}
  for shown: {Selection.sl_sel(m) == Some{M.Rng{M.Cell{r1, c1}, M.Cell{r2, c2}}} : Maybe<&2, M.Rng>}
  {sl_frames(M.step(M.St{m, last}, M.EvRelease{rows})) == Some{sl_frames_of(r1, c1, r2, rows)} : Maybe<&2, List<&2, SlFrame>>}

type SlLeftOver is Data:
  SlLeftOver{ev: M.Ev, head: Char, tail: String}

def sl_left_ev(w: SlLeftOver) -> M.Ev:
  match w:
    case SlLeftOver{e, h, t}:
      e

def sl_spell_left_over(w: SlLeftOver) -> String:
  match w:
    case SlLeftOver{e, h, t}:
      Selection.sl_spell_ev(e, SCon{h, t})

def sl_reply(+s: M.St, +str: String) -> String:
  Pair.snd(F.St, String, F.step(F.Live{s}, str))

law selection_ffi_left_over_exact:
  for +s: M.St
  for +str: String
  for e: {sl_reply(s, str) == Wr.err("selection: input left over") : String}
  exs w: SlLeftOver
  {str == sl_spell_left_over(w) : String} & {Selection.sl_ev_fits(sl_left_ev(w)) == True{} : Bool}

law selection_ffi_errors:
  for +s: M.St
  for +str: String
  for e: {LawsBase.wire_opens_err(sl_reply(s, str)) == True{} : Bool}
  {Bool.or(LawsBase.text_same(sl_reply(s, str), Wr.err("selection: malformed event")), LawsBase.text_same(sl_reply(s, str), Wr.err("selection: input left over"))) == True{} : Bool}
