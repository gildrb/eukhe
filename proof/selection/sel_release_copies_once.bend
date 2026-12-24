import Base
import ../../bend/selection.bend as M
import ../../laws/selection.bend as Selection

def Selection.sel_release_copies_once(s, rows, more):
  match s:
    case M.St{m, last}:
      match m:
        case M.Idle{}:
          {==}
        case M.Pressed{a}:
          {==}
        case M.Selecting{a, h}:
          {==}
        case M.Picked{r}:
          {==}
        case M.Shown{r}:
          {==}
