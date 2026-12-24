import Base
import ../../bend/theme/bundled.bend as TBundled
import ../../laws/theme.bend as Theme

def theme_shipped_legible(s: TBundled.Shipped) -> {TBundled.legible(TBundled.table(s)) == True{} : Bool}:
  match s:
    case TBundled.Forge{}:
      {==}
    case TBundled.Dark{}:
      {==}
    case TBundled.Light{}:
      {==}

def Theme.theme_shipped_legible(s):
  theme_shipped_legible(s)
