import Base
import ./text_pat.bend as Tp

type Stop is Data:
  SStop{}
  SLength{}
  SOther{}
  SError{}

def lit(s: String, rest: List<&2, Tp.It>) -> List<&2, Tp.It>:
  match s:
    case SNil{}:
      rest
    case SCon{c, t}:
      Tp.One{Tp.CLit{c}} <> lit(t, rest)

def plus(+c: Tp.Cls, rest: List<&2, Tp.It>) -> List<&2, Tp.It>:
  Tp.One{c} <> Tp.Star{c} <> rest

def dig() -> Tp.Cls:
  Tp.CDig{}

def digc() -> Tp.Cls:
  Tp.CDigC{}

def lits.go(xs: List<&2, String>) -> List<&2, List<&2, Tp.It>>:
  match xs:
    case Nil{}:
      Nil{}
    case x <> t:
      lit(x, []) <> lits.go(t)

def lits(xs: List<&2, String>) -> Tp.Pat:
  Tp.Pat{False{}, lits.go(xs)}

def any_of(alts: List<&2, List<&2, Tp.It>>) -> Tp.Pat:
  Tp.Pat{False{}, alts}

def overflow_pats() -> List<&2, Tp.Pat>:
  [
    lits(["prompt is too long", "prompt too long"]),
    lits(["prompt exceeds max length", "request_too_large", "input is too long for requested model", "exceeds the context window"]),
    any_of([
      lit("exceeds maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", [])))),
      lit("exceeds the maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds the maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", [])))),
      lit("exceeds models maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds models maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", [])))),
      lit("exceeds the models maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds the models maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", [])))),
      lit("exceeds model's maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds model's maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", [])))),
      lit("exceeds the model's maximum context length of ", plus(digc(), lit(" token", []))),
      lit("exceeds the model's maximum context length", Tp.Star{Tp.CSp{}} <> lit("(", plus(digc(), lit(")", []))))
    ]),
    any_of([lit("input token count", Tp.Star{Tp.CAny{}} <> lit("exceeds the maximum", []))]),
    any_of([lit("maximum prompt length is ", [Tp.One{dig()}])]),
    lits(["reduce the length of the messages"]),
    any_of([lit("maximum context length is ", plus(dig(), lit(" tokens", [])))]),
    any_of([
      lit("exceeds maximum allowed input length of ", plus(digc(), lit(" token", []))),
      lit("exceeds the maximum allowed input length of ", plus(digc(), lit(" token", [])))
    ]),
    any_of([
      lit("input (", plus(dig(), lit(" tokens) is longer than the models context length (", plus(dig(), lit(" tokens)", []))))),
      lit("input (", plus(dig(), lit(" tokens) is longer than the model's context length (", plus(dig(), lit(" tokens)", [])))))
    ]),
    any_of([lit("exceeds the limit of ", [Tp.One{dig()}])]),
    lits(["exceeds the available context size", "greater than the context length", "context window exceeds limit", "exceeded model token limit"]),
    any_of([lit("too large for model with ", plus(dig(), lit(" maximum context length", [])))]),
    any_of([
      lit("prompt has ", plus(digc(), lit(" token, but the configured context size is ", plus(digc(), lit(" token", []))))),
      lit("prompt has ", plus(digc(), lit(" tokens, but the configured context size is ", plus(digc(), lit(" token", [])))))
    ]),
    lits(["model_context_window_exceeded", "prompt too long; exceeded context length", "prompt too long; exceeded max context length", "range of input length should be"]),
    lits(["context_length_exceeded", "context_length exceeded", "context length_exceeded", "context length exceeded", "too many tokens", "token limit exceeded"])
  ]

def cerebras_pat() -> Tp.Pat:
  +sp = {Tp.Star{Tp.CSp{}} : Tp.It}
  Tp.Pat{True{}, [
    lit("400", sp <> sp <> lit("(no body)", [])),
    lit("400", sp <> lit("status code", sp <> lit("(no body)", []))),
    lit("413", sp <> sp <> lit("(no body)", [])),
    lit("413", sp <> lit("status code", sp <> lit("(no body)", [])))
  ]}

def calm_pats() -> List<&2, Tp.Pat>:
  [Tp.Pat{True{}, [lit("throttling error:", []), lit("service unavailable:", [])]}, lits(["rate limit", "too many requests"])]

def is_error(s: Stop) -> Bool:
  match s:
    case SError{}:
      True{}
    case SStop{}:
      False{}
    case SLength{}:
      False{}
    case SOther{}:
      False{}

def is_stop(s: Stop) -> Bool:
  match s:
    case SStop{}:
      True{}
    case SLength{}:
      False{}
    case SOther{}:
      False{}
    case SError{}:
      False{}

def is_length(s: Stop) -> Bool:
  match s:
    case SLength{}:
      True{}
    case SStop{}:
      False{}
    case SOther{}:
      False{}
    case SError{}:
      False{}

def message_overflow(+msg: String, +provider: String) -> Bool:
  +f = Tp.fold_str(msg)
  Tp.pm.and(Bool.not(String.is_empty(msg)), u => Tp.pm.and(Bool.not(Tp.any(f, calm_pats())), v => Tp.pm.or(Tp.any(f, overflow_pats()), w => Tp.pm.and(String.eq(provider, "cerebras"), x => Tp.hit(f, cerebras_pat())))))

def usage_overflow(+stop: Stop, +window: Nat, +input: Nat, output: Nat) -> Bool:
  Bool.and(Nat.is_lt(0n, window), Bool.or(Bool.and(is_stop(stop), Nat.is_lt(window, input)), Bool.and(is_length(stop), Bool.and(Nat.is_eq(output, 0n), Nat.is_le(Nat.sub(window, Nat.div(window, 100n)), input)))))

def overflow(+stop: Stop, msg: String, provider: String, window: Nat, input: Nat, cache_read: Nat, output: Nat) -> Bool:
  Bool.or(Bool.and(is_error(stop), message_overflow(msg, provider)), usage_overflow(stop, window, Nat.add(input, cache_read), output))

def recoverable(stop: Stop, +desired: Nat, output: Nat) -> Bool:
  Bool.and(is_length(stop), Bool.and(Nat.is_lt(0n, desired), Nat.is_lt(output, desired)))
