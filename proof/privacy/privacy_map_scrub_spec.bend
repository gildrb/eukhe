import Base
import ../../bend/privacy/token.bend as Tk
import ../../spec/harness/privacy_map.bend as Sm
import ./base/map.bend as LMp
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_map_scrub_spec(b, vs, ok):
  LMp.pmp.scrub_vals(vs, b, ok)
