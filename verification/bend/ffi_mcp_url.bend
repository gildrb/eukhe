import Base
import ./wire.bend as W
import ./mcp_url.bend as Mu

def ffi.done(h: String, end: Bool) -> String:
  match end:
    case True{}:
      W.put_bool(Mu.refused(h), "")
    case False{}:
      W.err("mcp_url: malformed request")

def ffi.got(r: W.Dec<String>) -> String:
  match r:
    case W.Got{h, +s}:
      ffi.done(h, W.end(s))
    case W.Bad{}:
      W.err("mcp_url: malformed request")

def ffi(input: String) -> String:
  ffi.got(W.get_str(input))
