import Base
import ../bend/shape.bend as S
import ../bend/preview_shapes.bend as PS

def sp_r(+x: U32) -> S.Rg:
  S.Rg{x, x}

def sp_js() -> List<&2, S.Rg>:
  [S.Rg{9, 13}, sp_r(32), sp_r(160), sp_r(5760), S.Rg{8192, 8202}, S.Rg{8232, 8233}, sp_r(8239), sp_r(8287), sp_r(12288), sp_r(65279)]

def sp_white() -> List<&2, S.Rg>:
  [S.Rg{9, 13}, sp_r(32), sp_r(133), sp_r(160), sp_r(5760), S.Rg{8192, 8202}, S.Rg{8232, 8233}, sp_r(8239), sp_r(8287), sp_r(12288)]

def sp_in(rs: List<&2, S.Rg>) -> S.Cls:
  S.Cls{S.Codes{rs}, False{}, False{}}

def sp_not(rs: List<&2, S.Rg>) -> S.Cls:
  S.Cls{S.Codes{rs}, True{}, False{}}

def sp_blank() -> S.Cls:
  sp_in(sp_js())

def sp_space() -> S.Cls:
  S.Cls{S.Space{}, False{}, False{}}

def sp_dark() -> S.Cls:
  S.Cls{S.Space{}, True{}, False{}}

def sp_wordc() -> S.Cls:
  sp_in([S.Rg{48, 57}, S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}])

def sp_lead() -> S.Cls:
  sp_in([S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}])

def sp_dotted() -> S.Cls:
  sp_in([sp_r(46), S.Rg{48, 57}, S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}])

def sp_q() -> S.Cls:
  sp_in([sp_r(34), sp_r(39)])

def sp_nq() -> S.Cls:
  sp_not([sp_r(34), sp_r(39)])

def sp_nolf() -> S.Cls:
  sp_not([sp_r(10)])

def sp_1(c: S.Cls) -> S.Piece:
  S.Run{c, 1n, Some{1n}}

def sp_some(c: S.Cls) -> S.Piece:
  S.Run{c, 1n, None{}}

def sp_any(c: S.Cls) -> S.Piece:
  S.Run{c, 0n, None{}}

def sp_t(s: String) -> S.Piece:
  S.Lit{s}

def sp_or_none(ps: List<&2, S.Piece>) -> S.Piece:
  S.Opt{ps}

def sp_name() -> List<&2, S.Piece>:
  [sp_1(sp_lead()), sp_any(sp_wordc())]

def sp_await() -> S.Piece:
  sp_or_none([sp_t("await"), sp_some(sp_blank())])

def sp_one_of.go(t: List<&2, List<&2, S.Piece>>, a: List<&2, S.Piece>) -> List<&2, S.Piece>:
  match t:
    case Nil{}:
      a
    case b <> r:
      [S.Alt{a, sp_one_of.go(r, b)}]

def sp_one_of(xs: List<&2, List<&2, S.Piece>>) -> List<&2, S.Piece>:
  match xs:
    case Nil{}:
      Nil{}
    case a <> t:
      sp_one_of.go(t, a)

def sp_lits(xs: List<&2, String>) -> List<&2, List<&2, S.Piece>>:
  match xs:
    case Nil{}:
      Nil{}
    case w <> t:
      [S.Lit{w}] <> sp_lits(t)

def sp_folds(xs: List<&2, String>) -> List<&2, List<&2, S.Piece>>:
  match xs:
    case Nil{}:
      Nil{}
    case w <> t:
      [S.Fold{w}] <> sp_folds(t)

def sp_words(xs: List<&2, String>) -> List<&2, S.Piece>:
  sp_one_of(sp_lits(xs))

def sp_cat(a: List<&2, S.Piece>, b: List<&2, S.Piece>) -> List<&2, S.Piece>:
  List.append(&2, S.Piece, a, b)

def sp_line(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.AtStart{}, ps, True{}}

def sp_starts(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.AtStart{}, ps, False{}}

