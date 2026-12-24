import Base
import ../bend/gateway_commands.bend as Gc
import ../bend/ffi_gateway_commands.bend as FGc
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ./gateway_answer.bend as GatewayAnswer
import ../bend/slash_suggest.bend as Ss
import ./doc_commit.bend as DocCommit

def gc_names() -> List<&2, String>:
  ["help", "sessions", "use", "latest", "new", "stop", "status", "memory", "model", "reasoning", "restart", "effects", "undo", "diff"]

def gc_lines() -> List<&2, String>:
  ["/help - Show the commands.", "/sessions - Show the newest sessions.", "/use N - Send messages to session N.", "/latest - Send messages to the newest session.", "/new - Start a new session.", "/stop - Stop the current turn.", "/status - Show the session state.", "/memory - Show the chat memory state.", "/model [all] [N] - Show the models; N switches to one; all N uses it for every role.", "/reasoning [level] - Show the thinking level; a level sets it.", "/restart - Restart the gateway on the installed eukhe version (applies a downloaded update).", "/effects - Show the irreversible effects this session ran.", "/undo - Restore the workspace to the start of the last prompt.", "/diff [all] - Show what changed since the last prompt started; all: since the first prompt."]

def gc_help() -> String:
  "Commands:\n/help - Show the commands.\n/sessions - Show the newest sessions.\n/use N - Send messages to session N.\n/latest - Send messages to the newest session.\n/new - Start a new session.\n/stop - Stop the current turn.\n/status - Show the session state.\n/memory - Show the chat memory state.\n/model [all] [N] - Show the models; N switches to one; all N uses it for every role.\n/reasoning [level] - Show the thinking level; a level sets it.\n/restart - Restart the gateway on the installed eukhe version (applies a downloaded update).\n/effects - Show the irreversible effects this session ran.\n/undo - Restore the workspace to the start of the last prompt.\n/diff [all] - Show what changed since the last prompt started; all: since the first prompt.\nOther text goes to the agent."

def gc_at(xs: List<&2, String>, i: Nat) -> String:
  match xs:
    case Nil{}:
      ""
    case x <> t:
      match i:
        case 0n:
          x
        case 1n+p:
          gc_at(t, p)

