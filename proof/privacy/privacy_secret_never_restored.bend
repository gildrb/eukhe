import Base
import ../../bend/privacy/token.bend as Tk
import ./base/text.bend as LPx
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_secret_never_restored(m, ys):
  LPx.ptx.creds(m, ys)
