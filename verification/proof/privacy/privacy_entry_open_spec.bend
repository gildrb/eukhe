import Base
import ../../bend/privacy/token.bend as Tk
import ../../bend/ffi_privacy.bend as FP
import ../../laws/privacy/entry.bend as PrivacyEntry

def PrivacyEntry.privacy_entry_open_spec(s):
  match s:
    case SNil{}:
      {==}
    case SCon{c, t}:
      {==}