def gc_char(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(Bool.and(U32.is_ge(x, 48), U32.is_le(x, 57)), Bool.or(Bool.or(Bool.and(U32.is_ge(x, 65), U32.is_le(x, 90)), Bool.and(U32.is_ge(x, 97), U32.is_le(x, 122))), Bool.or(U32.is_eq(x, 45), U32.is_eq(x, 95))))

def gc_name(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(gc_char(c), gc_name(t))

def gc_in(+n: String, xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(String.eq(n, x), gc_in(n, t))

def gc_keep(b: Bool, l: String, rest: List<&2, String>) -> List<&2, String>:
  match b:
    case True{}:
      l <> rest
    case False{}:
      rest

def gc_starting(+n: String, ns: List<&2, String>, ls: List<&2, String>) -> List<&2, String>:
  match ns:
    case Nil{}:
      Nil{}
    case x <> t:
      match ls:
        case Nil{}:
          Nil{}
        case l <> u:
          gc_keep(String.starts_with(x, n), l, gc_starting(n, t, u))

def gc_listing(ls: List<&2, String>) -> String:
  match ls:
    case Nil{}:
      "Send one of these. Send / for all commands."
    case l <> t:
      String.append(l, String.append("\n", gc_listing(t)))

def gc_slash(w: String) -> Bool:
  match w:
    case SNil{}:
      False{}
    case SCon{c, n}:
      Bool.and(Char.is_eq(c, '/'), gc_name(n))

def gc_slash_first(ws: List<&2, String>) -> Bool:
  match ws:
    case Nil{}:
      False{}
    case w <> rest:
      gc_slash(w)

def gc_plain_has(k: Nat) -> Bool:
  match k:
    case 0n:
      True{}
    case 1n:
      True{}
    case 2n:
      True{}
    case 3n:
      True{}
    case 4n:
      True{}
    case 5n:
      True{}
    case 6n:
      True{}
    case 7n:
      True{}
    case 8n:
      True{}
    case 9n+u:
      False{}

def gc_plain_at(k: Nat) -> Nat:
  match k:
    case 0n:
      0n
    case 1n:
      1n
    case 2n:
      3n
    case 3n:
      4n
    case 4n:
      5n
    case 5n:
      6n
    case 6n:
      7n
    case 7n:
      11n
    case 8n:
      12n
    case 9n+u:
      0n

def gc_plain_cmd(k: Nat) -> Gc.Cmd:
  match k:
    case 0n:
      Gc.CHelp{}
    case 1n:
      Gc.CSessions{}
    case 2n:
      Gc.CLatest{}
    case 3n:
      Gc.CNew{}
    case 4n:
      Gc.CStop{}
    case 5n:
      Gc.CStatus{}
    case 6n:
      Gc.CMemory{}
    case 7n:
      Gc.CEffects{}
    case 8n:
      Gc.CUndo{}
    case 9n+u:
      Gc.CHelp{}

def gc_opt(m: Maybe<&2, String>) -> List<&2, String>:
  match m:
    case None{}:
      Nil{}
    case Some{a}:
      [a]

def gc_diff_words(all: Bool) -> List<&2, String>:
  match all:
    case False{}:
      Nil{}
    case True{}:
      ["all"]

def gc_w_req(q: FGc.Req, rest: String) -> String:
  match q:
    case FGc.QParse{t, ns}:
      Wr.put_str(t, Wr.put_list(~String, ~Wr.put_str, ns, rest))

def gc_w_arg(m: Maybe<&2, String>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{a}:
      Wr.put_nat(1n, Wr.put_str(a, ""))

def gc_w_cmd(c: Gc.Cmd) -> String:
  match c:
    case Gc.CHelp{}:
      Wr.put_nat(0n, "")
    case Gc.CSessions{}:
      Wr.put_nat(1n, "")
    case Gc.CUse{a}:
      Wr.put_nat(2n, Wr.put_str(a, ""))
    case Gc.CLatest{}:
      Wr.put_nat(3n, "")
    case Gc.CNew{}:
      Wr.put_nat(4n, "")
    case Gc.CStop{}:
      Wr.put_nat(5n, "")
    case Gc.CStatus{}:
      Wr.put_nat(6n, "")
    case Gc.CMemory{}:
      Wr.put_nat(7n, "")
    case Gc.CModel{m}:
      Wr.put_nat(8n, gc_w_arg(m))
    case Gc.CReasoning{m}:
      Wr.put_nat(9n, gc_w_arg(m))
    case Gc.CModelAll{m}:
      Wr.put_nat(10n, gc_w_arg(m))
    case Gc.CRestart{}:
      Wr.put_nat(11n, "")
    case Gc.CEffects{}:
      Wr.put_nat(12n, "")
    case Gc.CUndo{}:
      Wr.put_nat(13n, "")
    case Gc.CDiff{all}:
      match all:
        case False{}:
          Wr.put_nat(14n, Wr.put_nat(0n, ""))
        case True{}:
          Wr.put_nat(14n, Wr.put_nat(1n, ""))

def gc_w_out(o: Gc.Out) -> String:
  match o:
    case Gc.OCommand{c}:
      Wr.put_nat(0n, gc_w_cmd(c))
    case Gc.OAnswer{t}:
      Wr.put_nat(1n, Wr.put_str(t, ""))
    case Gc.OPrompt{}:
      Wr.put_nat(2n, "")

def gc_w_reply(q: FGc.Req) -> String:
  match q:
    case FGc.QParse{t, ns}:
      gc_w_out(Gc.parse(t, ns))

def gc_fit_req(q: FGc.Req) -> Bool:
  match q:
    case FGc.QParse{t, +ns}:
      Bool.and(LawsBase.wire_fits(String.length(t)), Bool.and(LawsBase.wire_fits(List.length(&2, String, ns)), DocCommit.sp_fit_strs(ns)))

law gateway_commands_prompt:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for first: {gc_slash_first(GatewayAnswer.ga_words_of(t)) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OPrompt{} : Gc.Out}

law gateway_commands_session:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +args: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> args : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for ses: {gc_in(String.to_lower(name), sess) == True{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OPrompt{} : Gc.Out}

law gateway_commands_plain:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +k: Nat
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for few: {gc_plain_has(k) == True{} : Bool}
  for cmd: {String.to_lower(name) == gc_at(gc_names(), gc_plain_at(k)) : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{gc_plain_cmd(k)} : Gc.Out}

law gateway_commands_plain_usage:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +k: Nat
  for +a: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> more) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for few: {gc_plain_has(k) == True{} : Bool}
  for cmd: {String.to_lower(name) == gc_at(gc_names(), gc_plain_at(k)) : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), gc_plain_at(k)))} : Gc.Out}

