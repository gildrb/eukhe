import Base
import ../../bend/once.bend as O
import ../../laws/once.bend as Once
import ./base.bend as LA

def Once.once_recover_dark_repeats_safe(again, p, safe):
  match p:
    case O.Never{}:
      LA.ob.false_true({O.recover(O.Running{again}, O.Dark{}, O.Resume{}, O.Never{}) == O.Launch{} : O.Verdict}, safe)
    case O.Safe{}:
      {==}
    case O.Keyed{d, cap}:
      match d:
        case O.Undeclared{}:
          LA.ob.false_true({O.recover(O.Running{again}, O.Dark{}, O.Resume{}, O.Keyed{O.Undeclared{}, cap}) == O.Launch{} : O.Verdict}, safe)
        case O.Lasting{}:
          LA.ob.keyed_launch(cap, again, safe)
