import Base
import ./wire.bend as W
import ./gateway_commands.bend as Gc

type Req is Data:
  QParse{text: String, sessions: List<&2, String>}

def get_req.sessions(t: String, r: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match r:
    case W.Got{ns, s}:
      W.Got{QParse{t, ns}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.text(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      get_req.sessions(t, W.get_list(~String, ~W.get_str, s))
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.text(W.get_str(s))

def put_arg(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{a}:
      W.put_nat(1n, W.put_str(a, ""))

def put_scope(all: Bool) -> String:
  match all:
    case False{}:
      W.put_nat(0n, "")
    case True{}:
      W.put_nat(1n, "")

def put_cmd(c: Gc.Cmd) -> String:
  match c:
    case Gc.CHelp{}:
      W.put_nat(0n, "")
    case Gc.CSessions{}:
      W.put_nat(1n, "")
    case Gc.CUse{a}:
      W.put_nat(2n, W.put_str(a, ""))
    case Gc.CLatest{}:
      W.put_nat(3n, "")
    case Gc.CNew{}:
      W.put_nat(4n, "")
    case Gc.CStop{}:
      W.put_nat(5n, "")
    case Gc.CStatus{}:
      W.put_nat(6n, "")
    case Gc.CMemory{}:
      W.put_nat(7n, "")
    case Gc.CModel{m}:
      W.put_nat(8n, put_arg(m))
    case Gc.CReasoning{m}:
      W.put_nat(9n, put_arg(m))
    case Gc.CModelAll{m}:
      W.put_nat(10n, put_arg(m))
    case Gc.CRestart{}:
      W.put_nat(11n, "")
    case Gc.CEffects{}:
      W.put_nat(12n, "")
    case Gc.CUndo{}:
      W.put_nat(13n, "")
    case Gc.CDiff{all}:
      W.put_nat(14n, put_scope(all))

def put_out(o: Gc.Out) -> String:
  match o:
    case Gc.OCommand{c}:
      W.put_nat(0n, put_cmd(c))
    case Gc.OAnswer{t}:
      W.put_nat(1n, W.put_str(t, ""))
    case Gc.OPrompt{}:
      W.put_nat(2n, "")

def answer(q: Req) -> String:
  match q:
    case QParse{t, ns}:
      put_out(Gc.parse(t, ns))

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("gateway_commands: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("gateway_commands: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
