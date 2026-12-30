import Base
import ../../laws/attack.bend as Attack

def Attack.attack_witness_outcome(real, ran, passes, replacement, agrees):
  match real:
    case True{}:
      match ran:
        case False{}:
          {==}
        case True{}:
          match passes:
            case False{}:
              {==}
            case True{}:
              match agrees:
                case None{}:
                  {==}
                case Some{yes}:
                  match yes:
                    case True{}:
                      {==}
                    case False{}:
                      {==}
    case False{}:
      match ran:
        case False{}:
          {==}
        case True{}:
          match passes:
            case False{}:
              {==}
            case True{}:
              match replacement:
                case False{}:
                  {==}
                case True{}:
                  match agrees:
                    case None{}:
                      {==}
                    case Some{yes}:
                      match yes:
                        case True{}:
                          {==}
                        case False{}:
                          {==}
