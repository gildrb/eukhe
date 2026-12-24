import Base

type Blk is Data:
  Txt{text: String}
  Pic{id: Nat}

type Out is Data:
  Keep{}
  Omit{line: String}

def omitted() -> String:
  "[image omitted: error result]"

def plan.one(img: Bool, err: Bool) -> Out:
  match img:
    case True{}:
      match err:
        case True{}:
          Omit{omitted()}
        case False{}:
          Keep{}
    case False{}:
      Keep{}

def plan(+err: Bool, imgs: List<&2, Bool>) -> List<&2, Out>:
  match imgs:
    case Nil{}:
      Nil{}
    case i <> t:
      plan.one(i, err) <> plan(err, t)

def is_pic(b: Blk) -> Bool:
  match b:
    case Txt{s}:
      False{}
    case Pic{i}:
      True{}

def kinds(bs: List<&2, Blk>) -> List<&2, Bool>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> t:
      is_pic(b) <> kinds(t)

def apply.one(b: Blk, o: Out) -> Blk:
  match o:
    case Keep{}:
      b
    case Omit{s}:
      Txt{s}

def apply(bs: List<&2, Blk>, os: List<&2, Out>) -> List<&2, Blk>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> t:
      match os:
        case Nil{}:
          Nil{}
        case o <> u:
          apply.one(b, o) <> apply(t, u)

def sent(+err: Bool, +bs: List<&2, Blk>) -> List<&2, Blk>:
  apply(bs, plan(err, kinds(bs)))
