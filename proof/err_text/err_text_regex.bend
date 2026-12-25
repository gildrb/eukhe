import Base
import ../../bend/err_text.bend as E
import ../../laws/err_text.bend as ErrText
import ./base.bend as LA

def ErrText.err_text_regex(r, texts):
  LA.etb.holds(r, texts)
