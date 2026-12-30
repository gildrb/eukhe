import Base
import ../../laws/account.bend as Account
import ./base.bend as LA

def Account.account_login_when_all_dead(now, cap, waits, ms, h):
  LA.acb.login(now, cap, waits, ms, h)
