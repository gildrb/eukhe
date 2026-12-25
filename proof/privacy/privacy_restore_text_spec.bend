import Base
import ../../bend/privacy/token.bend as Tk
import ../../spec/harness/privacy_map.bend as Sm
import ./base/stext.bend as LSt
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_restore_text_spec(m, ys):
  LSt.pst.restore(m, ys)
