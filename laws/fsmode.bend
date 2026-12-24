import Base
import ../bend/fsmode.bend as Fs
import ../bend/ffi_fsmode.bend as FFs
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law socket_dir_owned:
  for d: Fs.Seen
  for used: {Fs.socket_dir(d) == Fs.Use{} : Fs.Verdict}
  {Fs.Seen.safe(d) == True{} : Bool}

law socket_dir_progress:
  for d: Fs.Seen
  for safe: {Fs.Seen.safe(d) == True{} : Bool}
  {Fs.socket_dir(d) == Fs.Use{} : Fs.Verdict}

law socket_dir_created_used:
  {Fs.socket_dir(Fs.made(Fs.dir_mode())) == Fs.Use{} : Fs.Verdict}

law socket_dir_group_read_used:
  {Fs.socket_dir(Fs.made(Fs.Mode{7n, 5n, 0n})) == Fs.Use{} : Fs.Verdict} &
  {Fs.socket_dir(Fs.made(Fs.Mode{7n, 7n, 0n})) == Fs.Refuse{} : Fs.Verdict}

law peer_same_uid:
  for p: Nat
  for own: Nat
  for ok: {Fs.peer(p, own) == Fs.Accept{} : Fs.Peer}
  {p == own : Nat}

law peer_own_accepted:
  for own: Nat
  {Fs.peer(own, own) == Fs.Accept{} : Fs.Peer}

law private_on_create:
  for k: Fs.Made
  {Fs.Mode.loose(Fs.made_mode(k)) == False{} : Bool}

law mode_tight_is_private:
  for +u: Nat
  for +g: Nat
  for +o: Nat
  for tight: {Fs.Mode.loose(Fs.Mode{u, g, o}) == False{} : Bool}
  {g == 0n : Nat} & {o == 0n : Nat}

def wbit(+m: Nat, w: Nat) -> Bool:
  Nat.is_eq(Nat.mod(Nat.div(m, w), 2n), 1n)

def dir_reply.dir(mine: Bool, loose: Bool) -> String:
  match mine:
    case False{}:
      Wr.put_nat(2n, Wr.put_nat(2n, ""))
    case True{}:
      match loose:
        case True{}:
          Wr.put_nat(2n, Wr.put_nat(3n, ""))
        case False{}:
          Wr.put_nat(1n, "")

def dir_reply(k: Fs.Node, +u: Nat, +o: Nat, +m: Nat) -> String:
  match k:
    case Fs.Missing{}:
      Wr.put_nat(0n, Wr.put_nat(7n, Wr.put_nat(0n, Wr.put_nat(0n, ""))))
    case Fs.Dir{}:
      dir_reply.dir(Nat.is_eq(u, o), Bool.or(wbit(m, 16n), wbit(m, 2n)))
    case Fs.Link{}:
      Wr.put_nat(2n, Wr.put_nat(0n, ""))
    case Fs.Other{}:
      Wr.put_nat(2n, Wr.put_nat(1n, ""))

def cwd_reply.stat(s: Fs.Stat) -> String:
  match s:
    case Fs.Absent{}:
      Wr.put_nat(2n, "")
    case Fs.AFile{}:
      Wr.put_nat(3n, "")
    case Fs.ADir{}:
      Wr.put_nat(0n, "")

def cwd_reply.named(empty: Bool, s: Fs.Stat) -> String:
  match empty:
    case True{}:
      Wr.put_nat(1n, "")
    case False{}:
      cwd_reply.stat(s)

def cwd_reply(c: Maybe<&2, String>, s: Fs.Stat) -> String:
  match c:
    case None{}:
      Wr.put_nat(1n, "")
    case Some{p}:
      cwd_reply.named(String.is_empty(p), s)

