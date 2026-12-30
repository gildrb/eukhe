import Base
import ../../bend/verify_defaults.bend as D
import ../../laws/base.bend as B

def review(plan: D.Defaults) -> Bool:
  match plan:
    case D.Keep{}:
      False{}
    case D.Intent{}:
      True{}
    case D.Test{}:
      True{}

def commands(plan: D.Defaults) -> Bool:
  match plan:
    case D.Keep{}:
      False{}
    case D.Intent{}:
      False{}
    case D.Test{}:
      True{}

def request(assigned: Bool, changed: Bool, trusted: Bool, discovered: Bool) -> String:
  SCon{B.wire_bool_char(assigned), SCon{B.wire_bool_char(changed), SCon{B.wire_bool_char(trusted), SCon{B.wire_bool_char(discovered), SNil{}}}}}

def reply(plan: D.Defaults) -> String:
  match plan:
    case D.Keep{}:
      "0,"
    case D.Intent{}:
      "1,"
    case D.Test{}:
      "2,"
