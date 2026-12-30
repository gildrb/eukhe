import Base
import ../../laws/auth_flight/entry.bend as AuthFlightEntry
import ./base/entry.bend as LAE

def AuthFlightEntry.flight_step_left_over(d, e, fits, c, t):
  LAE.ae.step_spelled(d, e, SCon{c, t}, fits)