def spell_node(k: Fs.Node, rest: String) -> String:
  match k:
    case Fs.Missing{}:
      Wr.put_nat(0n, rest)
    case Fs.Dir{}:
      Wr.put_nat(1n, rest)
    case Fs.Link{}:
      Wr.put_nat(2n, rest)
    case Fs.Other{}:
      Wr.put_nat(3n, rest)

def spell_stat(s: Fs.Stat, rest: String) -> String:
  match s:
    case Fs.Absent{}:
      Wr.put_nat(0n, rest)
    case Fs.AFile{}:
      Wr.put_nat(1n, rest)
    case Fs.ADir{}:
      Wr.put_nat(2n, rest)

def spell_ask(a: Fs.Ask) -> String:
  match a:
    case Fs.AskDir{k, u, o, m}:
      Wr.put_nat(0n, spell_node(k, Wr.put_nat(u, Wr.put_nat(o, Wr.put_nat(m, "")))))
    case Fs.AskPeer{p, o}:
      Wr.put_nat(1n, Wr.put_nat(p, Wr.put_nat(o, "")))
    case Fs.AskMade{k}:
      match k:
        case Fs.DirMade{}:
          Wr.put_nat(2n, Wr.put_nat(0n, ""))
        case Fs.FileMade{}:
          Wr.put_nat(2n, Wr.put_nat(1n, ""))
    case Fs.AskCwd{c, s}:
      match c:
        case None{}:
          Wr.put_nat(3n, Wr.put_nat(0n, spell_stat(s, "")))
        case Some{p}:
          Wr.put_nat(3n, Wr.put_nat(1n, Wr.put_str(p, spell_stat(s, ""))))

def ask_fits(a: Fs.Ask) -> Bool:
  match a:
    case Fs.AskDir{k, u, o, m}:
      Bool.and(LawsBase.wire_fits(u), Bool.and(LawsBase.wire_fits(o), LawsBase.wire_fits(m)))
    case Fs.AskPeer{p, o}:
      Bool.and(LawsBase.wire_fits(p), LawsBase.wire_fits(o))
    case Fs.AskMade{k}:
      True{}
    case Fs.AskCwd{c, s}:
      match c:
        case None{}:
          True{}
        case Some{p}:
          LawsBase.wire_fits(String.length(p))

def spell_answer(a: Fs.Ask) -> String:
  match a:
    case Fs.AskDir{k, u, o, m}:
      dir_reply(k, u, o, m)
    case Fs.AskPeer{p, o}:
      Wr.put_bool(Nat.is_eq(p, o), "")
    case Fs.AskMade{k}:
      match k:
        case Fs.DirMade{}:
          Wr.put_nat(7n, Wr.put_nat(0n, Wr.put_nat(0n, "")))
        case Fs.FileMade{}:
          Wr.put_nat(6n, Wr.put_nat(0n, Wr.put_nat(0n, "")))
    case Fs.AskCwd{c, s}:
      cwd_reply(c, s)

def perm(h: Nat, g: Nat, o: Nat) -> Nat:
  Nat.add(Nat.mul(h, 64n), Nat.add(Nat.mul(g, 8n), o))

def writes(d: Nat) -> Bool:
  match d:
    case 0n:
      False{}
    case 1n:
      False{}
    case 2n:
      True{}
    case 3n:
      True{}
    case 4n:
      False{}
    case 5n:
      False{}
    case 6n:
      True{}
    case 7n:
      True{}
    case 8n+p:
      False{}

def write_reply(w: Bool) -> String:
  match w:
    case True{}:
      "2,3,"
    case False{}:
      "1,"

law fsmode_ffi_answers:
  for +a: Fs.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FFs.ffi(spell_ask(a)) == spell_answer(a) : String}

law socket_dir_write_bits:
  for +u: Nat
  for +h: Nat
  for +g: Nat
  for +o: Nat
  for gd: {Nat.is_lt(g, 8n) == True{} : Bool}
  for od: {Nat.is_lt(o, 8n) == True{} : Bool}
  for fits: {ask_fits(Fs.AskDir{Fs.Dir{}, u, u, perm(h, g, o)}) == True{} : Bool}
  {FFs.ffi(spell_ask(Fs.AskDir{Fs.Dir{}, u, u, perm(h, g, o)})) == write_reply(Bool.or(writes(g), writes(o))) : String}

