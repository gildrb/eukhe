import Base

type Order is Data:
  Asc{}
  Desc{}

type After is Data:
  NoAfter{}
  BadAfter{}
  SafeAfter{}

type Mark is Data:
  NoMark{}
  AscMark{}
  DescMark{}
  BadMark{}

type Cursor is Data:
  Cursor{after: After, mark: Mark}

type Start is Data:
  Begin{order: Order, after: Bool}
  Refuse{text: String}

type Id is Data:
  NoId{}
  UseId{}
  RefuseId{text: String}

def invalid() -> String:
  "Invalid storage cursor"

def name(o: Order) -> String:
  match o:
    case Asc{}:
      "ascending"
    case Desc{}:
      "descending"

def mismatch(+stored: Order, +asked: Order) -> String:
  String.append("The cursor continues a ", String.append(name(stored), String.append(" scan; the query asks for ", name(asked))))

def same(a: Order, b: Order) -> Bool:
  match a:
    case Asc{}:
      match b:
        case Asc{}:
          True{}
        case Desc{}:
          False{}
    case Desc{}:
      match b:
        case Asc{}:
          False{}
        case Desc{}:
          True{}

def or_order(m: Maybe<&2, Order>, d: Order) -> Order:
  match m:
    case None{}:
      d
    case Some{o}:
      o

def start.agree(ok: Bool, +a: Order, +order: Order) -> Start:
  match ok:
    case True{}:
      Begin{order, True{}}
    case False{}:
      Refuse{mismatch(order, a)}

def start.check(+asked: Maybe<&2, Order>, +order: Order) -> Start:
  match asked:
    case None{}:
      Begin{order, True{}}
    case Some{+a}:
      start.agree(same(a, order), a, order)

def start.mark(asked: Maybe<&2, Order>, m: Mark, fallback: Order) -> Start:
  match m:
    case NoMark{}:
      start.check(asked, fallback)
    case AscMark{}:
      start.check(asked, Asc{})
    case DescMark{}:
      start.check(asked, Desc{})
    case BadMark{}:
      Refuse{invalid()}

def start.cursor(asked: Maybe<&2, Order>, c: Cursor, fallback: Order) -> Start:
  match c:
    case Cursor{a, m}:
      match a:
        case SafeAfter{}:
          start.mark(asked, m, fallback)
        case NoAfter{}:
          Refuse{invalid()}
        case BadAfter{}:
          Refuse{invalid()}

def start(asked: Maybe<&2, Order>, c: Maybe<&2, Cursor>, fallback: Order) -> Start:
  match c:
    case None{}:
      Begin{or_order(asked, fallback), False{}}
    case Some{k}:
      start.cursor(asked, k, fallback)

def cursor_id(c: Maybe<&2, After>) -> Id:
  match c:
    case None{}:
      NoId{}
    case Some{a}:
      match a:
        case NoAfter{}:
          NoId{}
        case SafeAfter{}:
          UseId{}
        case BadAfter{}:
          RefuseId{invalid()}
