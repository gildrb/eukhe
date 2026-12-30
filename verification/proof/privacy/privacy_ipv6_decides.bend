import Base
import ./base/decide.bend as LDc
import ../../laws/privacy/ip.bend as PrivacyIp

def PrivacyIp.privacy_ipv6_decides(a, before, t, sh, st):
  LDc.pdc.decides(a, before, t, sh, st)
