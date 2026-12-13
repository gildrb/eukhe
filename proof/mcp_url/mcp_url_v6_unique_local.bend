# eukhe: the proof of LAW mcp_url_v6_unique_local
#
# PROOF: split the low byte once for both high bytes. LV.m6.go carries
# each word's refusal through an arbitrary suffix after the first `:`.

import Base
import ../../bend/mcp_url.bend as Mu
import ../../laws/mcp_url.bend as McpUrl
import ./base/text.bend as LT
import ./mcp_url_v6_unique_local/prefixes.bend as Prefix

def mu6.fc(+j: Nat, +rest: String, both: Prefix.mu6.Both(j, rest)) -> Prefix.mu6.Refused(252n, j, rest):
  (fc, _) = both
  fc

def mu6.fd(+j: Nat, +rest: String, both: Prefix.mu6.Both(j, rest)) -> Prefix.mu6.Refused(253n, j, rest):
  (_, fd) = both
  fd

def McpUrl.mcp_url_v6_unique_local(i, j, rest, blk):
  match i:
    case 0n:
      mu6.fc(j, rest, Prefix.mu6.prefixes(j, rest, blk))
    case 1n:
      mu6.fd(j, rest, Prefix.mu6.prefixes(j, rest, blk))
    case 2n+p:
      LT.mt.lt_zero({Mu.refused(String.append(McpUrl.mu_hex2(Nat.add(252n, 2n+p)), String.append(McpUrl.mu_hex2(j), SCon{':', rest}))) == True{} : Bool}, p, LT.mt.and_l(Nat.is_lt(2n+p, 2n), Nat.is_le(j, 255n), blk))