law gateway_commands_use:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, a] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "use" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CUse{a}} : Gc.Out}

law gateway_commands_use_usage:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +args: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> args : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "use" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  for count: {Nat.is_eq(List.length(&2, String, args), 1n) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 2n))} : Gc.Out}

law gateway_commands_model_list:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CModel{None{}}} : Gc.Out}

law gateway_commands_model_switch:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, a] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  for other: {String.eq(a, "all") == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CModel{Some{a}}} : Gc.Out}

law gateway_commands_model_all:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, "all"] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CModelAll{None{}}} : Gc.Out}

law gateway_commands_model_all_set:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +n: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, "all", n] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CModelAll{Some{n}}} : Gc.Out}

law gateway_commands_model_usage_pair:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +b: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, a, b] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  for other: {String.eq(a, "all") == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 8n))} : Gc.Out}

law gateway_commands_model_usage_long:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +b: String
  for +c: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> (b <> (c <> more))) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "model" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 8n))} : Gc.Out}

law gateway_commands_reasoning:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +m: Maybe<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> gc_opt(m) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "reasoning" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CReasoning{m}} : Gc.Out}

law gateway_commands_reasoning_usage:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +b: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> (b <> more)) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "reasoning" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 9n))} : Gc.Out}

law gateway_commands_restart:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "restart" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CRestart{}} : Gc.Out}

law gateway_commands_restart_usage:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> more) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "restart" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{"Usage: /restart - Restart the gateway on the installed eukhe version (applies a downloaded update)."} : Gc.Out}

law gateway_commands_diff:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +all: Bool
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> gc_diff_words(all) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "diff" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OCommand{Gc.CDiff{all}} : Gc.Out}

law gateway_commands_diff_usage_word:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', name}, a] : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "diff" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  for other: {String.eq(a, "all") == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 13n))} : Gc.Out}

law gateway_commands_diff_usage_long:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +b: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> (b <> more)) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for cmd: {String.to_lower(name) == "diff" : String}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.append("Usage: ", gc_at(gc_lines(), 13n))} : Gc.Out}

law gateway_commands_lone_slash:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', SNil{}}] : List<&2, String>}
  for own: {gc_in("", sess) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{gc_help()} : Gc.Out}

law gateway_commands_listing:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +c: Char
  for +n: String
  for +l: String
  for +ls: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', SCon{c, n}}] : List<&2, String>}
  for nm: {gc_name(SCon{c, n}) == True{} : Bool}
  for own: {gc_in(String.to_lower(SCon{c, n}), sess) == False{} : Bool}
  for none: {gc_in(String.to_lower(SCon{c, n}), gc_names()) == False{} : Bool}
  for pre: {gc_starting(String.to_lower(SCon{c, n}), gc_names(), gc_lines()) == l <> ls : List<&2, String>}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{gc_listing(l <> ls)} : Gc.Out}

law gateway_commands_near:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +c: Char
  for +n: String
  for +j: Nat
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', SCon{c, n}}] : List<&2, String>}
  for nm: {gc_name(SCon{c, n}) == True{} : Bool}
  for own: {gc_in(String.to_lower(SCon{c, n}), sess) == False{} : Bool}
  for none: {gc_in(String.to_lower(SCon{c, n}), gc_names()) == False{} : Bool}
  for pre: {gc_starting(String.to_lower(SCon{c, n}), gc_names(), gc_lines()) == Nil{} : List<&2, String>}
  for sug: {Ss.suggest(String.to_lower(SCon{c, n}), gc_names()) == Some{j} : Maybe<&2, Nat>}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.concat(["No command /", String.to_lower(SCon{c, n}), ". Did you mean /", gc_at(gc_names(), j), "?\nNot sent to the agent. Send / for all commands."])} : Gc.Out}

law gateway_commands_far:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +c: Char
  for +n: String
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == [SCon{'/', SCon{c, n}}] : List<&2, String>}
  for nm: {gc_name(SCon{c, n}) == True{} : Bool}
  for own: {gc_in(String.to_lower(SCon{c, n}), sess) == False{} : Bool}
  for none: {gc_in(String.to_lower(SCon{c, n}), gc_names()) == False{} : Bool}
  for pre: {gc_starting(String.to_lower(SCon{c, n}), gc_names(), gc_lines()) == Nil{} : List<&2, String>}
  for sug: {Ss.suggest(String.to_lower(SCon{c, n}), gc_names()) == None{} : Maybe<&2, Nat>}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OAnswer{String.concat(["No command /", String.to_lower(SCon{c, n}), ". Not sent to the agent.\n", gc_help()])} : Gc.Out}

