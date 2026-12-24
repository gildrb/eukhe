import Base
import ../bend/shape.bend as S
import ../bend/arg_token_shapes.bend as AT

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

def sp_escape() -> List<&2, S.Piece>:
  [sp_1(sp_in([sp_r(92)])), sp_1(sp_not(List.append(&2, S.Rg, sp_white(), [sp_r(27)])))]

def sp_quoted() -> List<&2, S.Piece>:
  [S.Lit{"@\""}, S.Run{sp_not([sp_r(10), sp_r(34)]), 0n, None{}}, S.Lit{"\""}]

def sp_path() -> List<&2, S.Piece>:
  [S.Lit{"@"}, S.Many{[S.Alt{sp_escape(), [S.Ahead{sp_escape(), True{}}, sp_1(sp_not(List.append(&2, S.Rg, sp_white(), [sp_r(27), sp_r(124)])))]}], 1n}]

def sp_flag() -> List<&2, S.Piece>:
  [S.Lit{"--"}, sp_1(sp_in([S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}])), S.Run{sp_in([sp_r(45), S.Rg{48, 57}, S.Rg{65, 90}, S.Rg{97, 122}]), 0n, None{}}]

def sp_separator() -> List<&2, S.Piece>:
  [S.Lit{"--"}, S.Ahead{[S.Alt{[sp_1(S.Cls{S.Space{}, False{}, False{}})], [S.End{}]}], False{}}]

def sp_table() -> List<&2, S.Shape>:
  [S.Shape{S.Anywhere{}, [S.Alt{sp_quoted(), [S.Alt{sp_path(), sp_flag()}]}], False{}},
   S.Shape{S.Anywhere{}, [S.Alt{sp_quoted(), [S.Alt{sp_path(), [S.Alt{sp_flag(), sp_separator()}]}]}], False{}}]

law arg_token_shapes_example:
  {[S.all(AT.plain(), "fix @Cargo.toml --quiet now"), S.all(AT.plain(), "x -- y"), S.all(AT.with_separator(), "x -- y"), S.all(AT.plain(), "a @\"my file\" b"), S.all(AT.plain(), "a @\"open b"), S.all(AT.plain(), "a @pa\\th b"), S.all(AT.plain(), "a @b"), S.all(AT.plain(), "@a --b")] == [[S.Fit{4n, 15n, []}, S.Fit{16n, 23n, []}], [], [S.Fit{2n, 4n, []}], [S.Fit{2n, 12n, []}], [S.Fit{2n, 8n, []}], [S.Fit{2n, 8n, []}], [S.Fit{2n, 4n, []}], [S.Fit{0n, 2n, []}, S.Fit{3n, 6n, []}]] : List<&2, List<&2, S.Fit>>}
