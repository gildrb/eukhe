import Base
import ../../laws/optchat.bend as Optchat
import ./base/ffi_optchat.bend as LAF

def Optchat.optchat_entry_answers(cfg, s, q, fits):
  LAF.oe.answers(cfg, s, q, fits)