law gateway_commands_unknown_words:
  for +t: GatewayAnswer.GaText
  for +sess: List<&2, String>
  for +name: String
  for +a: String
  for +more: List<&2, String>
  for +well: {GatewayAnswer.ga_well(t, True{}) == True{} : Bool}
  for ws: {GatewayAnswer.ga_words_of(t) == SCon{'/', name} <> (a <> more) : List<&2, String>}
  for nm: {gc_name(name) == True{} : Bool}
  for own: {gc_in(String.to_lower(name), sess) == False{} : Bool}
  for none: {gc_in(String.to_lower(name), gc_names()) == False{} : Bool}
  {Gc.parse(GatewayAnswer.ga_spell(t), sess) == Gc.OPrompt{} : Gc.Out}

law gateway_commands_example:
  {[Gc.parse("/help", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/dynamic-workflow --size large review the repo", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/compact", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/use 3", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/hlep", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model 2", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/reasoning", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/reasoning high", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model 2 3", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/reasoning low extra", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model all", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model all 3", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/model all 3 4", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/restart", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"]), Gc.parse("/restart now", ["compact", "refine", "goal", "autonomous", "remind", "force", "dynamic-workflow", "autoresearch"])] == [Gc.OCommand{Gc.CHelp{}}, Gc.OPrompt{}, Gc.OPrompt{}, Gc.OCommand{Gc.CUse{"3"}}, Gc.OAnswer{"No command /hlep. Did you mean /help?\nNot sent to the agent. Send / for all commands."}, Gc.OCommand{Gc.CModel{None{}}}, Gc.OCommand{Gc.CModel{Some{"2"}}}, Gc.OCommand{Gc.CReasoning{None{}}}, Gc.OCommand{Gc.CReasoning{Some{"high"}}}, Gc.OAnswer{"Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role."}, Gc.OAnswer{"Usage: /reasoning [level] - Show the thinking level; a level sets it."}, Gc.OCommand{Gc.CModelAll{None{}}}, Gc.OCommand{Gc.CModelAll{Some{"3"}}}, Gc.OAnswer{"Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role."}, Gc.OCommand{Gc.CRestart{}}, Gc.OAnswer{"Usage: /restart - Restart the gateway on the installed eukhe version (applies a downloaded update)."}] : List<&2, Gc.Out>}

law gateway_commands_more_example:
  {[Gc.parse("/", []), Gc.parse("/he", []), Gc.parse("/use", []), Gc.parse("/tmp/x", []), Gc.parse("/xyz more words", []), Gc.parse("/HELP", []), Gc.parse("/xyz", []), Gc.parse(" \n", []), Gc.parse("/s", []), Gc.parse(" /use  a ", []), Gc.parse("/stop x", []), Gc.parse("/Reasoning", []), Gc.parse("/m", []), Gc.parse("/model ALL 3", []), Gc.parse("/re", []), Gc.parse("/Restart", []), Gc.parse("/e", []), Gc.parse("/u", []), Gc.parse("/d", []), Gc.parse("/Undo", []), Gc.parse("/diff all", []), Gc.parse("/diff ALL", []), Gc.parse("/effects x", []), Gc.parse("/undo now", []), Gc.parse("/undp", [])] == [Gc.OAnswer{gc_help()}, Gc.OAnswer{"/help - Show the commands.\nSend one of these. Send / for all commands."}, Gc.OAnswer{"Usage: /use N - Send messages to session N."}, Gc.OPrompt{}, Gc.OPrompt{}, Gc.OCommand{Gc.CHelp{}}, Gc.OAnswer{String.append("No command /xyz. Not sent to the agent.\n", gc_help())}, Gc.OPrompt{}, Gc.OAnswer{"/sessions - Show the newest sessions.\n/stop - Stop the current turn.\n/status - Show the session state.\nSend one of these. Send / for all commands."}, Gc.OCommand{Gc.CUse{"a"}}, Gc.OAnswer{"Usage: /stop - Stop the current turn."}, Gc.OCommand{Gc.CReasoning{None{}}}, Gc.OAnswer{"/memory - Show the chat memory state.\n/model [all] [N] - Show the models; N switches to one; all N uses it for every role.\nSend one of these. Send / for all commands."}, Gc.OAnswer{"Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role."}, Gc.OAnswer{"/reasoning [level] - Show the thinking level; a level sets it.\n/restart - Restart the gateway on the installed eukhe version (applies a downloaded update).\nSend one of these. Send / for all commands."}, Gc.OCommand{Gc.CRestart{}}, Gc.OAnswer{"/effects - Show the irreversible effects this session ran.\nSend one of these. Send / for all commands."}, Gc.OAnswer{"/use N - Send messages to session N.\n/undo - Restore the workspace to the start of the last prompt.\nSend one of these. Send / for all commands."}, Gc.OAnswer{"/diff [all] - Show what changed since the last prompt started; all: since the first prompt.\nSend one of these. Send / for all commands."}, Gc.OCommand{Gc.CUndo{}}, Gc.OCommand{Gc.CDiff{True{}}}, Gc.OAnswer{"Usage: /diff [all] - Show what changed since the last prompt started; all: since the first prompt."}, Gc.OAnswer{"Usage: /effects - Show the irreversible effects this session ran."}, Gc.OAnswer{"Usage: /undo - Restore the workspace to the start of the last prompt."}, Gc.OAnswer{"No command /undp. Did you mean /undo?\nNot sent to the agent. Send / for all commands."}] : List<&2, Gc.Out>}

