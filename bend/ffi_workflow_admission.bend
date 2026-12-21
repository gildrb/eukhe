# ffi_workflow_admission: workflow admission without a lifetime pool.
# Wire: bend/wire.bend, using the existing workflow prior/status/row tags.
#   request 0, prior: Maybe<Sts>, key: Nat, rows: List<Row>
#           1, concurrency: Nat, user cap: Nat (0: no cap)
#   reply   admission tag (0 ended | 1 reattach | 2, index reuse | 3 spawn)
#           effective concurrency: Nat
# Replies contain no pool or max-agents field. Malformed and overlong
# requests use the same error form and validation as the existing codecs.

import Base
import ./wire.bend as W
import ./workflow.bend as M
import ./workflow_admission.bend as A
import ./ffi_workflow.bend as F

type Req is Data:
  AdmitReq{prior: Maybe<&2, M.Sts>, key: Nat, rows: List<&2, M.Row>}
  ConcurrencyReq{concurrency: Nat, cap: Nat}

def get_req.rows(prior: Maybe<&2, M.Sts>, key: Nat, d: W.Dec<List<&2, M.Row>>) -> W.Dec<Req>:
  match d:
    case W.Got{rows, rest}:
      W.Got{AdmitReq{prior, key, rows}, rest}
    case W.Bad{}:
      W.Bad{}

def get_req.key(prior: Maybe<&2, M.Sts>, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{key, rest}:
      get_req.rows(prior, key, W.get_list(~M.Row, ~F.get_row, rest))
    case W.Bad{}:
      W.Bad{}

def get_req.admit(d: W.Dec<Maybe<&2, M.Sts>>) -> W.Dec<Req>:
  match d:
    case W.Got{prior, rest}:
      get_req.key(prior, W.get_nat(rest))
    case W.Bad{}:
      W.Bad{}

def get_req.cap(c: Nat, d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{cap, rest}:
      W.Got{ConcurrencyReq{c, cap}, rest}
    case W.Bad{}:
      W.Bad{}

def get_req.concurrency(d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{c, rest}:
      get_req.cap(c, W.get_nat(rest))
    case W.Bad{}:
      W.Bad{}

def get_req.tag(tag: Nat, rest: String) -> W.Dec<Req>:
  match tag:
    case 0n:
      get_req.admit(F.get_prior(rest))
    case 1n+n:
      match n:
        case 0n:
          get_req.concurrency(W.get_nat(rest))
        case 1n+m:
          W.Bad{}

def get_req.go(d: W.Dec<Nat>) -> W.Dec<Req>:
  match d:
    case W.Got{tag, rest}:
      get_req.tag(tag, rest)
    case W.Bad{}:
      W.Bad{}

def get_req(input: String) -> W.Dec<Req>:
  get_req.go(W.get_nat(input))

def answer(r: Req) -> String:
  match r:
    case AdmitReq{prior, key, rows}:
      F.put_admit(A.admit(prior, key, rows), "")
    case ConcurrencyReq{c, cap}:
      W.put_nat(A.concurrency(c, cap), "")

def ffi.end(done: Bool, r: Req) -> String:
  match done:
    case True{}:
      answer(r)
    case False{}:
      W.err("workflow_admission: input left over")

def ffi.go(d: W.Dec<Req>) -> String:
  match d:
    case W.Got{r, rest}:
      ffi.end(W.end(rest), r)
    case W.Bad{}:
      W.err("workflow_admission: malformed request")

def ffi(input: String) -> String:
  ffi.go(get_req(input))
