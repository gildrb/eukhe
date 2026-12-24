import Base
import ./optchat/bits.bend as OBits
import ./optchat/node.bend as ONode
import ./optchat/info.bend as OInfo

type W is Data:
  W1{}
  W2{}
  W3{}
  W4{}

def W.size(c: W) -> Nat:
  match c:
    case W1{}:
      1n
    case W2{}:
      2n
    case W3{}:
      3n
    case W4{}:
      4n

def Text.len(t: List<&2, W>) -> Nat:
  match t:
    case Nil{}:
      0n
    case c <> rest:
      Nat.add(W.size(c), Text.len(rest))

def cut(t: List<&2, W>, room: Nat) -> List<&2, W>:
  match t:
    case Nil{}:
      Nil{}
    case c <> rest:
      match c room:
        case W1{} 1n+r:
          W1{} <> cut(rest, r)
        case W2{} 2n+r:
          W2{} <> cut(rest, r)
        case W3{} 3n+r:
          W3{} <> cut(rest, r)
        case W4{} 4n+r:
          W4{} <> cut(rest, r)
        case _ _:
          Nil{}

type Reply is Data:
  Erred{}
  Says{text: List<&2, W>}

type Line is Data:
  Line{calls: Nat, line: Maybe<&2, List<&2, W>>}

def Line.calls(o: Line) -> Nat:
  match o:
    case Line{c, l}:
      c

def Line.line(o: Line) -> Maybe<&2, List<&2, W>>:
  match o:
    case Line{c, l}:
      l

def Line.more(o: Line) -> Line:
  match o:
    case Line{c, l}:
      Line{1n+c, l}

def shorter(+len: Nat, best: Maybe<&2, List<&2, W>>, bl: Nat) -> Bool:
  match best:
    case None{}:
      True{}
    case Some{b}:
      Nat.is_lt(len, bl)

def line.end(+node: Nat, best: Maybe<&2, List<&2, W>>, input: List<&2, W>) -> List<&2, W>:
  match best:
    case None{}:
      cut(input, node)
    case Some{b}:
      cut(b, node)

def line.next(fit: Bool, less: Bool, ws: List<&2, W>, +node: Nat, best: Maybe<&2, List<&2, W>>, input: List<&2, W>, rec: Line) -> Line:
  match fit less:
    case True{} _:
      Line{1n, Some{ws}}
    case False{} False{}:
      Line{1n, Some{line.end(node, best, input)}}
    case False{} True{}:
      Line.more(rec)

def line.go(tries: Nat, +node: Nat, +best: Maybe<&2, List<&2, W>>, +bl: Nat, rs: List<&2, Reply>, +input: List<&2, W>) -> Line:
  match tries:
    case 0n:
      Line{0n, Some{line.end(node, best, input)}}
    case 1n+p:
      match rs:
        case Nil{}:
          Line{1n, None{}}
        case r <> rest:
          match r:
            case Erred{}:
              Line{1n, None{}}
            case Says{ws}:
              match ws:
                case Nil{}:
                  Line{1n, Some{line.end(node, best, input)}}
                case +w <> +t:
                  +len = Text.len(w <> t)
                  line.next(Nat.is_le(len, node), shorter(len, best, bl), w <> t, node, best, input, line.go(p, node, Some{w <> t}, len, rest, input))

def line(tries: Nat, +node: Nat, +input: List<&2, W>, rs: List<&2, Reply>) -> Line:
  line.go(tries, node, None{}, 0n, rs, input)

type Lst is Data:
  Lst{left: Nat, made: Nat, node: Nat, best: Maybe<&2, List<&2, W>>, bl: Nat, input: List<&2, W>}

type Fin is Data:
  Whole{text: List<&2, W>}
  CutReply{text: List<&2, W>}
  CutBest{text: List<&2, W>}
  CutInput{text: List<&2, W>}
  Errored{}

type Next is Data:
  Ends{calls: Nat, end: Fin}
  Asks{st: Lst}

def Lst.made(st: Lst) -> Nat:
  match st:
    case Lst{left, made, node, best, bl, input}:
      made

def end.of(best: Maybe<&2, List<&2, W>>, input: List<&2, W>) -> Fin:
  match best:
    case None{}:
      CutInput{input}
    case Some{b}:
      CutBest{b}

def Fin.line(+node: Nat, e: Fin) -> Maybe<&2, List<&2, W>>:
  match e:
    case Whole{ws}:
      Some{ws}
    case CutReply{ws}:
      Some{cut(ws, node)}
    case CutBest{b}:
      Some{cut(b, node)}
    case CutInput{i}:
      Some{cut(i, node)}
    case Errored{}:
      None{}

def line.again(left: Nat, st: Lst) -> Next:
  match left st:
    case 0n Lst{l, made, node, best, bl, input}:
      Ends{made, end.of(best, input)}
    case 1n+q st:
      Asks{st}

def line.says(fit: Bool, less: Bool, +p: Nat, +made: Nat, +node: Nat, best: Maybe<&2, List<&2, W>>, input: List<&2, W>, ws: List<&2, W>, +len: Nat) -> Next:
  match fit less:
    case True{} _:
      Ends{1n+made, Whole{ws}}
    case False{} False{}:
      Ends{1n+made, end.of(best, input)}
    case False{} True{}:
      match p:
        case 0n:
          Ends{1n+made, CutReply{ws}}
        case 1n+q:
          Asks{Lst{1n+q, 1n+made, node, Some{ws}, len, input}}

