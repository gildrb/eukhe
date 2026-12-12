# eukhe: the proof of LAW dir_lead_stays_when_the_loop_ends_orig

import Base
import ../../laws/director.bend as Director
import ./dir_lead_stays_when_the_loop_ends.bend as Lead

def Director.dir_lead_stays_when_the_loop_ends_orig(cap, l, vs, ends):
  Lead.pd.stays(cap, l, vs, ends)
