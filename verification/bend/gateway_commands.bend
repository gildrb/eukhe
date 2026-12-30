import Base
import ./gateway_answer.bend as Ga
import ./slash_suggest.bend as Ss

type Cmd is Data:
  CHelp{}
  CSessions{}
  CUse{arg: String}
  CLatest{}
  CNew{}
  CStop{}
  CStatus{}
  CMemory{}
  CModel{arg: Maybe<&2, String>}
  CReasoning{arg: Maybe<&2, String>}
  CModelAll{arg: Maybe<&2, String>}
  CRestart{}
  CEffects{}
  CUndo{}
  CDiff{all: Bool}

type Out is Data:
  OCommand{cmd: Cmd}
  OAnswer{text: String}
  OPrompt{}

type Spec is Data:
  Spec{name: String, usage: String, about: String}

def specs() -> List<&2, Spec>:
  [Spec{"help", "/help", "Show the commands."}, Spec{"sessions", "/sessions", "Show the newest sessions."}, Spec{"use", "/use N", "Send messages to session N."}, Spec{"latest", "/latest", "Send messages to the newest session."}, Spec{"new", "/new", "Start a new session."}, Spec{"stop", "/stop", "Stop the current turn."}, Spec{"status", "/status", "Show the session state."}, Spec{"memory", "/memory", "Show the chat memory state."}, Spec{"model", "/model [all] [N]", "Show the models; N switches to one; all N uses it for every role."}, Spec{"reasoning", "/reasoning [level]", "Show the thinking level; a level sets it."}, Spec{"restart", "/restart", "Restart the gateway on the installed eukhe version (applies a downloaded update)."}, Spec{"effects", "/effects", "Show the irreversible effects this session ran."}, Spec{"undo", "/undo", "Restore the workspace to the start of the last prompt."}, Spec{"diff", "/diff [all]", "Show what changed since the last prompt started; all: since the first prompt."}]

def line(s: Spec) -> String:
  match s:
    case Spec{n, u, d}:
      String.append(u, String.append(" - ", d))

def lines(ss: List<&2, Spec>, tail: List<&2, String>) -> List<&2, String>:
  match ss:
    case Nil{}:
      tail
    case s <> rest:
      line(s) <> lines(rest, tail)

def names(ss: List<&2, Spec>) -> List<&2, String>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Spec{n, u, d}:
          n <> names(rest)

def pick(xs: List<&2, String>, i: Nat) -> String:
  match xs:
    case Nil{}:
      ""
    case x <> rest:
      match i:
        case 0n:
          x
        case 1n+p:
          pick(rest, p)

def help() -> String:
  Ga.join("\n", "Commands:" <> lines(specs(), ["Other text goes to the agent."]))

def starting.at(b: Bool, l: String, rest: List<&2, String>) -> List<&2, String>:
  match b:
    case True{}:
      l <> rest
    case False{}:
      rest

def starting(+n: String, ss: List<&2, Spec>) -> List<&2, String>:
  match ss:
    case Nil{}:
      Nil{}
    case s <> rest:
      match s:
        case Spec{+m, u, d}:
          starting.at(String.starts_with(m, n), line(Spec{m, u, d}), starting(n, rest))

def suggest.far(+n: String, m: Maybe<&2, Nat>) -> String:
  match m:
    case None{}:
      String.append("No command /", String.append(n, String.append(". Not sent to the agent.\n", help())))
    case Some{j}:
      String.append("No command /", String.append(n, String.append(". Did you mean /", String.append(pick(names(specs()), j), "?\nNot sent to the agent. Send / for all commands."))))

def suggest.near(+n: String, ls: List<&2, String>) -> String:
  match ls:
    case Nil{}:
      suggest.far(n, Ss.suggest(n, names(specs())))
    case l <> rest:
      Ga.join("\n", l <> List.append(&2, String, rest, ["Send one of these. Send / for all commands."]))

def suggest(n: String) -> String:
  match n:
    case SNil{}:
      help()
    case SCon{+c, +t}:
      suggest.near(SCon{c, t}, starting(SCon{c, t}, specs()))

def none(args: List<&2, String>, c: Cmd) -> Maybe<&2, Cmd>:
  match args:
    case Nil{}:
      Some{c}
    case a <> rest:
      None{}

def one(args: List<&2, String>) -> Maybe<&2, Cmd>:
  match args:
    case Nil{}:
      None{}
    case a <> rest:
      match rest:
        case Nil{}:
          Some{CUse{a}}
        case b <> more:
          None{}

def upto(args: List<&2, String>) -> Maybe<&2, Maybe<&2, String>>:
  match args:
    case Nil{}:
      Some{None{}}
    case a <> rest:
      match rest:
        case Nil{}:
          Some{Some{a}}
        case b <> more:
          None{}