def sp_holds(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.Anywhere{}, ps, False{}}

def sp_ends(ps: List<&2, S.Piece>) -> S.Shape:
  S.Shape{S.Anywhere{}, ps, True{}}

def sp_secret_name(xs: List<&2, List<&2, S.Piece>>) -> S.Piece:
  S.Cap{[S.Ahead{sp_cat([sp_any(sp_wordc())], sp_one_of(xs)), False{}}, sp_1(sp_lead()), sp_any(sp_wordc())]}

def sp_secrets() -> List<&2, String>:
  ["token", "key", "secret", "password"]

def sp_assign() -> List<&2, S.Piece>:
  [sp_any(sp_blank()), sp_1(sp_lead()), sp_any(sp_wordc()), sp_or_none([sp_any(sp_blank()), sp_t(":"), sp_any(sp_space()), sp_some(sp_not([sp_r(61)]))]), sp_any(sp_blank()), sp_t("="), sp_any(sp_blank()), sp_await()]

def sp_subprocess() -> List<&2, S.Piece>:
  sp_cat([sp_t("subprocess.")], sp_cat(sp_words(["run", "check_call", "check_output", "Popen"]), [sp_t("("), sp_any(sp_space())]))

def sp_tabs() -> S.Piece:
  sp_any(sp_in([sp_r(9), sp_r(32)]))

def sp_cr() -> S.Piece:
  sp_1(sp_in([sp_r(13)]))

def sp_lf() -> S.Piece:
  sp_1(sp_in([sp_r(10)]))

