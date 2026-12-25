import Base
import ../bend/shape.bend as S
import ../bend/autolink_shapes.bend as AL

def sp_r(+x: U32) -> S.Rg:
  S.Rg{x, x}

def sp_white() -> List<&2, S.Rg>:
  [S.Rg{9, 13}, sp_r(32), sp_r(133), sp_r(160), sp_r(5760), S.Rg{8192, 8202}, S.Rg{8232, 8233}, sp_r(8239), sp_r(8287), sp_r(12288)]

def sp_in(rs: List<&2, S.Rg>) -> S.Cls:
  S.Cls{S.Codes{rs}, False{}, False{}}

def sp_not(rs: List<&2, S.Rg>) -> S.Cls:
  S.Cls{S.Codes{rs}, True{}, False{}}

def sp_1(c: S.Cls) -> S.Piece:
  S.Run{c, 1n, Some{1n}}

def sp_some(c: S.Cls) -> S.Piece:
  S.Run{c, 1n, None{}}

def sp_any(c: S.Cls) -> S.Piece:
  S.Run{c, 0n, None{}}

def sp_alnum() -> S.Cls:
  sp_in([S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}])

def sp_label() -> S.Cls:
  sp_in([sp_r(45), S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}])

def sp_label_() -> S.Cls:
  sp_in([sp_r(45), S.Rg{48, 57}, S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}])

def sp_no_dash() -> S.Piece:
  S.Ahead{[sp_1(sp_in([sp_r(45), sp_r(95)]))], True{}}

def sp_tail() -> S.Piece:
  S.Opt{[S.Run{sp_label(), 0n, Some{61n}}, sp_1(sp_alnum())]}

def sp_plain() -> S.Cls:
  sp_not([sp_r(33), sp_r(34), sp_r(38), sp_r(39), sp_r(40), sp_r(41), sp_r(42), sp_r(44), sp_r(46), sp_r(58), sp_r(59), sp_r(63), sp_r(95), sp_r(126)])

def sp_punct() -> S.Cls:
  sp_in([sp_r(33), sp_r(34), sp_r(39), sp_r(41), sp_r(42), sp_r(44), sp_r(46), sp_r(58), sp_r(59), sp_r(63), sp_r(95), sp_r(126)])

def sp_table() -> List<&2, S.Shape>:
  [S.Shape{S.AtStart{}, [S.Lit{"<"}, S.Cap{[S.Alt{[sp_1(sp_in([S.Rg{65, 90}, S.Rg{97, 122}])), S.Run{sp_in([sp_r(43), S.Rg{45, 46}, S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}]), 1n, Some{31n}}, S.Lit{":"}, sp_any(sp_not(List.append(&2, S.Rg, sp_white(), [S.Rg{0, 32}, sp_r(60), sp_r(62)])))], [sp_some(sp_in([sp_r(33), S.Rg{35, 39}, S.Rg{42, 43}, S.Rg{45, 57}, sp_r(61), sp_r(63), S.Rg{65, 90}, S.Rg{94, 126}])), S.Cap{[S.Lit{"@"}]}, sp_1(sp_alnum()), sp_tail(), S.Many{[S.Lit{"."}, sp_1(sp_alnum()), sp_tail()], 1n}, sp_no_dash()]}]}, S.Lit{">"}], False{}},
   S.Shape{S.AtStart{}, [S.Alt{[S.Cap{[S.Alt{[S.Alt{[S.Fold{"http"}, S.Opt{[S.Fold{"s"}]}], [S.Fold{"ftp"}]}, S.Lit{"://"}], [S.Lit{"www."}]}]}, sp_1(sp_label()), sp_any(sp_not(List.append(&2, S.Rg, sp_white(), [sp_r(60)])))], [sp_some(sp_in([sp_r(43), S.Rg{45, 46}, S.Rg{48, 57}, S.Rg{65, 90}, sp_r(95), S.Rg{97, 122}])), S.Cap{[S.Lit{"@"}]}, sp_some(sp_label_()), S.Many{[S.Lit{"."}, sp_any(sp_label_()), sp_1(sp_alnum())], 1n}, sp_no_dash()]}], False{}},
   S.Shape{S.Anywhere{}, [S.Many{[S.Alt{[sp_some(sp_plain()), S.Ahead{[sp_1(sp_plain())], True{}}], [S.Alt{[S.Lit{"("}, sp_any(sp_not([sp_r(41)])), S.Lit{")"}], [S.Alt{[S.Lit{"&"}, S.Ahead{[sp_some(sp_alnum()), S.Lit{";"}, S.End{}], True{}}], [S.Alt{[sp_some(sp_punct()), S.Ahead{[sp_1(sp_punct())], True{}}, S.Ahead{[S.End{}], True{}}], [sp_some(sp_punct()), S.Ahead{[sp_1(sp_punct()), S.End{}], False{}}]}]}]}]}], 1n}], False{}}]

law autolink_shapes_link_example:
  {[S.first([AL.angle()], "<https://angle.dev/a> y"), S.first([AL.angle()], "<foo.bar@example.org>"), S.first([AL.bare()], "https://x.dev/pull/182. now"), S.first([AL.bare()], "foo.bar+baz@example.com ok"), S.first([AL.bare()], "www.example.com/path")] == [Some{S.Found{0n, S.Fit{0n, 21n, [Some{"https://angle.dev/a"}, None{}]}}}, Some{S.Found{0n, S.Fit{0n, 21n, [Some{"foo.bar@example.org"}, Some{"@"}]}}}, Some{S.Found{0n, S.Fit{0n, 23n, [Some{"https://"}, None{}]}}}, Some{S.Found{0n, S.Fit{0n, 23n, [None{}, Some{"@"}]}}}, Some{S.Found{0n, S.Fit{0n, 20n, [Some{"www."}, None{}]}}}] : List<&2, Maybe<&2, S.Found>>}

law autolink_shapes_backpedal_example:
  {[S.first([AL.backpedal()], "https://x.dev/pull/182."), S.first([AL.backpedal()], "https://x.dev/a(b))"), S.first([AL.backpedal()], "https://x.dev/page,")] == [Some{S.Found{0n, S.Fit{0n, 22n, []}}}, Some{S.Found{0n, S.Fit{0n, 18n, []}}}, Some{S.Found{0n, S.Fit{0n, 18n, []}}}] : List<&2, Maybe<&2, S.Found>>}

law autolink_shapes_fixture_example:
  {[S.first([AL.angle()], "<https://x.test/a> <me@example.com> www.example.com https://example.com/a_(b)."), S.first([AL.angle()], "<me@example.com> www.example.com https://example.com/a_(b)."), S.first([AL.bare()], "www.example.com https://example.com/a_(b)."), S.first([AL.bare()], "https://example.com/a_(b)."), S.first([AL.backpedal()], "https://example.com/a_(b).")] == [Some{S.Found{0n, S.Fit{0n, 18n, [Some{"https://x.test/a"}, None{}]}}}, Some{S.Found{0n, S.Fit{0n, 16n, [Some{"me@example.com"}, Some{"@"}]}}}, Some{S.Found{0n, S.Fit{0n, 15n, [Some{"www."}, None{}]}}}, Some{S.Found{0n, S.Fit{0n, 26n, [Some{"https://"}, None{}]}}}, Some{S.Found{0n, S.Fit{0n, 25n, []}}}] : List<&2, Maybe<&2, S.Found>>}