law gateway_commands_entry_answers:
  for +q: FGc.Req
  for h: {gc_fit_req(q) == True{} : Bool}
  {FGc.ffi(gc_w_req(q, "")) == gc_w_reply(q) : String}

law gateway_commands_entry_reads:
  for +q: FGc.Req
  for +rest: String
  for h: {gc_fit_req(q) == True{} : Bool}
  {FGc.get_req(gc_w_req(q, rest)) == Wr.Got{q, rest} : Wr.Dec<FGc.Req>}

law gateway_commands_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FGc.ffi(s)) == False{} : Bool}
  exs r: FGc.Req
  {s == gc_w_req(r, "") : String} & {gc_fit_req(r) == True{} : Bool}

law gateway_commands_entry_req_exact:
  for +s: String
  for +q: FGc.Req
  for +rest: String
  for +h: {FGc.get_req(s) == Wr.Got{q, rest} : Wr.Dec<FGc.Req>}
  {s == gc_w_req(q, rest) : String} & {gc_fit_req(q) == True{} : Bool}

law gateway_commands_entry_req_example:
  {[FGc.get_req(""), FGc.get_req("01,x0,"), FGc.get_req("5,ab")] == [Wr.Bad{}, Wr.Bad{}, Wr.Bad{}] : List<&2, Wr.Dec<FGc.Req>>}

law gateway_commands_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FGc.ffi(s)) == True{} : Bool}
  {FGc.ffi(s) == Wr.err("gateway_commands: malformed request") : String}

law gateway_commands_entry_example:
  {[FGc.ffi("5,/help0,"), FGc.ffi("6,/use 30,"), FGc.ffi("4,/use0,"), FGc.ffi("8,/compact1,7,compact"), FGc.ffi("2,hi0,"), FGc.ffi("5,/help0,x"), FGc.ffi("x"), FGc.ffi("6,/model0,"), FGc.ffi("8,/model 20,"), FGc.ffi("15,/reasoning high0,"), FGc.ffi("10,/model 2 30,"), FGc.ffi("10,/model all0,"), FGc.ffi("12,/model all 30,"), FGc.ffi("8,/restart0,"), FGc.ffi("12,/restart now0,"), FGc.ffi("8,/effects0,"), FGc.ffi("5,/undo0,"), FGc.ffi("5,/diff0,"), FGc.ffi("9,/diff all0,"), FGc.ffi("10,/diff some0,")] == ["0,0,", "0,2,1,3", "1,43,Usage: /use N - Send messages to session N.", "2,", "2,", Wr.err("gateway_commands: malformed request"), Wr.err("gateway_commands: malformed request"), "0,8,0,", "0,8,1,1,2", "0,9,1,4,high", "1,91,Usage: /model [all] [N] - Show the models; N switches to one; all N uses it for every role.", "0,10,0,", "0,10,1,1,3", "0,11,", "1,99,Usage: /restart - Restart the gateway on the installed eukhe version (applies a downloaded update).", "0,12,", "0,13,", "0,14,0,", "0,14,1,", "1,98,Usage: /diff [all] - Show what changed since the last prompt started; all: since the first prompt."] : List<&2, String>}

