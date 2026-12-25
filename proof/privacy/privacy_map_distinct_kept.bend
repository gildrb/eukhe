import Base
import ../../bend/privacy/token.bend as Tk
import ../../spec/harness/privacy_map.bend as Sm
import ./base/map.bend as LMp
import ../../laws/privacy/token.bend as PrivacyToken

def PrivacyToken.privacy_map_distinct_kept(b, vs, ok):
  ({==}, LMp.pmp.dk(vs, b, ok))
