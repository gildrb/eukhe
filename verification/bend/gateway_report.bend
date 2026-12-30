import Base
import ./gateway_answer.bend as Ga

type End is Data:
  ENone{}
  ERun{waiting: Bool, left: Maybe<&2, String>}

type Out is Data:
  Out{held: Ga.Answer, send: Ga.Answer}

def left.of(+t: String, +sep: String, +s: String, b: Bool) -> String:
  match b:
    case True{}:
      t
    case False{}:
      String.append(t, String.append(sep, String.append("Left: ", Ga.line(s))))

def left(+t: String, +sep: String, l: Maybe<&2, String>) -> String:
  match l:
    case None{}:
      t
    case Some{+s}:
      left.of(t, sep, s, Ga.blank(s))

def report(a: Ga.Answer, l: Maybe<&2, String>) -> Ga.Answer:
  match a:
    case Ga.ANone{}:
      Ga.ANone{}
    case Ga.AText{t}:
      Ga.AText{left(t, "\n\n", l)}
    case Ga.AFailed{r}:
      Ga.AFailed{left(r, "\n", l)}
    case Ga.AStopped{}:
      Ga.AStopped{}

def at(k: Ga.Answer, e: End) -> Out:
  match e:
    case ENone{}:
      Out{k, Ga.ANone{}}
    case ERun{w, l}:
      match w:
        case True{}:
          Out{k, Ga.ANone{}}
        case False{}:
          Out{Ga.ANone{}, report(k, l)}

def step(h: Ga.Answer, a: Ga.Answer, e: End) -> Out:
  match a:
    case Ga.ANone{}:
      at(h, e)
    case Ga.AText{t}:
      at(Ga.AText{t}, e)
    case Ga.AFailed{r}:
      at(Ga.AFailed{r}, e)
    case Ga.AStopped{}:
      Out{Ga.ANone{}, Ga.AStopped{}}
