import Base
import ../../bend/doc_commit.bend as Cm
import ../doc_commit.bend as DocCommit

type SpFile is Data:
  SpFile{op: Cm.Op, fault: Cm.Fault}

def sp_clean(ds: List<&2, SpFile>) -> List<&2, Cm.Doc>:
  match ds:
    case Nil{}:
      Nil{}
    case d <> rest:
      match d:
        case SpFile{k, x}:
          Cm.Doc{k, False{}, x} <> sp_clean(rest)

def sp_warned(w: Cm.Warn) -> Bool:
  match w:
    case Cm.NoWarn{}:
      False{}
    case Cm.SyncWarn{}:
      True{}
    case Cm.RemoveWarn{}:
      True{}

def sp_rep(f: Cm.Fate) -> Cm.Report:
  match f:
    case Cm.Noop{}:
      Cm.NotWritten{}
    case Cm.Wrote{o}:
      match o:
        case Cm.Lands{w}:
          Cm.Applied{sp_warned(w)}
        case Cm.Fails{}:
          Cm.NotWritten{}
    case Cm.Untried{}:
      Cm.NotWritten{}

def sp_reps(fs: List<&2, Cm.Fate>) -> List<&2, Cm.Report>:
  match fs:
    case Nil{}:
      Nil{}
    case f <> rest:
      sp_rep(f) <> sp_reps(rest)

def sp_quiet(fs: List<&2, Cm.Fate>) -> Bool:
  match fs:
    case Nil{}:
      True{}
    case f <> rest:
      match f:
        case Cm.Noop{}:
          sp_quiet(rest)
        case Cm.Wrote{o}:
          match o:
            case Cm.Lands{w}:
              False{}
            case Cm.Fails{}:
              sp_quiet(rest)
        case Cm.Untried{}:
          sp_quiet(rest)

def sp_rejects(fs: List<&2, Cm.Fate>) -> Bool:
  match fs:
    case Nil{}:
      False{}
    case f <> rest:
      match f:
        case Cm.Noop{}:
          sp_rejects(rest)
        case Cm.Wrote{o}:
          match o:
            case Cm.Lands{w}:
              False{}
            case Cm.Fails{}:
              sp_quiet(rest)
        case Cm.Untried{}:
          sp_rejects(rest)

def sp_reply.if(b: Bool, fs: List<&2, Cm.Fate>) -> Cm.Reply:
  match b:
    case True{}:
      Cm.Rejected{}
    case False{}:
      Cm.Answered{sp_reps(fs)}

def sp_reply.fates(+fs: List<&2, Cm.Fate>) -> Cm.Reply:
  sp_reply.if(sp_rejects(fs), fs)

law edit_reply_conflict:
  for +pre: List<&2, Cm.Doc>
  for +k: Cm.Op
  for +x: Cm.Fault
  for +post: List<&2, Cm.Doc>
  {Cm.reply(List.append(&2, Cm.Doc, pre, Cm.Doc{k, True{}, x} <> post)) == Cm.Rejected{} : Cm.Reply}

law edit_reply_exact:
  for +ds: List<&2, SpFile>
  {Cm.reply(sp_clean(ds)) == sp_reply.fates(DocCommit.sp_fates(sp_clean(ds))) : Cm.Reply}

def sp_get.of(b: Bool, g: Nat, rest: Maybe<&2, Nat>) -> Maybe<&2, Nat>:
  match b:
    case True{}:
      Some{g}
    case False{}:
      rest

def sp_get(+n: Nat, es: List<&2, Cm.Entry>) -> Maybe<&2, Nat>:
  match es:
    case Nil{}:
      None{}
    case e <> rest:
      match e:
        case Cm.Entry{m, g}:
          sp_get.of(Nat.is_eq(m, n), g, sp_get(n, rest))

def sp_has(+n: Nat, es: List<&2, Cm.Entry>) -> Bool:
  match es:
    case Nil{}:
      False{}
    case e <> rest:
      match e:
        case Cm.Entry{m, g}:
          Bool.or(Nat.is_eq(m, n), sp_has(n, rest))

law move_tests_exact:
  for +n: Nat
  for +es: List<&2, Cm.Entry>
  {Cm.has(n, es) == sp_has(n, es) : Bool} & {Cm.get(n, es) == sp_get(n, es) : Maybe<&2, Nat>}
