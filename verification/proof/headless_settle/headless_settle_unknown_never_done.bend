import Base
import ../../laws/headless_settle.bend as HeadlessSettle
import ./base.bend as LAHeadlessSettle

def HeadlessSettle.headless_settle_unknown_never_done(b, j, k, c, w, x, l):
  match b:
    case True{}:
      LAHeadlessSettle.hs.stays(l)
    case False{}:
      match j:
        case 0n:
          match k:
            case 0n:
              match c:
                case 0n:
                  match w:
                    case 0n:
                      match x:
                        case 0n:
                          LAHeadlessSettle.hs.stays(l)
                        case 1n+v:
                          LAHeadlessSettle.hs.stays(l)
                    case 1n+t:
                      LAHeadlessSettle.hs.stays(l)
                case 1n+r:
                  LAHeadlessSettle.hs.stays(l)
            case 1n+q:
              LAHeadlessSettle.hs.stays(l)
        case 1n+p:
          LAHeadlessSettle.hs.stays(l)
