import Base
import ../../bend/selection.bend as M
import ../selection.bend as Selection

def sl_head_for(h: M.Cell, at: M.Cell, +lo: Nat, +hi: Nat) -> Bool:
  match h:
    case M.Cell{+hr, hc}:
      match at:
        case M.Cell{+r, c}:
          Bool.and(Nat.is_eq(hc, c), Bool.and(Bool.or(Bool.not(Nat.is_lt(r, lo)), Nat.is_eq(hr, lo)), Bool.and(Bool.or(Bool.not(Nat.is_lt(hi, r)), Nat.is_eq(hr, hi)), Bool.or(Bool.or(Nat.is_lt(r, lo), Nat.is_lt(hi, r)), Nat.is_eq(hr, r)))))

def sl_dragged(m: M.Mode, +h: M.Cell) -> M.Mode:
  match m:
    case M.Idle{}:
      M.Idle{}
    case M.Pressed{+a}:
      Bool.pick(M.Mode, Selection.sl_same(a, h), M.Pressed{a}, M.Selecting{a, h})
    case M.Selecting{a, x}:
      M.Selecting{a, h}
    case M.Picked{r}:
      match r:
        case M.Rng{+s, +e}:
          M.Selecting{Bool.pick(M.Cell, Selection.sl_le(s, h), s, e), h}
    case M.Shown{r}:
      M.Shown{r}

law sel_drag_head:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +at: M.Cell
  for +lo: Nat
  for +hi: Nat
  for ok: {Nat.is_le(lo, hi) == True{} : Bool}
  exs h: M.Cell
  {sl_head_for(h, at, lo, hi) == True{} : Bool} & {Selection.sl_mode(M.step(M.St{m, last}, M.EvDrag{at, lo, hi})) == sl_dragged(m, h) : M.Mode}

law sel_drag_answers:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +at: M.Cell
  for +lo: Nat
  for +hi: Nat
  {M.step(M.St{m, last}, M.EvDrag{at, lo, hi}) == Selection.sl_moved(Selection.sl_mode(M.step(M.St{m, last}, M.EvDrag{at, lo, hi})), Selection.sl_pan_of(M.step(M.St{m, last}, M.EvDrag{at, lo, hi}))) : M.Res}

law sel_drag_scrolls_up:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +r: Nat
  for +c: Nat
  for +lo: Nat
  for +hi: Nat
  for held: {Selection.sl_held(m) == True{} : Bool}
  for above: {Nat.is_lt(r, lo) == True{} : Bool}
  {Selection.sl_pan_of(M.step(M.St{m, last}, M.EvDrag{M.Cell{r, c}, lo, hi})) == M.PanUp{} : M.Pan}

law sel_drag_scrolls_down:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +r: Nat
  for +c: Nat
  for +lo: Nat
  for +hi: Nat
  for held: {Selection.sl_held(m) == True{} : Bool}
  for ok: {Nat.is_le(lo, hi) == True{} : Bool}
  for below: {Nat.is_lt(hi, r) == True{} : Bool}
  {Selection.sl_pan_of(M.step(M.St{m, last}, M.EvDrag{M.Cell{r, c}, lo, hi})) == M.PanDown{} : M.Pan}

law sel_drag_scrolls_none:
  for +m: M.Mode
  for +last: Maybe<&2, M.Click>
  for +r: Nat
  for +c: Nat
  for +lo: Nat
  for +hi: Nat
  for still: {Bool.and(Selection.sl_held(m), Bool.or(Nat.is_lt(r, lo), Nat.is_lt(hi, r))) == False{} : Bool}
  {Selection.sl_pan_of(M.step(M.St{m, last}, M.EvDrag{M.Cell{r, c}, lo, hi})) == M.PanNone{} : M.Pan}
