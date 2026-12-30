import Base

type Relation is Data:
  Parent{}
  Child{}

type Refusal is Data:
  SelfMessage{}
  NotKin{}

type Verdict is Data:
  Admit{relation: Relation}
  Refuse{refusal: Refusal}

type State is Data:
  Busy{}
  Idle{}
  Parked{}

type Landing is Data:
  Queue{}
  Deliver{}
  WakeThenDeliver{}

def has(cs: List<&2, String>, ps: List<&2, String>, +a: String, +b: String) -> Bool:
  match cs ps:
    case Nil{} Nil{}:
      False{}
    case Nil{} Con{p, pt}:
      False{}
    case Con{c, ct} Nil{}:
      False{}
    case Con{c, ct} Con{p, pt}:
      Bool.or(Bool.and(String.eq(c, a), String.eq(p, b)), has(ct, pt, a, b))

def decide.down(y: Bool) -> Verdict:
  match y:
    case True{}:
      Admit{Child{}}
    case False{}:
      Refuse{NotKin{}}

def decide.up(x: Bool, +s: String, +t: String, cs: List<&2, String>, ps: List<&2, String>) -> Verdict:
  match x:
    case True{}:
      Admit{Parent{}}
    case False{}:
      decide.down(has(cs, ps, t, s))

def decide.self(e: Bool, +s: String, +t: String, +cs: List<&2, String>, +ps: List<&2, String>) -> Verdict:
  match e:
    case True{}:
      Refuse{SelfMessage{}}
    case False{}:
      decide.up(has(cs, ps, s, t), s, t, cs, ps)

def decide(+s: String, +t: String, +cs: List<&2, String>, +ps: List<&2, String>) -> Verdict:
  decide.self(String.eq(s, t), s, t, cs, ps)

def land(st: State) -> Landing:
  match st:
    case Busy{}:
      Queue{}
    case Idle{}:
      Deliver{}
    case Parked{}:
      WakeThenDeliver{}

def text(f: Refusal) -> String:
  match f:
    case SelfMessage{}:
      "an agent cannot message itself"
    case NotKin{}:
      "agents message only their parent and their own children"
