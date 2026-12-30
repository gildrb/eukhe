import Base
import ../../bend/ffi_theme.bend as FTh
import ../../laws/theme.bend as Theme
import ./base/ffi_trip.bend as LTTrip

def Theme.theme_ffi_left_over(r, fits, c, x):
  %LTTrip.tt.req(r, SCon{c, x}, fits) : {FTh.run(_) == "E theme: malformed request" : String}
  {==}
