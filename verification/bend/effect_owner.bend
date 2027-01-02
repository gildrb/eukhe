import Base

type Agent is Data:
  NoAgent{}
  Named{id: Nat}

type Entry is Data:
  Entry{root: Nat, origin: Nat, agent: Agent, key: Nat, run: Nat}

type Route is Data:
  Local{}
  Relay{}
  Refuse{}

type Outcome is Data:
  New{id: Nat, entry: Entry}
  Known{id: Nat}
  Refused{why: Nat}

def route(child: Bool, parent: Bool) -> Route:
  match child:
    case True{}:
      match parent:
        case True{}:
          Relay{}
        case False{}:
          Refuse{}
    case False{}:
      Local{}

def agent.ok(origin_is_root: Bool, has_agent: Bool) -> Bool:
  match origin_is_root:
    case True{}:
      Bool.not(has_agent)
    case False{}:
      has_agent

def agent.of(has_agent: Bool, id: Nat) -> Agent:
  match has_agent:
    case True{}:
      Named{id}
    case False{}:
      NoAgent{}

def admit.agent(
  ok: Bool,
  has_agent: Bool,
  agent_id: Nat,
  root: Nat,
  origin: Nat,
  key: Nat,
  run: Nat,
  exists: Bool,
  same_identity: Bool,
  existing_id: Nat,
  count: Nat,
) -> Outcome:
  match ok:
    case False{}:
      Refused{2n}
    case True{}:
      match exists:
        case True{}:
          match same_identity:
            case True{}:
              Known{existing_id}
            case False{}:
              Refused{3n}
        case False{}:
          New{1n+count, Entry{root, origin, agent.of(has_agent, agent_id), key, run}}

def admit(
  same_root: Bool,
  run_ok: Bool,
  origin_is_root: Bool,
  +has_agent: Bool,
  agent_id: Nat,
  root: Nat,
  origin: Nat,
  key: Nat,
  run: Nat,
  exists: Bool,
  same_identity: Bool,
  existing_id: Nat,
  count: Nat,
) -> Outcome:
  match same_root:
    case False{}:
      Refused{0n}
    case True{}:
      match run_ok:
        case False{}:
          Refused{1n}
        case True{}:
          admit.agent(agent.ok(origin_is_root, has_agent), has_agent, agent_id, root, origin, key, run, exists, same_identity, existing_id, count)

def apply(es: List<&2, Entry>, outcome: Outcome) -> List<&2, Entry>:
  match outcome:
    case New{id, entry}:
      List.append(&2, Entry, es, [entry])
    case Known{id}:
      es
    case Refused{why}:
      es
