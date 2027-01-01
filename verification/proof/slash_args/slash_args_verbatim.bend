import Base
import ../../bend/slash_args.bend as Sa
import ../../bend/ffi_slash_args.bend as FSa
import ../../bend/gateway_answer.bend as Ga
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/gateway_answer.bend as GatewayAnswer
import ../../laws/slash_args/entry.bend as SlashArgsEntry
import ../../laws/slash_args/model.bend as SlashArgs
import ../../laws/wire.bend as Wire
import ../base/staging.bend as LStg
import ../wire/wire_str_decimal.bend as PWireStrDecimal
import ./slash_args_entry_answers.bend as PSlashArgsEntryAnswers
import ./slash_args_words_split.bend as PSlashArgsWordsSplit

def sv.seen(st: Sa.Tok) -> Type:
  match st:
    case Sa.Tok{q, cur, quoted, done}:
      {List.is_empty(&2, String, Sa.tok.push(cur, quoted, done)) == False{} : Bool}

def sv.quote(same: Bool, q: Char, c: Char, cur: String, quoted: Bool, done: List<&2, String>,
  h: sv.seen(Sa.Tok{Some{q}, cur, quoted, done})) -> sv.seen(Sa.tok.in_quote(same, q, c, cur, quoted, done)):
  match same:
    case True{}:
      h
    case False{}:
      {==}

def sv.out(opens: Bool, white: Bool, c: Char, cur: String, quoted: Bool, done: List<&2, String>,
  h: sv.seen(Sa.Tok{None{}, cur, quoted, done})) -> sv.seen(Sa.tok.out(opens, white, c, cur, quoted, done)):
  match opens white:
    case True{} _:
      match cur:
        case SNil{}:
          {==}
        case SCon{x, xs}:
          {==}
    case False{} True{}:
      h
    case False{} False{}:
      {==}

def sv.step(+c: Char, st: Sa.Tok, h: sv.seen(st)) -> sv.seen(Sa.tok.step(c, st)):
  match st:
    case Sa.Tok{q, cur, quoted, done}:
      match q:
        case None{}:
          sv.out(SlashArgs.sa_qc(c), Ga.space(c), c, cur, quoted, done, h)
        case Some{+x}:
          sv.quote(Char.is_eq(c, x), x, c, cur, quoted, done, h)

def sv.rev(xs: List<&2, String>, acc: List<&2, String>, h: {List.is_empty(&2, String, acc) == False{} : Bool}) ->
  {List.is_empty(&2, String, List.reverse.go(&2, String, xs, acc)) == False{} : Bool}:
  match xs:
    case Nil{}:
      h
    case x <> t:
      sv.rev(t, x <> acc, {==})

def sv.finish(xs: List<&2, String>, h: {List.is_empty(&2, String, xs) == False{} : Bool}) ->
  {List.is_empty(&2, String, List.reverse(&2, String, xs)) == False{} : Bool}:
  match xs:
    case Nil{}:
      h
    case x <> t:
      sv.rev(t, [x], {==})

def sv.go(s: String, +st: Sa.Tok, h: sv.seen(st)) -> {List.is_empty(&2, String, Sa.tok.go(s, st)) == False{} : Bool}:
  match s:
    case SNil{}:
      match st:
        case Sa.Tok{q, cur, quoted, done}:
          sv.finish(Sa.tok.push(cur, quoted, done), h)
    case SCon{+c, t}:
      sv.go(t, Sa.tok.step(c, st), sv.step(c, st, h))

def sv.head(opens: Bool, c: Char) -> sv.seen(Sa.tok.out(opens, False{}, c, "", False{}, [])):
  match opens:
    case True{}:
      {==}
    case False{}:
      {==}

def sv.nonempty(+c: Char, t: String, start: {GatewayAnswer.ga_white(c) == False{} : Bool}) ->
  {List.is_empty(&2, String, Sa.words(SCon{c, t})) == False{} : Bool}:
  %Equal.sym(Bool, Ga.space(c), False{}, start) : {List.is_empty(&2, String, Sa.tok.go(t, Sa.tok.out(SlashArgs.sa_qc(c), _, c, "", False{}, []))) == False{} : Bool}
  sv.go(t, Sa.tok.out(SlashArgs.sa_qc(c), False{}, c, "", False{}, []), sv.head(SlashArgs.sa_qc(c), c))

