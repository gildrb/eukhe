import Base

type Stop is Data:
  SStop{}
  SLength{}
  SError{}
  SAborted{}
  SToolUse{}

type Ev is Data:
  EAgentEnd{assistant: Bool}
  EAssistant{stop: Stop, texts: List<&2, String>, error: Maybe<&2, String>}
  ETurnEnd{answered: Bool, error: Maybe<&2, String>}
  EOther{}

type Answer is Data:
  ANone{}
  AText{text: String}
  AFailed{reason: String}
  AStopped{}

def no_model() -> String:
  "the turn ended before the model answered. Send /status to see the model"

def request_failed() -> String:
  "the model request failed"

def spaces() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), in(x, rest))

def space(c: Char) -> Bool:
  in(Char.to_u32(c), spaces())

def blank(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(space(c), blank(t))

def worded(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.not(space(c))

def words.glue(c: Char, ws: List<&2, String>) -> List<&2, String>:
  match ws:
    case Nil{}:
      [SCon{c, SNil{}}]
    case w <> rest:
      SCon{c, w} <> rest

def words.at(sp: Bool, joins: Bool, c: Char, ws: List<&2, String>) -> List<&2, String>:
  match sp:
    case True{}:
      ws
    case False{}:
      match joins:
        case True{}:
          words.glue(c, ws)
        case False{}:
          SCon{c, SNil{}} <> ws

def words(s: String) -> List<&2, String>:
  match s:
    case SNil{}:
      Nil{}
    case SCon{+c, +t}:
      words.at(space(c), worded(t), c, words(t))

def join.rest(+sep: String, ws: List<&2, String>) -> String:
  match ws:
    case Nil{}:
      SNil{}
    case w <> rest:
      String.append(sep, String.append(w, join.rest(sep, rest)))

def join(+sep: String, ws: List<&2, String>) -> String:
  match ws:
    case Nil{}:
      SNil{}
    case w <> rest:
      String.append(w, join.rest(sep, rest))

def line(s: String) -> String:
  join(" ", words(s))

def reason.of(+s: String, b: Bool) -> String:
  match b:
    case True{}:
      request_failed()
    case False{}:
      line(s)

def reason(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      request_failed()
    case Some{+s}:
      reason.of(s, blank(s))

def text.of(+t: String, b: Bool) -> Answer:
  match b:
    case True{}:
      ANone{}
    case False{}:
      AText{t}

def text(ts: List<&2, String>) -> Answer:
  +t = join("\n\n", ts)
  text.of(t, blank(t))

def assistant(s: Stop, ts: List<&2, String>, e: Maybe<&2, String>) -> Answer:
  match s:
    case SStop{}:
      text(ts)
    case SLength{}:
      text(ts)
    case SError{}:
      AFailed{reason(e)}
    case SAborted{}:
      AStopped{}
    case SToolUse{}:
      ANone{}

def turn(answered: Bool, e: Maybe<&2, String>) -> Answer:
  match answered:
    case True{}:
      ANone{}
    case False{}:
      match e:
        case None{}:
          ANone{}
        case Some{r}:
          AFailed{reason(Some{r})}

def answer(ev: Ev) -> Answer:
  match ev:
    case EAgentEnd{a}:
      match a:
        case True{}:
          ANone{}
        case False{}:
          AFailed{no_model()}
    case EAssistant{s, ts, e}:
      assistant(s, ts, e)
    case ETurnEnd{a, e}:
      turn(a, e)
    case EOther{}:
      ANone{}
