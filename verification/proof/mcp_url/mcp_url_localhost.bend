import Base
import ../../bend/mcp_url.bend as Mu
import ../../laws/mcp_url.bend as McpUrl
import ./base/text.bend as LT

def ml.at(g: Bool, +s: String) -> {Mu.refused.at(Bool.or(g, True{}), s) == True{} : Bool}:
  match g:
    case True{}:
      {==}
    case False{}:
      {==}

def ml.offset(s: String, n: Nat) -> {1n+Nat.sub(String.ends_with.len(String.append(s, ".localhost"), n), String.ends_with.len(".localhost", 0n)) == Nat.sub(String.ends_with.len(String.append(s, ".localhost"), 1n+n), String.ends_with.len(".localhost", 0n)) : Nat}:
  match s:
    case SNil{}:
      match n:
        case 0n:
          {==}
        case 1n+p:
          {==}
    case SCon{c, t}:
      ml.offset(t, 1n+n)

def ml.suffix(s: String) -> {String.ends_with(String.append(s, ".localhost"), ".localhost") == True{} : Bool}:
  match s:
    case SNil{}:
      {==}
    case SCon{c, +t}:
      %ml.offset(t, 0n) : {String.eq(String.drop(SCon{c, String.append(t, ".localhost")}, _), ".localhost") == True{} : Bool}
      ml.suffix(t)

def McpUrl.mcp_url_localhost(x):
  +L = {".localhost" : String}
  +D = Mu.drop_open(x)
  +Z = String.to_lower(D)
  +S = String.append(Z, L)
  +EB = Equal.trans(String, Mu.bare(String.append(x, L)), String.to_lower(Mu.drop_close(String.append(D, L))), S, Equal.cong(String, String, z => String.to_lower(Mu.drop_close(z)), Mu.drop_open(String.append(x, L)), String.append(D, L), LT.mt.do_app(x, '.', "localhost", {==})), Equal.trans(String, String.to_lower(Mu.drop_close(String.append(D, L))), String.to_lower(String.append(D, L)), S, Equal.cong(String, String, z => String.to_lower(z), Mu.drop_close(String.append(D, L)), String.append(D, L), LT.mt.dca(D, L, {==})), LT.mt.tl_app(D, L)))
  %Equal.sym(String, Mu.bare(String.append(x, L)), S, EB) : {Mu.refused.at(Bool.or(String.eq(_, "localhost"), String.ends_with(_, ".localhost")), _) == True{} : Bool}
  %Equal.sym(Bool, String.ends_with(S, L), True{}, ml.suffix(Z)) : {Mu.refused.at(Bool.or(String.eq(S, "localhost"), _), S) == True{} : Bool}
  ml.at(String.eq(S, "localhost"), S)