law cwd_opens_only_named_dir:
  for +c: Maybe<&2, String>
  for +s: Fs.Stat
  for fits: {ask_fits(Fs.AskCwd{c, s}) == True{} : Bool}
  for opened: {FFs.ffi(spell_ask(Fs.AskCwd{c, s})) == "0," : String}
  exs p: String
  {c == Some{p} : Maybe<&2, String>} & {String.is_empty(p) == False{} : Bool} & {s == Fs.ADir{} : Fs.Stat}

law fsmode_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FFs.ffi(s), "E fsmode: malformed request") == False{} : Bool}
  exs a: Fs.Ask
  {s == spell_ask(a) : String} & {ask_fits(a) == True{} : Bool}

law fsmode_ffi_example:
  {FFs.ffi("0,0,0,1000,0,") == "0,7,0,0," : String} &
  {FFs.ffi("0,1,1000,1000,448,") == "1," : String} &
  {FFs.ffi("0,1,1000,1000,493,") == "1," : String} &
  {FFs.ffi("0,1,1000,1000,464,") == "2,3," : String} &
  {FFs.ffi("0,1,1000,1000,450,") == "2,3," : String} &
  {FFs.ffi("0,1,0,1000,448,") == "2,2," : String} &
  {FFs.ffi("0,2,1000,1000,511,") == "2,0," : String} &
  {FFs.ffi("1,5,6,") == "F" : String} &
  {FFs.ffi("2,1,") == "6,0,0," : String} &
  {FFs.ffi("3,1,4,/tmp0,") == "2," : String} &
  {FFs.ffi("3,1,0,2,") == "1," : String} &
  {FFs.ffi("3,1,4,/tmp1,") == "3," : String} &
  {FFs.ffi("1,5,5,x") == "E fsmode: malformed request" : String}

law cwd_is_explicit:
  for c: Fs.Cwd
  for p: Nat
  for ok: {Fs.open(c) == Fs.Opened{p} : Fs.Open}
  {c == Fs.DirCwd{p} : Fs.Cwd}

law cwd_gone_refused:
  for p: Nat
  {Fs.open(Fs.GoneCwd{p}) == Fs.Gone{p} : Fs.Open}

law cwd_file_refused:
  for p: Nat
  {Fs.open(Fs.FileCwd{p}) == Fs.NotDir{p} : Fs.Open}

law cwd_dir_opens:
  for p: Nat
  {Fs.open(Fs.DirCwd{p}) == Fs.Opened{p} : Fs.Open}

def set_spec(d: Nat) -> Bool:
  match d:
    case 0n:
      False{}
    case 1n+p:
      True{}

law fsmode_modes_exact:
  for u: Nat
  for g: Nat
  for o: Nat
  {Fs.made_mode(Fs.DirMade{}) == Fs.Mode{7n, 0n, 0n} : Fs.Mode} & {Fs.made_mode(Fs.FileMade{}) == Fs.Mode{6n, 0n, 0n} : Fs.Mode} & {Fs.dir_mode() == Fs.Mode{7n, 0n, 0n} : Fs.Mode} & {Fs.Mode.loose(Fs.Mode{u, g, o}) == Bool.or(set_spec(g), set_spec(o)) : Bool}

def made_spec(m: Fs.Mode) -> Fs.Seen:
  match m:
    case Fs.Mode{u, g, o}:
      Fs.Seen{Fs.Dir{}, True{}, Bool.or(wbit(g, 2n), wbit(o, 2n))}

law fsmode_made_exact:
  for m: Fs.Mode
  {Fs.made(m) == made_spec(m) : Fs.Seen}
