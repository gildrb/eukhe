import Base
import ../../bend/privacy/token.bend as Tk
import ./base/text.bend as LPx
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_failover_raw(ts, m, xs):
  LPx.ptx.failover(ts, m, xs)
