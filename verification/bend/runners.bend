import Base

def elem(xs: List<&2, Nat>, +x: Nat) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(Nat.is_eq(y, x), elem(rest, x))

def exec() -> Nat:
  2n

type Gate is Data:
  Ungated{}
  EachStep{}
  EachCall{}

type ToolReg is Data:
  ToolReg{name: String, caps: List<&2, Nat>, gate: Gate}

def ToolReg.name(t: ToolReg) -> String:
  match t:
    case ToolReg{n, c, g}:
      n

def ToolReg.caps(t: ToolReg) -> List<&2, Nat>:
  match t:
    case ToolReg{n, c, g}:
      c

def ToolReg.gate(t: ToolReg) -> Gate:
  match t:
    case ToolReg{n, c, g}:
      g

def runs(+t: ToolReg) -> Bool:
  elem(ToolReg.caps(t), exec())

def Gate.gated(g: Gate) -> Bool:
  match g:
    case Ungated{}:
      False{}
    case EachStep{}:
      True{}
    case EachCall{}:
      True{}

def gated(+t: ToolReg) -> Bool:
  Gate.gated(ToolReg.gate(t))

def plain(name: String) -> ToolReg:
  ToolReg{name, Nil{}, Ungated{}}

def registry() -> List<&2, ToolReg>:
  [
    ToolReg{"python", [exec()], EachCall{}},
    plain("zoom"),
    plain("date"),
    plain("workflow"),
    plain("read"),
    plain("write"),
    plain("edit"),
    plain("grep"),
    plain("glob"),
    ToolReg{"bash", [0n, 1n, 2n, 3n, 4n, 5n, 6n], EachStep{}},
    plain("dyn"),
    plain("codemode"),
    plain("pi.codemode.models.classify"),
    plain("pi.codemode.models.generateImages"),
  ]

def worker.tools() -> List<&2, ToolReg>:
  [plain("worker_assign"), plain("worker_forward"), plain("worker_status")]

def read.tools() -> List<&2, ToolReg>:
  [plain("read"), plain("grep"), plain("glob")]

def chat.tools(chat: Bool) -> List<&2, ToolReg>:
  match chat:
    case True{}:
      [plain("zoom"), plain("date")]
    case False{}:
      []

def main_roster(chat: Bool) -> List<&2, ToolReg>:
  List.append(&2, ToolReg, chat.tools(chat), List.append(&2, ToolReg, worker.tools(), read.tools()))

def covered(ts: List<&2, ToolReg>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case +t <> rest:
      Bool.and(Bool.or(Bool.not(runs(t)), gated(t)), covered(rest))

def named.at(+ts: List<&2, ToolReg>, +n: String) -> Bool:
  match ts:
    case Nil{}:
      False{}
    case t <> rest:
      String.eq(ToolReg.name(t), n)

def find.go(ts: List<&2, ToolReg>, +n: String, hit: Bool) -> Maybe<&2, ToolReg>:
  match ts:
    case Nil{}:
      None{}
    case t <> +rest:
      match hit:
        case True{}:
          Some{t}
        case False{}:
          find.go(rest, n, named.at(rest, n))

def find(+ts: List<&2, ToolReg>, +n: String) -> Maybe<&2, ToolReg>:
  find.go(ts, n, named.at(ts, n))