def sp_table() -> List<&2, S.Shape>:
  [sp_holds([sp_some(sp_blank())]),
   sp_holds([S.Run{sp_in([sp_r(43), sp_r(47), S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}]), 80n, None{}}, S.Run{sp_in([sp_r(61)]), 0n, Some{2n}}]),
   sp_holds([S.Bound{}, sp_secret_name(sp_lits(sp_secrets())), sp_any(sp_blank()), sp_t("="), sp_any(sp_blank()), S.Cap{[sp_1(sp_q())]}, sp_any(sp_nq()), S.Same{2n}]),
   sp_holds([S.Bound{}, sp_secret_name(sp_folds(sp_secrets())), sp_any(sp_blank()), sp_t("="), sp_any(sp_blank()), S.Ahead{[S.Fold{"<redacted>"}], True{}}, S.Ahead{[sp_1(sp_q())], True{}}, sp_some(sp_dark())]),
   sp_holds([S.Bound{}, S.Cap{[S.Fold{"authorization:"}, sp_any(sp_space()), sp_or_none([S.Fold{"bearer"}, sp_some(sp_space())])]}, sp_some(sp_not(List.append(&2, S.Rg, sp_white(), [sp_r(34), sp_r(39)])))]),
   sp_holds([S.Cap{[sp_1(sp_q())]}, sp_t("sk-"), sp_some(sp_nq()), S.Same{1n}]),
   sp_holds([S.Cap{[sp_1(sp_q())]}, S.Run{sp_nolf(), 160n, None{}}, S.Same{1n}]),
   sp_starts([sp_any(sp_blank()), sp_t("!")]),
   sp_starts([sp_any(sp_blank()), sp_t("cd"), sp_some(sp_blank()), S.Cap{[sp_some(sp_not([sp_r(38), sp_r(59), sp_r(124)]))]}, S.Alt{[sp_t("&&")], [sp_t(";")]}, sp_any(sp_blank())]),
   sp_starts([sp_any(sp_blank()), sp_t("#")]),
   sp_line([sp_any(sp_blank()), sp_t("set"), sp_some(sp_blank()), sp_1(sp_in([sp_r(43), sp_r(45)])), sp_any(sp_in([S.Rg{65, 90}, S.Rg{97, 122}])), S.Many{[sp_some(sp_blank()), sp_or_none([sp_1(sp_in([sp_r(43), sp_r(45)]))]), sp_some(sp_wordc())], 0n}, sp_or_none([sp_some(sp_blank()), sp_t("pipefail")]), sp_any(sp_blank())]),
   sp_starts(sp_one_of([[sp_t("export"), sp_some(sp_blank()), sp_some(sp_wordc()), sp_t("=")], [sp_t("source"), sp_some(sp_blank()), sp_some(sp_dark())], [sp_t("."), sp_some(sp_blank()), sp_some(sp_dark())]])),
   sp_holds(sp_one_of([[sp_t("\""), S.Cap{[sp_any(sp_not([sp_r(34)]))]}, sp_t("\"")], [sp_t("'"), S.Cap{[sp_any(sp_not([sp_r(39)]))]}, sp_t("'")], [S.Cap{[sp_some(sp_dark())]}]])),
   sp_starts([sp_t("./")]),
   sp_ends([S.Alt{[S.Begin{}], [sp_t("/")]}, sp_t("vitest/dist/cli.js")]),
   sp_holds([sp_any(sp_dark()), sp_t("node_modules/.bin/")]),
   sp_holds([sp_any(sp_space()), S.Alt{[sp_t("&&")], [sp_t(";")]}, sp_any(sp_space())]),
   sp_holds([sp_t("<<"), sp_or_none([sp_t("-")]), sp_any(sp_space()), sp_or_none([sp_1(sp_q())]), S.Cap{sp_name()}, sp_or_none([sp_1(sp_q())])]),
   sp_holds([S.Bound{}, sp_or_none([sp_t("uv"), sp_some(sp_blank()), sp_t("run"), sp_some(sp_blank())]), sp_t("python"), sp_or_none([sp_t("3")]), S.Bound{}]),
   sp_holds([S.Alt{[S.Begin{}], [sp_1(sp_not([sp_r(46), S.Rg{48, 57}, S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}]))]}, S.Alt{[sp_t("bash")], [sp_t("sh")]}, S.Bound{}]),
   sp_holds([S.Bound{}, sp_t("node"), S.Bound{}]),
   sp_holds([S.Bound{}, S.Alt{[sp_t("cat")], [sp_t("tee")]}, S.Bound{}, sp_any(sp_nolf()), S.Alt{[sp_t(">")], [sp_1(sp_space())]}, S.Cap{[sp_some(sp_dark())]}, sp_any(sp_space()), sp_t("<<"), sp_or_none([sp_t("-")])]),
   sp_holds([S.Bound{}, sp_t("apply_patch"), S.Bound{}]),
   sp_holds(sp_cat([S.Bound{}], sp_cat(sp_one_of([[sp_t("rm")], [sp_t("mv")], [sp_t("cp")], [sp_t("git"), sp_some(sp_blank()), S.Alt{[sp_t("add")], [sp_t("commit")]}], [sp_t("npm"), sp_some(sp_blank()), sp_t("install")], [sp_t("sed"), sp_some(sp_blank()), sp_t("-i")], [sp_t("perl"), sp_some(sp_blank()), sp_t("-pi")], [sp_t("tee")], [sp_t("cat"), sp_any(sp_blank()), sp_t(">")], [sp_t("apply_patch")]]), [S.Bound{}]))),
   sp_starts([sp_any(sp_blank()), S.Alt{[sp_t("import"), sp_some(sp_blank()), sp_1(sp_dark())], [sp_t("from"), sp_some(sp_blank()), sp_some(sp_dark()), sp_some(sp_blank()), sp_t("import"), sp_some(sp_blank())]}]),
   sp_starts([sp_any(sp_blank())]),
   sp_starts([sp_any(sp_blank()), sp_await(), sp_1(sp_lead()), sp_any(sp_dotted()), sp_any(sp_blank()), sp_t("(")]),
   sp_starts(sp_cat([sp_any(sp_blank()), sp_await()], sp_cat(sp_words(["print", "len", "str", "repr", "int", "float", "list", "dict", "set", "tuple"]), [sp_any(sp_blank()), sp_t("(")]))),
   sp_line([sp_t("print("), S.Cap{[sp_any(sp_nolf())]}, sp_t(")")]),
   sp_starts([sp_any(sp_blank()), S.Cap{sp_name()}, sp_any(sp_blank()), sp_t("="), sp_any(sp_blank()), S.Alt{[sp_t("Path")], [sp_t("pathlib.Path")]}, sp_t("("), S.Cap{[sp_1(sp_q())]}, S.Cap{[sp_some(sp_nq())]}, S.Same{2n}, sp_t(")")]),
   sp_starts([sp_any(sp_blank()), S.Cap{sp_name()}, sp_any(sp_blank()), sp_t("="), sp_any(sp_blank()), S.Cap{[sp_1(sp_q())]}, S.Cap{[sp_some(sp_nq())]}, S.Same{2n}]),
   sp_starts([sp_or_none([sp_t("await"), sp_some(sp_space())]), S.Cap{sp_name()}, sp_t("."), S.Cap{sp_words(["write_text", "write_bytes", "read_text", "read_bytes", "mkdir", "unlink", "rename", "replace", "touch"])}, sp_any(sp_space()), sp_t("(")]),
   sp_holds(sp_cat(sp_subprocess(), [S.Cap{[sp_1(sp_in([sp_r(34), sp_r(96)]))]}, S.Cap{[sp_some(sp_not([sp_r(34), sp_r(96)]))]}, S.Same{1n}])),
   sp_holds(sp_cat(sp_subprocess(), [sp_t("["), S.Cap{[sp_some(sp_not([sp_r(93)]))]}, sp_t("]")])),
   sp_holds([sp_1(sp_q()), S.Cap{[sp_some(sp_nq())]}, sp_1(sp_q())]),
   sp_starts(sp_cat([sp_any(sp_blank())], sp_cat(sp_one_of([[sp_t("async"), sp_some(sp_blank()), sp_t("def")], [sp_t("def")], [sp_t("class")]]), [sp_some(sp_blank())]))),
   sp_starts([sp_any(sp_blank()), sp_t("@")]),
   sp_line(sp_cat([sp_any(sp_blank())], sp_cat(sp_words(["if", "elif", "else", "for", "while", "with", "try", "except", "finally"]), [S.Bound{}, sp_any(sp_nolf()), sp_t(":"), sp_any(sp_space())]))),
   sp_ends([sp_t(":"), sp_any(sp_space())]),
   sp_line([sp_some(sp_in(List.append(&2, S.Rg, sp_white(), [sp_r(41), sp_r(44), sp_r(59), sp_r(93), sp_r(125)]))), sp_or_none([sp_t("#"), sp_any(sp_nolf())])]),
   sp_starts([sp_any(sp_blank()), sp_t("if"), sp_some(sp_blank()), sp_t("__name__"), sp_any(sp_blank()), sp_t("=="), sp_any(sp_blank()), sp_1(sp_q()), sp_t("__main__"), sp_1(sp_q()), sp_any(sp_blank()), sp_t(":")]),
   sp_starts(sp_cat([sp_any(sp_blank()), sp_await(), sp_1(sp_lead()), sp_any(sp_dotted()), sp_t(".")], sp_cat(sp_words(["write_text", "write_bytes", "mkdir", "unlink", "rename", "replace", "touch", "append", "extend", "update", "add", "remove", "discard", "close", "commit", "execute", "run"]), [sp_any(sp_blank()), sp_t("(")]))),
   sp_starts(sp_cat(sp_assign(), sp_cat(sp_words(["Path", "pathlib.Path", "json.loads", "json.dumps", "str", "int", "float", "list", "dict", "set", "tuple"]), [sp_any(sp_blank()), sp_t("(")]))),
   sp_starts(sp_cat(sp_assign(), [sp_1(sp_lead()), sp_any(sp_dotted()), sp_any(sp_blank()), sp_t("(")])),
   sp_holds([sp_any(sp_blank()), sp_or_none([sp_1(sp_lead()), sp_any(sp_wordc()), sp_any(sp_blank()), sp_t("="), sp_any(sp_blank())]), sp_await(), sp_t("bash"), sp_any(sp_blank()), sp_t("("), sp_any(sp_blank()), sp_or_none([sp_1(sp_in([sp_r(82), sp_r(114)]))]), S.Cap{sp_words(["\"\"\"", "'''", "\"", "'"])}]),
   sp_starts([S.Cap{[sp_any(sp_blank())]}, sp_t(";"), sp_any(sp_blank())]),
   sp_starts([S.Many{[sp_tabs(), sp_or_none([sp_cr()]), sp_lf()], 0n}, sp_tabs(), sp_t("%%bash"), S.Bound{}, sp_any(sp_not([sp_r(10), sp_r(13)])), sp_or_none([sp_or_none([sp_cr()]), sp_lf()])])]

