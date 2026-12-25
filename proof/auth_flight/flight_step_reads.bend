import Base
import ../../laws/auth_flight/entry.bend as AuthFlightEntry
import ./base/entry.bend as LAE

def AuthFlightEntry.flight_step_reads(d, s, e, got):
  LAE.ae.step_reads(d, s, e, got)
