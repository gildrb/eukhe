import Base
import ../../bend/tool_result.bend as Tr

def line() -> String:
  "[image omitted: error result]"

def pic(err: Bool, i: Nat) -> Tr.Blk:
  match err:
    case True{}:
      Tr.Txt{line()}
    case False{}:
      Tr.Pic{i}

def block(+err: Bool, b: Tr.Blk) -> Tr.Blk:
  match b:
    case Tr.Txt{s}:
      Tr.Txt{s}
    case Tr.Pic{i}:
      pic(err, i)

def sent(+err: Bool, bs: List<&2, Tr.Blk>) -> List<&2, Tr.Blk>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> t:
      block(err, b) <> sent(err, t)

def is_text(b: Tr.Blk) -> Bool:
  match b:
    case Tr.Txt{s}:
      True{}
    case Tr.Pic{i}:
      False{}

def all_text(bs: List<&2, Tr.Blk>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> t:
      Bool.and(is_text(b), all_text(t))