def line.step(st: Lst, r: Reply) -> Next:
  match st:
    case Lst{left, made, +node, best, +bl, input}:
      match left:
        case 0n:
          Ends{made, end.of(best, input)}
        case 1n+p:
          match r:
            case Erred{}:
              Ends{1n+made, Errored{}}
            case Says{ws}:
              match ws:
                case Nil{}:
                  Ends{1n+made, end.of(best, input)}
                case +w <> +t:
                  +len = Text.len(w <> t)
                  +b = best
                  line.says(Nat.is_le(len, node), shorter(len, b, bl), p, made, node, b, input, w <> t, len)

def line.open(+tries: Nat, node: Nat, input: List<&2, W>) -> Next:
  line.again(tries, Lst{tries, 0n, node, None{}, 0n, input})

def line.drive(rs: List<&2, Reply>, n: Next, +node: Nat) -> Line:
  match rs n:
    case _ Ends{c, e}:
      Line{c, Fin.line(node, e)}
    case Nil{} Asks{st}:
      Line{1n+Lst.made(st), None{}}
    case r <> rest Asks{st}:
      line.drive(rest, line.step(st, r), node)

type Pend is Data:
  Made{}
  Owed{n: Nat}

type Outcome is Data:
  Built{}
  Failed{}
  Disk{}
  Stopped{}

def Owed.after(o: Outcome, n: Nat) -> Pend:
  match o:
    case Built{}:
      Made{}
    case Failed{}:
      match n:
        case 0n:
          Made{}
        case 1n+m:
          Owed{m}
    case Disk{}:
      Owed{n}
    case Stopped{}:
      Owed{n}

def Pend.after(p: Pend, o: Outcome) -> Pend:
  match p:
    case Made{}:
      Made{}
    case Owed{n}:
      Owed.after(o, n)

def Outcome.lands(o: Outcome) -> Bool:
  match o:
    case Built{}:
      True{}
    case Failed{}:
      True{}
    case Disk{}:
      False{}
    case Stopped{}:
      False{}

def Pend.weight(p: Pend) -> Nat:
  match p:
    case Made{}:
      0n
    case Owed{n}:
      1n+n

def measure(ps: List<&2, Pend>) -> Nat:
  match ps:
    case Nil{}:
      0n
    case p <> rest:
      Nat.add(Pend.weight(p), measure(rest))

def Pend.done(p: Pend) -> Bool:
  match p:
    case Made{}:
      True{}
    case Owed{n}:
      False{}

def settled(ps: List<&2, Pend>) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case p <> rest:
      Bool.and(Pend.done(p), settled(rest))

def Pend.pending(p: Pend) -> Bool:
  Bool.not(Pend.done(p))

def pending_at(ps: List<&2, Pend>, k: Nat) -> Bool:
  match ps k:
    case Nil{} _:
      False{}
    case p <> rest 0n:
      Pend.pending(p)
    case p <> rest 1n+j:
      pending_at(rest, j)

def hit(ps: List<&2, Pend>, k: Nat, o: Outcome) -> List<&2, Pend>:
  match ps k:
    case Nil{} _:
      Nil{}
    case p <> rest 0n:
      Pend.after(p, o) <> rest
    case p <> rest 1n+j:
      p <> hit(rest, j, o)

type End is Data:
  End{k: Nat, o: Outcome}

def run(es: List<&2, End>, ps: List<&2, Pend>) -> List<&2, Pend>:
  match es:
    case Nil{}:
      ps
    case End{k, o} <> rest:
      run(rest, hit(ps, k, o))

def hits(es: List<&2, End>, +ps: List<&2, Pend>) -> Nat:
  match es:
    case Nil{}:
      0n
    case End{+k, +o} <> rest:
      Nat.add(OBits.bit(Bool.and(pending_at(ps, k), Outcome.lands(o)), 0n), hits(rest, hit(ps, k, o)))

def Pend.run(os: List<&2, Outcome>, p: Pend) -> Pend:
  match os:
    case Nil{}:
      p
    case o <> rest:
      Pend.run(rest, Pend.after(p, o))

def settle.line(built: Bool, +p: Nat) -> Pend:
  match built:
    case True{}:
      Made{}
    case False{}:
      Owed{p}

def settle.start(+p: Nat, +info: OInfo.Info, v: List<&2, ONode.Node>) -> List<&2, Pend>:
  match v:
    case Nil{}:
      Nil{}
    case h <> rest:
      settle.line(OInfo.Info.built(info, h), p) <> settle.start(p, info, rest)

def unbuilt(+info: OInfo.Info, v: List<&2, ONode.Node>) -> Nat:
  match v:
    case Nil{}:
      0n
    case h <> rest:
      Nat.add(OBits.bit(Bool.not(OInfo.Info.built(info, h)), 0n), unbuilt(info, rest))

def needed(+info: OInfo.Info, +v: List<&2, ONode.Node>, ns: List<&2, ONode.Node>) -> Bool:
  match ns:
    case Nil{}:
      True{}
    case +n <> rest:
      Bool.and(Bool.and(ONode.Nodes.has(v, n), Bool.not(OInfo.Info.built(info, n))), needed(info, v, rest))

def kept(+info: OInfo.Info, +v: List<&2, ONode.Node>, bs: List<&2, ONode.Node>, +ws: List<&2, ONode.Node>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case +b <> rest:
      Bool.and(OBits.Bool.implies(Bool.and(ONode.Nodes.has(v, b), Bool.not(OInfo.Info.built(info, b))), ONode.Nodes.has(ws, b)), kept(info, v, rest, ws))

def idle(+info: OInfo.Info, v: List<&2, ONode.Node>, +busy: List<&2, ONode.Node>) -> Bool:
  match v:
    case Nil{}:
      False{}
    case +h <> rest:
      Bool.or(Bool.and(Bool.not(OInfo.Info.built(info, h)), Bool.not(ONode.Nodes.has(busy, h))), idle(info, rest, busy))
