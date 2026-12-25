import Base
import ./wire.bend as W
import ./workflow.bend as M

type Req is Data:
  AdmitReq{prior: Maybe<&2, M.Sts>, k: Nat, rows: List<&2, M.Row>, pool: M.Pool}
  LimitsReq{conc: Nat, max: Nat, cap: Nat}

def put_sts(s: M.Sts, rest: String) -> String:
  match s:
    case M.Queued{}:
      W.put_nat(0n, rest)
    case M.Running{}:
      W.put_nat(1n, rest)
    case M.Finished{}:
      W.put_nat(2n, rest)
    case M.Erred{}:
      W.put_nat(3n, rest)
    case M.Cancelled{}:
      W.put_nat(4n, rest)
    case M.Cached{}:
      W.put_nat(5n, rest)

def put_row(r: M.Row, rest: String) -> String:
  match r:
    case M.Row{k, s}:
      W.put_nat(k, put_sts(s, rest))

def put_pool(p: M.Pool, rest: String) -> String:
  match p:
    case M.Pool{t, l}:
      W.put_nat(t, W.put_nat(l, rest))

def put_prior(m: Maybe<&2, M.Sts>, rest: String) -> String:
  match m:
    case None{}:
      W.put_nat(0n, rest)
    case Some{s}:
      W.put_nat(1n, put_sts(s, rest))

def put_req(r: Req, rest: String) -> String:
  match r:
    case AdmitReq{prior, k, rows, p}:
      W.put_nat(0n, put_prior(prior, W.put_nat(k, W.put_list(~M.Row, ~put_row, rows, put_pool(p, rest)))))
    case LimitsReq{c, m, cap}:
      W.put_nat(1n, W.put_nat(c, W.put_nat(m, W.put_nat(cap, rest))))

def put_admit(a: M.Admit, rest: String) -> String:
  match a:
    case M.Ended{}:
      W.put_nat(0n, rest)
    case M.Reattach{}:
      W.put_nat(1n, rest)
    case M.Reuse{i}:
      W.put_nat(2n, W.put_nat(i, rest))
    case M.Spawn{}:
      W.put_nat(3n, rest)
    case M.Refused{}:
      W.put_nat(4n, rest)

def put_decision(d: M.Admit & M.Pool, rest: String) -> String:
  (a, p) = d
  put_admit(a, put_pool(p, rest))

def put_limits(l: M.Limits, rest: String) -> String:
  match l:
    case M.Limits{c, m}:
      W.put_nat(c, W.put_nat(m, rest))

def get_sts.tag(n: Nat, s: String) -> W.Dec<M.Sts>:
  match n:
    case 0n:
      W.Got{M.Queued{}, s}
    case 1n+a:
      match a:
        case 0n:
          W.Got{M.Running{}, s}
        case 1n+b:
          match b:
            case 0n:
              W.Got{M.Finished{}, s}
            case 1n+c:
              match c:
                case 0n:
                  W.Got{M.Erred{}, s}
                case 1n+d:
                  match d:
                    case 0n:
                      W.Got{M.Cancelled{}, s}
                    case 1n+e:
                      match e:
                        case 0n:
                          W.Got{M.Cached{}, s}
                        case 1n+f:
                          W.Bad{}

def get_sts.go(r: W.Dec<Nat>) -> W.Dec<M.Sts>:
  match r:
    case W.Got{n, s}:
      get_sts.tag(n, s)
    case W.Bad{}:
      W.Bad{}

def get_sts(s: String) -> W.Dec<M.Sts>:
  get_sts.go(W.get_nat(s))

def get_row.sts(k: Nat, r: W.Dec<M.Sts>) -> W.Dec<M.Row>:
  match r:
    case W.Got{st, s}:
      W.Got{M.Row{k, st}, s}
    case W.Bad{}:
      W.Bad{}

def get_row.go(r: W.Dec<Nat>) -> W.Dec<M.Row>:
  match r:
    case W.Got{k, s}:
      get_row.sts(k, get_sts(s))
    case W.Bad{}:
      W.Bad{}

def get_row(s: String) -> W.Dec<M.Row>:
  get_row.go(W.get_nat(s))

def get_prior.some(r: W.Dec<M.Sts>) -> W.Dec<Maybe<&2, M.Sts>>:
  match r:
    case W.Got{st, s}:
      W.Got{Some{st}, s}
    case W.Bad{}:
      W.Bad{}

def get_prior.tag(n: Nat, s: String) -> W.Dec<Maybe<&2, M.Sts>>:
  match n:
    case 0n:
      W.Got{None{}, s}
    case 1n+m:
      match m:
        case 0n:
          get_prior.some(get_sts(s))
        case 1n+x:
          W.Bad{}

def get_prior.go(r: W.Dec<Nat>) -> W.Dec<Maybe<&2, M.Sts>>:
  match r:
    case W.Got{n, s}:
      get_prior.tag(n, s)
    case W.Bad{}:
      W.Bad{}

def get_prior(s: String) -> W.Dec<Maybe<&2, M.Sts>>:
  get_prior.go(W.get_nat(s))

def get_pool.left(t: Nat, r: W.Dec<Nat>) -> W.Dec<M.Pool>:
  match r:
    case W.Got{l, s}:
      W.Got{M.Pool{t, l}, s}
    case W.Bad{}:
      W.Bad{}

