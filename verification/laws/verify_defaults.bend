import Base
import ../bend/verify_defaults.bend as D
import ../bend/ffi_verify_defaults.bend as F
import ../spec/verified/verify_defaults.bend as S

law defaults_review:
  for +assigned: Bool
  for +changed: Bool
  for trusted: Bool
  for discovered: Bool
  {S.review(D.defaults(assigned, changed, trusted, discovered)) == Bool.and(changed, Bool.not(assigned)) : Bool}

law defaults_commands:
  for +assigned: Bool
  for +changed: Bool
  for +trusted: Bool
  for +discovered: Bool
  {S.commands(D.defaults(assigned, changed, trusted, discovered)) == Bool.and(Bool.and(trusted, discovered), Bool.and(changed, Bool.not(assigned))) : Bool}

law defaults_entry_answers:
  for +assigned: Bool
  for +changed: Bool
  for +trusted: Bool
  for +discovered: Bool
  {F.ffi(S.request(assigned, changed, trusted, discovered)) == S.reply(D.defaults(assigned, changed, trusted, discovered)) : String}

law defaults_entry_exact:
  for +input: String
  for other: {F.ffi(input) != "E verify_defaults: malformed request" : String}
  exs assigned: Bool
  exs changed: Bool
  exs trusted: Bool
  exs discovered: Bool
  {input == S.request(assigned, changed, trusted, discovered) : String}
