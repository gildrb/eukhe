import Base
import ../../bend/privacy/token.bend as Tk
import ./base/text.bend as LPx
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_token_stable(m, xs):
  LPx.ptx.scrub_stable(m, xs)
