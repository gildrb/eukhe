import Base
import ./base/v4.bend as LV4
import ../../laws/privacy/ip.bend as PrivacyIp

def PrivacyIp.privacy_ipv4_decides(q, before, t, ok, st):
  LV4.pd4.decides(q, before, t, ok, st)
