import Base
import ../../laws/auth_flight/entry.bend as AuthFlightEntry
import ./base/entry.bend as LAE

def AuthFlightEntry.flight_step_answers(d, e, fits):
  LAE.ae.answers_code(d, e, fits)