def get_pool.go(r: W.Dec<Nat>) -> W.Dec<M.Pool>:
  match r:
    case W.Got{t, s}:
      get_pool.left(t, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_pool(s: String) -> W.Dec<M.Pool>:
  get_pool.go(W.get_nat(s))

def get_req.pool(prior: Maybe<&2, M.Sts>, k: Nat, rows: List<&2, M.Row>, r: W.Dec<M.Pool>) -> W.Dec<Req>:
  match r:
    case W.Got{p, s}:
      W.Got{AdmitReq{prior, k, rows, p}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.rows(prior: Maybe<&2, M.Sts>, k: Nat, r: W.Dec<List<&2, M.Row>>) -> W.Dec<Req>:
  match r:
    case W.Got{rows, s}:
      get_req.pool(prior, k, rows, get_pool(s))
    case W.Bad{}:
      W.Bad{}

def get_req.key(prior: Maybe<&2, M.Sts>, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{k, s}:
      get_req.rows(prior, k, W.get_list(~M.Row, ~get_row, s))
    case W.Bad{}:
      W.Bad{}

def get_req.admit(r: W.Dec<Maybe<&2, M.Sts>>) -> W.Dec<Req>:
  match r:
    case W.Got{prior, s}:
      get_req.key(prior, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.cap(c: Nat, m: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{cap, s}:
      W.Got{LimitsReq{c, m, cap}, s}
    case W.Bad{}:
      W.Bad{}

def get_req.max(c: Nat, r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{m, s}:
      get_req.cap(c, m, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.limits(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{c, s}:
      get_req.max(c, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_req.tag(n: Nat, s: String) -> W.Dec<Req>:
  match n:
    case 0n:
      get_req.admit(get_prior(s))
    case 1n+m:
      match m:
        case 0n:
          get_req.limits(W.get_nat(s))
        case 1n+x:
          W.Bad{}

def get_req.go(r: W.Dec<Nat>) -> W.Dec<Req>:
  match r:
    case W.Got{n, s}:
      get_req.tag(n, s)
    case W.Bad{}:
      W.Bad{}

def get_req(s: String) -> W.Dec<Req>:
  get_req.go(W.get_nat(s))

def get_admit.reuse(r: W.Dec<Nat>) -> W.Dec<M.Admit>:
  match r:
    case W.Got{i, s}:
      W.Got{M.Reuse{i}, s}
    case W.Bad{}:
      W.Bad{}

def get_admit.tag(n: Nat, s: String) -> W.Dec<M.Admit>:
  match n:
    case 0n:
      W.Got{M.Ended{}, s}
    case 1n+a:
      match a:
        case 0n:
          W.Got{M.Reattach{}, s}
        case 1n+b:
          match b:
            case 0n:
              get_admit.reuse(W.get_nat(s))
            case 1n+c:
              match c:
                case 0n:
                  W.Got{M.Spawn{}, s}
                case 1n+d:
                  match d:
                    case 0n:
                      W.Got{M.Refused{}, s}
                    case 1n+e:
                      W.Bad{}

def get_admit.go(r: W.Dec<Nat>) -> W.Dec<M.Admit>:
  match r:
    case W.Got{n, s}:
      get_admit.tag(n, s)
    case W.Bad{}:
      W.Bad{}

def get_admit(s: String) -> W.Dec<M.Admit>:
  get_admit.go(W.get_nat(s))

def get_decision.pool(a: M.Admit, r: W.Dec<M.Pool>) -> W.Dec<+Sigma<M.Admit, x => M.Pool>>:
  match r:
    case W.Got{p, s}:
      W.Got{(a, p), s}
    case W.Bad{}:
      W.Bad{}

def get_decision.go(r: W.Dec<M.Admit>) -> W.Dec<+Sigma<M.Admit, x => M.Pool>>:
  match r:
    case W.Got{a, s}:
      get_decision.pool(a, get_pool(s))
    case W.Bad{}:
      W.Bad{}

def get_decision(s: String) -> W.Dec<+Sigma<M.Admit, x => M.Pool>>:
  get_decision.go(get_admit(s))

def get_limits.max(c: Nat, r: W.Dec<Nat>) -> W.Dec<M.Limits>:
  match r:
    case W.Got{m, s}:
      W.Got{M.Limits{c, m}, s}
    case W.Bad{}:
      W.Bad{}

def get_limits.go(r: W.Dec<Nat>) -> W.Dec<M.Limits>:
  match r:
    case W.Got{c, s}:
      get_limits.max(c, W.get_nat(s))
    case W.Bad{}:
      W.Bad{}

def get_limits(s: String) -> W.Dec<M.Limits>:
  get_limits.go(W.get_nat(s))

def answer(r: Req) -> String:
  match r:
    case AdmitReq{prior, k, rows, p}:
      put_decision(M.admit(prior, k, rows, p), "")
    case LimitsReq{c, m, cap}:
      put_limits(M.effective(M.Limits{c, m}, cap), "")

def ffi.end(done: Bool, r: Req) -> String:
  match done:
    case True{}:
      answer(r)
    case False{}:
      W.err("workflow: input left over")

def ffi.go(d: W.Dec<Req>) -> String:
  match d:
    case W.Got{r, s}:
      ffi.end(W.end(s), r)
    case W.Bad{}:
      W.err("workflow: malformed request")

def ffi(input: String) -> String:
  ffi.go(get_req(input))