def model.all(rest: List<&2, String>) -> Maybe<&2, Cmd>:
  match rest:
    case Nil{}:
      Some{CModelAll{None{}}}
    case n <> more:
      none(more, CModelAll{Some{n}})

def model.first(all: Bool, a: String, rest: List<&2, String>) -> Maybe<&2, Cmd>:
  match all:
    case True{}:
      model.all(rest)
    case False{}:
      none(rest, CModel{Some{a}})

def model(args: List<&2, String>) -> Maybe<&2, Cmd>:
  match args:
    case Nil{}:
      Some{CModel{None{}}}
    case +a <> rest:
      model.first(String.eq(a, "all"), a, rest)

def reasoning(m: Maybe<&2, Maybe<&2, String>>) -> Maybe<&2, Cmd>:
  match m:
    case None{}:
      None{}
    case Some{a}:
      Some{CReasoning{a}}

def diff.one(all: Bool, rest: List<&2, String>) -> Maybe<&2, Cmd>:
  match all:
    case True{}:
      none(rest, CDiff{True{}})
    case False{}:
      None{}

def diff(args: List<&2, String>) -> Maybe<&2, Cmd>:
  match args:
    case Nil{}:
      Some{CDiff{False{}}}
    case +a <> rest:
      diff.one(String.eq(a, "all"), rest)

def command(i: Nat, args: List<&2, String>) -> Maybe<&2, Cmd>:
  match i:
    case 0n:
      none(args, CHelp{})
    case 1n:
      none(args, CSessions{})
    case 2n:
      one(args)
    case 3n:
      none(args, CLatest{})
    case 4n:
      none(args, CNew{})
    case 5n:
      none(args, CStop{})
    case 6n:
      none(args, CStatus{})
    case 7n:
      none(args, CMemory{})
    case 8n:
      model(args)
    case 9n:
      reasoning(upto(args))
    case 10n:
      none(args, CRestart{})
    case 11n:
      none(args, CEffects{})
    case 12n:
      none(args, CUndo{})
    case 13n+u:
      diff(args)

def find.at(b: Bool, i: Nat, later: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{i}
    case False{}:
      later

def find(+n: String, ns: List<&2, String>, +i: Nat) -> Maybe<&2, Nat>:
  match ns:
    case Nil{}:
      None{}
    case m <> rest:
      find.at(String.eq(n, m), i, find(n, rest, 1n+i))

def exact(m: Maybe<&2, Cmd>, i: Nat) -> Out:
  match m:
    case None{}:
      OAnswer{String.append("Usage: ", pick(lines(specs(), []), i))}
    case Some{c}:
      OCommand{c}

def unknown(+n: String, args: List<&2, String>) -> Out:
  match args:
    case Nil{}:
      OAnswer{suggest(n)}
    case a <> rest:
      OPrompt{}

def known(+n: String, args: List<&2, String>, m: Maybe<&2, Nat>) -> Out:
  match m:
    case None{}:
      unknown(n, args)
    case Some{+i}:
      exact(command(i, args), i)

def member(+n: String, xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> rest:
      Bool.or(String.eq(n, x), member(n, rest))

def session(b: Bool, +n: String, args: List<&2, String>) -> Out:
  match b:
    case True{}:
      OPrompt{}
    case False{}:
      known(n, args, find(n, names(specs()), 0n))

def name_char(+c: Char) -> Bool:
  Bool.or(Char.is_digit(c), Bool.or(Char.is_alpha(c), Bool.or(Char.is_eq(c, '-'), Char.is_eq(c, '_'))))

def shaped(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(name_char(c), shaped(t))

def lower(+n: String, args: List<&2, String>, sess: List<&2, String>) -> Out:
  session(member(n, sess), n, args)

def named(b: Bool, +name: String, args: List<&2, String>, sess: List<&2, String>) -> Out:
  match b:
    case True{}:
      lower(String.to_lower(name), args, sess)
    case False{}:
      OPrompt{}

def slash(b: Bool, +name: String, args: List<&2, String>, sess: List<&2, String>) -> Out:
  match b:
    case True{}:
      named(shaped(name), name, args, sess)
    case False{}:
      OPrompt{}

def first(w: String, args: List<&2, String>, sess: List<&2, String>) -> Out:
  match w:
    case SNil{}:
      OPrompt{}
    case SCon{c, +name}:
      slash(Char.is_eq(c, '/'), name, args, sess)

def parse.words(ws: List<&2, String>, sess: List<&2, String>) -> Out:
  match ws:
    case Nil{}:
      OPrompt{}
    case w <> args:
      first(w, args, sess)

def parse(text: String, sess: List<&2, String>) -> Out:
  parse.words(Ga.words(text), sess)
