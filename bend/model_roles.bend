import Base

type Role is Data:
  Chat{}
  Memory{}
  Auxiliary{}
  Image{}
  Subagent{}
  Worker{}
  Gateway{}
  Query{}
  Titles{}
  Judge{}
  Translate{}
  Speech{}
  Dictation{}

type Choice is Data:
  Unset{}
  Sel{n: Nat}

type Owns is Data:
  Owns{chat: Choice, memory: Choice, auxiliary: Choice, image: Choice, subagent: Choice, worker: Choice, gateway: Choice, query: Choice, titles: Choice, judge: Choice, translate: Choice, speech: Choice, dictation: Choice}

type In is Data:
  In{owns: Owns, all: Choice}

type Src is Data:
  Own{n: Nat}
  All{n: Nat}
  Default{}

type Row is Data:
  Row{role: Role, src: Src}

def roles() -> List<&2, Role>:
  [Chat{}, Memory{}, Auxiliary{}, Image{}, Subagent{}, Worker{}, Gateway{}, Query{}, Titles{}, Judge{}, Translate{}, Speech{}, Dictation{}]

def takes_chat(r: Role) -> Bool:
  match r:
    case Chat{}:
      True{}
    case Memory{}:
      True{}
    case Auxiliary{}:
      True{}
    case Image{}:
      True{}
    case Subagent{}:
      True{}
    case Worker{}:
      True{}
    case Gateway{}:
      True{}
    case Query{}:
      True{}
    case Titles{}:
      True{}
    case Judge{}:
      True{}
    case Translate{}:
      True{}
    case Speech{}:
      False{}
    case Dictation{}:
      False{}

def own(o: Owns, r: Role) -> Choice:
  match o:
    case Owns{chat, memory, auxiliary, image, subagent, worker, gateway, query, titles, judge, translate, speech, dictation}:
      match r:
        case Chat{}:
          chat
        case Memory{}:
          memory
        case Auxiliary{}:
          auxiliary
        case Image{}:
          image
        case Subagent{}:
          subagent
        case Worker{}:
          worker
        case Gateway{}:
          gateway
        case Query{}:
          query
        case Titles{}:
          titles
        case Judge{}:
          judge
        case Translate{}:
          translate
        case Speech{}:
          speech
        case Dictation{}:
          dictation

def fill(takes: Bool, all: Choice) -> Src:
  match takes:
    case True{}:
      match all:
        case Unset{}:
          Default{}
        case Sel{n}:
          All{n}
    case False{}:
      Default{}

def source(r: Role, mine: Choice, all: Choice) -> Src:
  match mine:
    case Sel{n}:
      Own{n}
    case Unset{}:
      fill(takes_chat(r), all)

def rows(rs: List<&2, Role>, +o: Owns, +all: Choice) -> List<&2, Row>:
  match rs:
    case Nil{}:
      Nil{}
    case +r <> rest:
      Row{r, source(r, own(o, r), all)} <> rows(rest, o, all)

def resolve(x: In) -> List<&2, Row>:
  match x:
    case In{o, all}:
      rows(roles(), o, all)