law preview_shapes_redact_example:
  {[S.first([PS.blob()], "01234567890123456789012345678901234567890123456789012345678901234567890123456789"), S.first([PS.secret_quoted()], "api_token = \"abc123\" and")] == [Some{S.Found{0n, S.Fit{0n, 80n, []}}}, Some{S.Found{0n, S.Fit{0n, 20n, [Some{"api_token"}, Some{"\""}]}}}] : List<&2, Maybe<&2, S.Found>>}

law preview_shapes_chain_example:
  {(S.all(PS.chain_sep(), "echo start && git commit -m x && ls"), (S.first([PS.mutation()], "git commit -m x"), S.all(PS.shell_word(), "npm run test -- --watch"))) == ([S.Fit{10n, 14n, []}, S.Fit{29n, 33n, []}], (Some{S.Found{0n, S.Fit{0n, 10n, []}}}, [S.Fit{0n, 3n, [None{}, None{}, Some{"npm"}]}, S.Fit{4n, 7n, [None{}, None{}, Some{"run"}]}, S.Fit{8n, 12n, [None{}, None{}, Some{"test"}]}, S.Fit{13n, 15n, [None{}, None{}, Some{"--"}]}, S.Fit{16n, 23n, [None{}, None{}, Some{"--watch"}]}])) : List<&2, S.Fit> & (Maybe<&2, S.Found> & List<&2, S.Fit>)}

