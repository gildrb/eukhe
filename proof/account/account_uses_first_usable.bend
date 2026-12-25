import Base
import ../../bend/account.bend as Ac
import ../../laws/account.bend as Account
import ./base.bend as LA

def Account.account_uses_first_usable(now, cap, waits, p, m, rest, hp, hm):
  %Equal.sym(Maybe<&2, Nat>, Ac.first(now, List.append(&2, Ac.Mark, p, m <> rest)), Some{List.length(&2, Ac.Mark, p)}, LA.acb.first_at(now, p, m, rest, hp, hm)) : {Ac.choose.of(now, cap, waits, List.append(&2, Ac.Mark, p, m <> rest), _) == Ac.Use{List.length(&2, Ac.Mark, p)} : Ac.Choice}
  {==}
