import Base
import ./wire.bend as W
import ./aws_text.bend as A

type Req is Data:
  QPart{region: String}
  QRid{names: List<&2, String>}
  QB64{chunks: List<&2, String>}
  QHost{host: String}
  QArn{id: String}
  QFips{region: String}

def get_strs(s: String) -> W.Dec<List<&2, String>>:
  W.get_list(~String, ~W.get_str, s)

def get_req.part(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QPart{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.rid(r: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QRid{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.b64(r: W.Dec<List<&2, String>>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QB64{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.host(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QHost{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.arn(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QArn{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.fips(r: W.Dec<String>) -> W.Dec<Req>:
  match r:
    case W.Got{x, s}:
      W.Got{QFips{x}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.tag(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{t, s}:
      match t:
        case 0n:
          get_req.part(W.get_str(s))
        case 1n:
          get_req.rid(get_strs(s))
        case 2n:
          get_req.b64(get_strs(s))
        case 3n:
          get_req.host(W.get_str(s))
        case 4n:
          get_req.arn(W.get_str(s))
        case 5n:
          get_req.fips(W.get_str(s))
        case 6n+k:
          W.Bad{}
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.tag(W.get_nat(s))

def put_mnat(m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{n}:
      W.put_nat(1n, W.put_nat(n, ""))

def put_mstr(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      W.put_nat(0n, "")
    case Some{x}:
      W.put_nat(1n, W.put_str(x, ""))

def answer(q: Req) -> String:
  match q:
    case QPart{r}:
      put_mnat(A.partition(r))
    case QRid{ns}:
      put_mnat(A.request_id(ns))
    case QB64{cs}:
      W.put_nat(A.base64(cs), "")
    case QHost{h}:
      put_mstr(A.endpoint(h))
    case QArn{i}:
      put_mstr(A.arn(i))
    case QFips{r}:
      W.put_str(A.without_fips(r), "")

def ffi.done(q: Req, end: Bool) -> String:
  match end:
    case True{}:
      answer(q)
    case False{}:
      W.err("aws_text: malformed request")

def ffi.got(r: W.Dec<Req>) -> String:
  match r:
    case W.Got{q, +s}:
      ffi.done(q, W.end(s))
    case W.Bad{}:
      W.err("aws_text: malformed request")

def ffi(input: String) -> String:
  ffi.got(get_req(input))
