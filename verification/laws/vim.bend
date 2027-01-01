import Base
import ../bend/vim.bend as V
import ../bend/ffi_vim.bend as F
import ../bend/wire.bend as W

def delete_expected(state: V.State) -> V.State:
  match state:
    case V.NormalNone{}:
      V.NormalDelete{}
    case V.InsertNone{}:
      V.InsertNone{}
    case V.NormalDelete{}:
      V.NormalNone{}
    case V.NormalYank{}:
      V.NormalNone{}

def yank_expected(state: V.State) -> V.State:
  match state:
    case V.NormalNone{}:
      V.NormalYank{}
    case V.InsertNone{}:
      V.InsertNone{}
    case V.NormalDelete{}:
      V.NormalNone{}
    case V.NormalYank{}:
      V.NormalNone{}

def passive_expected(state: V.State) -> V.State:
  match state:
    case V.InsertNone{}:
      V.InsertNone{}
    case V.NormalNone{}:
      V.NormalNone{}
    case V.NormalDelete{}:
      V.NormalNone{}
    case V.NormalYank{}:
      V.NormalNone{}

def request(state: V.State, command: V.Command) -> String:
  W.put_nat(V.state_tag(state), W.put_nat(V.command_tag(command), ""))

law vim_escape_returns_normal:
  for +state: V.State
  {V.step(state, V.Escape{}) == V.NormalNone{} : V.State}

law vim_insert_command_enters_insert:
  for +state: V.State
  {V.step(state, V.InsertCommand{}) == V.InsertNone{} : V.State}

law vim_start_delete_only_normal:
  for +state: V.State
  {V.step(state, V.StartDelete{}) == delete_expected(state) : V.State}

law vim_start_yank_only_normal:
  for +state: V.State
  {V.step(state, V.StartYank{}) == yank_expected(state) : V.State}

law vim_motion_clears_operator:
  for +state: V.State
  {V.step(state, V.Motion{}) == passive_expected(state) : V.State}

law vim_other_clears_operator:
  for +state: V.State
  {V.step(state, V.Other{}) == passive_expected(state) : V.State}

law vim_wire_valid:
  for +state: V.State
  for +command: V.Command
  {F.ffi(request(state, command)) == F.rendered(V.step(state, command)) : String}

def vim_state_tag_ok(tag: Nat) -> Bool:
  match tag:
    case 0n:
      True{}
    case 1n:
      True{}
    case 2n:
      True{}
    case 3n:
      True{}
    case 4n+p:
      False{}

def vim_command_tag_ok(tag: Nat) -> Bool:
  match tag:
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
    case 6n+p:
      False{}

def vim_tail_ok(tag: Nat, command: Nat, tail: String) -> Bool:
  match tail:
    case SNil{}:
      Bool.and(vim_state_tag_ok(tag), vim_command_tag_ok(command))
    case SCon{_, _}:
      False{}

def vim_after_state(tag: Nat, d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{command, tail}:
      vim_tail_ok(tag, command, tail)
    case W.Bad{}:
      False{}

def vim_accepts_dec(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{tag, rest}:
      vim_after_state(tag, W.get_nat(rest))
    case W.Bad{}:
      False{}

def vim_accepts(s: String) -> Bool:
  vim_accepts_dec(W.get_nat(s))

def vim_bad_numeral_dec(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{_, _}:
      False{}
    case W.Bad{}:
      True{}

def vim_bad_numeral(s: String) -> Bool:
  vim_bad_numeral_dec(W.get_nat(s))

def vim_state_tag_invalid_dec(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{tag, rest}:
      Bool.not(vim_state_tag_ok(tag))
    case W.Bad{}:
      False{}

def vim_state_tag_invalid(s: String) -> Bool:
  vim_state_tag_invalid_dec(W.get_nat(s))

def vim_command_tag_invalid_dec(d: W.Dec<Nat>) -> Bool:
  match d:
    case W.Got{command, tail}:
      match tail:
        case SNil{}:
          Bool.not(vim_command_tag_ok(command))
        case SCon{_, _}:
          False{}
    case W.Bad{}:
      False{}

def vim_command_tag_invalid(s: String) -> Bool:
  vim_command_tag_invalid_dec(W.get_nat(s))

law vim_wire_malformed_exact:
  for +s: String
  for no: {vim_accepts(s) == False{} : Bool}
  {F.ffi(s) == "E vim: malformed request" : String}

law vim_wire_bad_state_numeral:
  for +s: String
  for bad: {vim_bad_numeral(s) == True{} : Bool}
  {F.ffi(s) == "E vim: malformed request" : String}

law vim_wire_invalid_state_tag:
  for +s: String
  for bad: {vim_state_tag_invalid(s) == True{} : Bool}
  {F.ffi(s) == "E vim: malformed request" : String}

law vim_wire_bad_command_numeral:
  for +state: V.State
  for +rest: String
  for bad: {vim_bad_numeral(rest) == True{} : Bool}
  {F.ffi(W.put_nat(V.state_tag(state), rest)) == "E vim: malformed request" : String}

law vim_wire_invalid_command_tag:
  for +state: V.State
  for +rest: String
  for bad: {vim_command_tag_invalid(rest) == True{} : Bool}
  {F.ffi(W.put_nat(V.state_tag(state), rest)) == "E vim: malformed request" : String}

law vim_wire_trailing_refused:
  for +state: V.State
  for +command: V.Command
  for +c: Char
  for +tail: String
  {F.ffi(W.put_nat(V.state_tag(state), W.put_nat(V.command_tag(command), SCon{c, tail}))) == "E vim: malformed request" : String}

law vim_wire_missing_command_refused:
  for +state: V.State
  {F.ffi(W.put_nat(V.state_tag(state), "")) == "E vim: malformed request" : String}
