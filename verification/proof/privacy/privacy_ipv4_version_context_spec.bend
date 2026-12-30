import Base
import ../../bend/privacy/context.bend as Cx
import ../../spec/harness/privacy_context.bend as Sv
import ./base/context.bend as LCx
import ../../laws/privacy/ip.bend as PrivacyIp

def PrivacyIp.privacy_ipv4_version_context_spec(before):
  LCx.pcx.vctx(before)