law preview_shapes_heredoc_example:
  {[S.first([PS.heredoc()], "python3 <<'EOF'"), S.first([PS.python_run()], "python3 <<'EOF'")] == [Some{S.Found{0n, S.Fit{8n, 15n, [Some{"EOF"}]}}}, Some{S.Found{0n, S.Fit{0n, 7n, []}}}] : List<&2, Maybe<&2, S.Found>>}

law preview_shapes_python_example:
  {[S.first([PS.path_assign(), PS.string_assign()], "p = Path('src/a.ts')"), S.first([PS.file_op()], "p.write_text('data')"), S.first([PS.bash_call()], "await bash(\"git status --porcelain\")")] == [Some{S.Found{0n, S.Fit{0n, 20n, [Some{"p"}, Some{"'"}, Some{"src/a.ts"}]}}}, Some{S.Found{0n, S.Fit{0n, 13n, [Some{"p"}, Some{"write_text"}]}}}, Some{S.Found{0n, S.Fit{0n, 12n, [Some{"\""}]}}}] : List<&2, Maybe<&2, S.Found>>}

law preview_shapes_cell_example:
  {[S.first([PS.bash_magic()], "%%bash\necho hi"), S.first([PS.bash_magic()], "\n\t\n  %%bash -l\nls"), S.first([PS.bash_magic()], "  %%bashish\n"), S.first([PS.bash_magic()], "x = '%%bash'")] == [Some{S.Found{0n, S.Fit{0n, 7n, []}}}, Some{S.Found{0n, S.Fit{0n, 15n, []}}}, None{}, None{}] : List<&2, Maybe<&2, S.Found>>}
