import Base
import ../../../../bend/admission.bend as Ad
import ../../../../laws/admission.bend as Admission

def St.new(l: Ad.Lim, q: Nat) -> Ad.St:
  Ad.St{l, q, Nil{}}

def within(l: Ad.Lim, n: Nat) -> Bool:
  match l:
    case Ad.Unl{}:
      True{}
    case Ad.Cap{p}:
      Ad.le(n, 1n+p)

def grantable(+s: Ad.St) -> Bool:
  match s:
    case Ad.St{+l, q, +ts}:
      Maybe.is_some(&2, Ad.Cls, Ad.pick(l, ts))

def calm.n(wi: Nat, hb: Nat) -> Bool:
  Bool.or(Ad.isz(hb), Ad.isz(wi))

def calm(+ts: List<&2, Ad.Tk>) -> Bool:
  calm.n(Ad.cnt(Ad.Waiting{}, Ad.Ia{}, ts), Ad.cnt(Ad.Holding{}, Ad.Bg{}, ts))

def freed.at(m: Maybe<&2, Ad.Tk>, rel: Bool) -> Nat:
  match m rel:
    case Some{Ad.Tk{c, Ad.Held{}}} True{}:
      1n
    case Some{Ad.Tk{c, Ad.Granted{}}} False{}:
      1n
    case _ _:
      0n

def freed.ia(l: Ad.Lim, n: Nat) -> Nat:
  match l:
    case Ad.Unl{}:
      0n
    case Ad.Cap{p}:
      n

def freed(+s: Ad.St, o: Ad.Op) -> Nat:
  match o:
    case Ad.Admit{Ad.Ia{}}:
      freed.ia(Admission.adm_lim(s), Ad.cnt(Ad.Holding{}, Ad.Bg{}, Admission.adm_ts(s)))
    case Ad.Admit{Ad.Bg{}}:
      0n
    case Ad.Collect{k}:
      0n
    case Ad.Release{k}:
      freed.at(Ad.get(Admission.adm_ts(s), k), True{})
    case Ad.Depart{k}:
      freed.at(Ad.get(Admission.adm_ts(s), k), False{})
    case Ad.Limit{l, q}:
      0n

def fifo(+c: Ad.Cls, ts: List<&2, Ad.Tk>, +seen: Bool) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case +h <> r:
      Bool.and(Bool.not(Bool.and(seen, Ad.hit(Ad.Holding{}, c, h))), fifo(c, r, Bool.or(seen, Ad.hit(Ad.Waiting{}, c, h))))

def fifo.both(+ts: List<&2, Ad.Tk>) -> Bool:
  Bool.and(fifo(Ad.Ia{}, ts, False{}), fifo(Ad.Bg{}, ts, False{}))

def pot(ts: List<&2, Ad.Tk>, w: Nat) -> Nat:
  match ts:
    case Nil{}:
      0n
    case +h <> +r:
      match w:
        case 0n:
          Ad.cnt(Ad.Holding{}, Ad.Ia{}, h <> r)
        case 1n+p:
          Ad.bit(Bool.or(Ad.hit(Ad.Holding{}, Ad.Ia{}, h), Ad.hit(Ad.Waiting{}, Ad.Ia{}, h)), pot(r, p))

def ahead(+s: Ad.St, w: Nat) -> Nat:
  pot(Admission.adm_ts(s), w)