def sv.words(g: String, +s: String, +blank: {GatewayAnswer.ga_empty(g) == True{} : Bool}) ->
  {Sa.words(g ++ s) == Sa.words(s) : List<&2, String>}:
  match g:
    case SNil{}:
      {==}
    case SCon{+c, +t}:
      cw = LStg.stg.and_l(GatewayAnswer.ga_white(c), GatewayAnswer.ga_empty(t), blank)
      tw = LStg.stg.and_r(GatewayAnswer.ga_white(c), GatewayAnswer.ga_empty(t), blank)
      %sv.words(t, s, tw) : {Sa.words(SCon{c, t ++ s}) == _ : List<&2, String>}
      SlashArgs.slash_args_words_split("", {==}, c, cw, t ++ s)

def sv.prefix(+word: String, closed: {SlashArgs.sa_closed(word) == True{} : Bool}, +a: Char, +g: String, +s: String,
  +blank: {GatewayAnswer.ga_empty(SCon{a, g}) == True{} : Bool}) ->
  {Sa.words(word ++ SCon{a, g ++ s}) == List.append(&2, String, Sa.words(word), Sa.words(s)) : List<&2, String>}:
  aw = LStg.stg.and_l(GatewayAnswer.ga_white(a), GatewayAnswer.ga_empty(g), blank)
  gw = LStg.stg.and_r(GatewayAnswer.ga_white(a), GatewayAnswer.ga_empty(g), blank)
  %sv.words(g, s, gw) : {Sa.words(word ++ SCon{a, g ++ s}) == List.append(&2, String, Sa.words(word), _) : List<&2, String>}
  SlashArgs.slash_args_words_split(word, closed, a, aw, g ++ s)

def sv.skip(g: String, +c: Char, +t: String, +blank: {GatewayAnswer.ga_empty(g) == True{} : Bool}, start: {GatewayAnswer.ga_white(c) == False{} : Bool}) ->
  {Sa.command.skip(g ++ SCon{c, t}, True{}) == SCon{c, t} : String}:
  match g:
    case SNil{}:
      %Equal.sym(Bool, Ga.space(c), False{}, start) : {Sa.command.skip.at(_, c, t, u => Sa.command.skip(t, True{})) == SCon{c, t} : String}
      {==}
    case SCon{+a, +r}:
      aw = LStg.stg.and_l(GatewayAnswer.ga_white(a), GatewayAnswer.ga_empty(r), blank)
      rw = LStg.stg.and_r(GatewayAnswer.ga_white(a), GatewayAnswer.ga_empty(r), blank)
      +s = r ++ SCon{c, t}
      %Equal.sym(Bool, Ga.space(a), True{}, aw) : {Sa.command.skip.at(_, a, s, u => Sa.command.skip(s, True{})) == SCon{c, t} : String}
      sv.skip(r, c, t, rw, start)

def sv.after(+a: Char, +g: String, +c: Char, +t: String, +blank: {GatewayAnswer.ga_empty(SCon{a, g}) == True{} : Bool}, start: {GatewayAnswer.ga_white(c) == False{} : Bool}) ->
  {Sa.command.skip(Sa.command.skip(SCon{a, g ++ SCon{c, t}}, False{}), True{}) == SCon{c, t} : String}:
  aw = LStg.stg.and_l(GatewayAnswer.ga_white(a), GatewayAnswer.ga_empty(g), blank)
  +s = g ++ SCon{c, t}
  %Equal.sym(Bool, Ga.space(a), True{}, aw) : {Sa.command.skip(Sa.command.skip.at(Bool.not(_), a, s, u => Sa.command.skip(s, False{})), True{}) == SCon{c, t} : String}
  sv.skip(SCon{a, g}, c, t, blank, start)

def sv.task(+a: Char, +between: String, +b: Char, +gap: String, +c: Char, +t: String,
  +first: {GatewayAnswer.ga_empty(SCon{a, between}) == True{} : Bool},
  +second: {GatewayAnswer.ga_empty(SCon{b, gap}) == True{} : Bool},
  +start: {GatewayAnswer.ga_white(c) == False{} : Bool}) ->
  {Sa.auto_command(SlashArgsEntry.sae_literal(a, between, b, gap, SCon{c, t})) == Sa.ATask{SCon{c, t}} : Sa.Auto}:
  +p = {SCon{c, t} : String}
  +r = {SCon{b, gap ++ p} : String}
  +d = "--" ++ r
  +s = SlashArgsEntry.sae_literal(a, between, b, gap, p)
  %Equal.sym(List<&2, String>, Sa.words(s), "on" <> Sa.words(d), sv.prefix("on", {==}, a, between, d, first)) : {Sa.command.words(_, s) == Sa.ATask{p} : Sa.Auto}
  %Equal.sym(List<&2, String>, Sa.words(d), "--" <> Sa.words(p), sv.prefix("--", {==}, b, gap, p, second)) : {Sa.command.words("on" <> _, s) == Sa.ATask{p} : Sa.Auto}
  %Equal.sym(Bool, List.is_empty(&2, String, Sa.words(p)), False{}, sv.nonempty(c, t, start)) : {Sa.command.pick(True{}, True{}, Bool.not(_), "on" <> "--" <> Sa.words(p), s) == Sa.ATask{p} : Sa.Auto}
  %Equal.sym(String, Sa.command.tail(s), d, sv.after(a, between, '-', SCon{'-', r}, first, {==})) : {Sa.ATask{Sa.command.tail(_)} == Sa.ATask{p} : Sa.Auto}
  %sv.after(b, gap, c, t, second, start) : {Sa.ATask{Sa.command.tail(d)} == Sa.ATask{_} : Sa.Auto}
  {==}

def sv.request(long: Bool, +args: String) ->
  {SlashArgsEntry.sae_req(FSa.QCommand{long, args}, "") == "3," ++ SCon{LawsBase.wire_bool_char(long), LawsBase.wire_dec_str(args, "")} : String}:
  match long:
    case False{}:
      %Wire.wire_str_decimal(args, "") : {"3,F" ++ Wr.put_str(args, "") == "3,F" ++ _ : String}
      {==}
    case True{}:
      %Wire.wire_str_decimal(args, "") : {"3,T" ++ Wr.put_str(args, "") == "3,T" ++ _ : String}
      {==}

def SlashArgsEntry.slash_args_verbatim(long, a, between, b, gap, c, t, first, second, start, fit):
  +p = {SCon{c, t} : String}
  +s = SlashArgsEntry.sae_literal(a, between, b, gap, p)
  +q = {FSa.QCommand{long, s} : FSa.Req}
  %sv.request(long, s) : {FSa.ffi(_) == "4," ++ LawsBase.wire_dec_str(p, "") : String}
  %Wire.wire_str_decimal(p, "") : {FSa.ffi(SlashArgsEntry.sae_req(q, "")) == "4," ++ _ : String}
  %sv.task(a, between, b, gap, c, t, first, second, start) : {FSa.ffi(SlashArgsEntry.sae_req(q, "")) == SlashArgsEntry.sae_auto(_) : String}
  SlashArgsEntry.slash_args_entry_answers(q, fit)

def sv.auto_witness() -> {FSa.ffi("3,F19,on -- --gate=é\t🦀  \n") == "4,13,--gate=é\t🦀  \n" : String}:
  SlashArgsEntry.slash_args_verbatim(False{}, ' ', "", ' ', "", '-', "-gate=é\t🦀  \n", {==}, {==}, {==}, {==})

def sv.autonomous_witness() -> {FSa.ffi("3,T23,on\t  --\n\t\"修 复\"  --off\r\n") == "4,14,\"修 复\"  --off\r\n" : String}:
  SlashArgsEntry.slash_args_verbatim(True{}, '\t', "  ", '\n', "\t", '"', "修 复\"  --off\r\n", {==}, {==}, {==}, {==})
