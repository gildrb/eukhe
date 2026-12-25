import Base
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def wire_value(ds: List<&2, Nat>) -> Nat:
  match ds:
    case Nil{}:
      0n
    case Con{d, t}:
      Nat.add(d, Nat.mul(10n, wire_value(t)))

def wire_numeral.high(u: List<&2, Nat>, +e: Nat) -> Bool:
  match u:
    case Nil{}:
      Bool.and(Nat.is_lt(0n, e), Nat.is_lt(e, 10n))
    case Con{f, v}:
      Bool.and(Nat.is_lt(e, 10n), wire_numeral.high(v, f))

def wire_numeral.from(d: Nat, t: List<&2, Nat>) -> Bool:
  match t:
    case Nil{}:
      Nat.is_lt(d, 10n)
    case Con{e, u}:
      Bool.and(Nat.is_lt(d, 10n), wire_numeral.high(u, e))

def wire_numeral(ds: List<&2, Nat>) -> Bool:
  match ds:
    case Nil{}:
      False{}
    case Con{d, t}:
      wire_numeral.from(d, t)

def wire_numeral_chars(ds: List<&2, Nat>, acc: String) -> String:
  match ds:
    case Nil{}:
      acc
    case Con{d, t}:
      wire_numeral_chars(t, SCon{LawsBase.wire_dec_char(d), acc})

law wire_nat_round_trip:
  for +n: Nat
  for rest: String
  for h: {LawsBase.wire_fits(n) == True{} : Bool}
  {Wr.get_nat(Wr.put_nat(n, rest)) == Wr.Got{n, rest} : Wr.Dec<Nat>}

law wire_nat_exact:
  for +s: String
  for +n: Nat
  for +rest: String
  for h: {Wr.get_nat(s) == Wr.Got{n, rest} : Wr.Dec<Nat>}
  {s == Wr.put_nat(n, rest) : String}

law wire_nat_decoded_fits:
  for +s: String
  for +n: Nat
  for +rest: String
  for h: {Wr.get_nat(s) == Wr.Got{n, rest} : Wr.Dec<Nat>}
  {LawsBase.wire_fits(n) == True{} : Bool}

law wire_nat_too_long:
  for +n: Nat
  for rest: String
  for h: {LawsBase.wire_fits(n) == False{} : Bool}
  {Wr.get_nat(Wr.put_nat(n, rest)) == Wr.Bad{} : Wr.Dec<Nat>}

law wire_too_long_exists:
  exs n: Nat
  {LawsBase.wire_fits(n) == False{} : Bool}

law wire_nat_not_err:
  for n: Nat
  for rest: String
  {LawsBase.wire_opens_err(Wr.put_nat(n, rest)) == False{} : Bool}

law wire_nat_example:
  {Wr.put_nat(42n, "x") == "42,x" : String}

law wire_nat_spells_digits:
  for +n: Nat
  for rest: String
  exs ds: List<&2, Nat>
  {(wire_numeral(ds), (wire_value(ds), Wr.put_nat(n, rest))) == (True{}, (n, wire_numeral_chars(ds, SCon{',', rest}))) : Bool & (Nat & String)}

law wire_nat_zero_example:
  {Wr.put_nat(0n, "") == "0," : String}

law wire_nat_leading_zero_example:
  {Wr.get_nat("01,") == Wr.Bad{} : Wr.Dec<Nat>}

law wire_nat_unterminated_example:
  {Wr.get_nat("12") == Wr.Bad{} : Wr.Dec<Nat>}

law wire_fits_digits:
  for +ds: List<&2, Nat>
  for h: {wire_numeral(ds) == True{} : Bool}
  {LawsBase.wire_fits(wire_value(ds)) == Nat.is_le(List.length(&2, Nat, ds), 14n) : Bool}

law wire_nat_overlong:
  for +ds: List<&2, Nat>
  for rest: String
  for h: {LawsBase.wire_overlong(ds) == True{} : Bool}
  {Wr.get_nat(LawsBase.wire_digit_chars(ds, rest)) == Wr.Bad{} : Wr.Dec<Nat>}

law wire_nat_overlong_example:
  {(LawsBase.wire_overlong([1n, 2n, 3n, 4n, 5n, 6n, 7n, 8n, 9n, 0n, 1n, 2n, 3n, 4n, 5n]), Wr.get_nat("123456789012345,")) == (True{}, Wr.Bad{}) : Bool & Wr.Dec<Nat>}

law wire_u32_overlong:
  for +ds: List<&2, Nat>
  for rest: String
  for h: {LawsBase.wire_overlong(ds) == True{} : Bool}
  {Wr.get_u32(LawsBase.wire_digit_chars(ds, rest)) == Wr.Bad{} : Wr.Dec<U32>}

law wire_u32_round_trip:
  for +x: U32
  for rest: String
  {Wr.get_u32(Wr.put_u32(x, rest)) == Wr.Got{x, rest} : Wr.Dec<U32>}

law wire_u32_exact:
  for +s: String
  for +x: U32
  for +rest: String
  for h: {Wr.get_u32(s) == Wr.Got{x, rest} : Wr.Dec<U32>}
  {s == Wr.put_u32(x, rest) : String}

law wire_u32_example:
  {Wr.put_u32(7, "") == "7," : String}

law wire_u32_reads_decimal:
  for +x: U32
  for rest: String
  {Wr.get_u32(LawsBase.wire_dec(U32.to_nat(x), rest)) == Wr.Got{x, rest} : Wr.Dec<U32>}

law wire_bool_round_trip:
  for b: Bool
  for rest: String
  {Wr.get_bool(Wr.put_bool(b, rest)) == Wr.Got{b, rest} : Wr.Dec<Bool>}

law wire_bool_exact:
  for +s: String
  for +b: Bool
  for +rest: String
  for h: {Wr.get_bool(s) == Wr.Got{b, rest} : Wr.Dec<Bool>}
  {s == Wr.put_bool(b, rest) : String}

law wire_bool_not_err:
  for b: Bool
  for rest: String
  {LawsBase.wire_opens_err(Wr.put_bool(b, rest)) == False{} : Bool}

law wire_bool_example:
  {Wr.put_bool(True{}, "F") == "TF" : String}

law wire_bool_false_example:
  {Wr.put_bool(False{}, "") == "F" : String}

law wire_str_round_trip:
  for +a: String
  for rest: String
  for h: {LawsBase.wire_fits(String.length(a)) == True{} : Bool}
  {Wr.get_str(Wr.put_str(a, rest)) == Wr.Got{a, rest} : Wr.Dec<String>}

law wire_str_exact:
  for +s: String
  for +a: String
  for +rest: String
  for h: {Wr.get_str(s) == Wr.Got{a, rest} : Wr.Dec<String>}
  {s == Wr.put_str(a, rest) : String}

law wire_str_example:
  {Wr.put_str("hé", "!") == "2,hé!" : String}

law wire_str_decimal:
  for +a: String
  for rest: String
  {Wr.put_str(a, rest) == LawsBase.wire_dec_str(a, rest) : String}

law wire_str_reads_decimal:
  for +a: String
  for rest: String
  for h: {LawsBase.wire_fits(String.length(a)) == True{} : Bool}
  {Wr.get_str(LawsBase.wire_dec_str(a, rest)) == Wr.Got{a, rest} : Wr.Dec<String>}

law wire_list_round_trip:
  for +xs: List<&2, Nat>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs)) == True{} : Bool}
  {Wr.get_list(~Nat, ~Wr.get_nat, Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)) == Wr.Got{xs, rest} : Wr.Dec<List<&2, Nat>>}

law wire_list_exact:
  for +s: String
  for +xs: List<&2, Nat>
  for +rest: String
  for h: {Wr.get_list(~Nat, ~Wr.get_nat, s) == Wr.Got{xs, rest} : Wr.Dec<List<&2, Nat>>}
  {s == Wr.put_list(~Nat, ~Wr.put_nat, xs, rest) : String}

law wire_list_example:
  {Wr.put_list(~Nat, ~Wr.put_nat, [1n, 22n], "") == "2,1,22," : String}

law wire_nats_decimal:
  for +xs: List<&2, Nat>
  for rest: String
  {Wr.put_list(~Nat, ~Wr.put_nat, xs, rest) == LawsBase.wire_dec_nats(xs, rest) : String}

law wire_nats_reads_decimal:
  for +xs: List<&2, Nat>
  for rest: String
  for h: {Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs)) == True{} : Bool}
  {Wr.get_list(~Nat, ~Wr.get_nat, LawsBase.wire_dec_nats(xs, rest)) == Wr.Got{xs, rest} : Wr.Dec<List<&2, Nat>>}

law wire_err_example:
  {Wr.err("bad input") == "E bad input" : String}

law wire_err_never_value:
  for +text: String
  {(Wr.get_nat(Wr.err(text)), (Wr.get_bool(Wr.err(text)), Wr.get_str(Wr.err(text)))) == (Wr.Bad{}, (Wr.Bad{}, Wr.Bad{})) : Wr.Dec<Nat> & (Wr.Dec<Bool> & Wr.Dec<String>)}

law wire_end_exact:
  for +c: Char
  for +more: String
  {(Wr.end(""), Wr.end(SCon{c, more})) == (True{}, False{}) : Bool & Bool}

law wire_end_example:
  {(Wr.end(""), (Wr.end("\nrm -rf /"), (Wr.end(" "), (Wr.end("0"), Wr.end(","))))) == (True{}, (False{}, (False{}, (False{}, False{})))) : Bool & (Bool & (Bool & (Bool & Bool)))}

law wire_strs_spells:
  for +xs: List<&2, String>
  for rest: String
  {Wr.put_list(~String, ~Wr.put_str, xs, rest) == LawsBase.wire_spell_strs(xs, rest) : String}

law wire_nats_spells:
  for +xs: List<&2, Nat>
  for rest: String
  {Wr.put_list(~Nat, ~Wr.put_nat, xs, rest) == LawsBase.wire_spell_nats(xs, rest) : String}

law wire_strs_round_trip:
  for +xs: List<&2, String>
  for rest: String
  for h: {LawsBase.wire_strs_fit(xs) == True{} : Bool}
  {Wr.get_list(~String, ~Wr.get_str, LawsBase.wire_spell_strs(xs, rest)) == Wr.Got{xs, rest} : Wr.Dec<List<&2, String>>}

law wire_strs_exact:
  for +s: String
  for +xs: List<&2, String>
  for +rest: String
  for h: {Wr.get_list(~String, ~Wr.get_str, s) == Wr.Got{xs, rest} : Wr.Dec<List<&2, String>>}
  {s == LawsBase.wire_spell_strs(xs, rest) : String}

law wire_str_decoded_fits:
  for +s: String
  for +a: String
  for +rest: String
  for h: {Wr.get_str(s) == Wr.Got{a, rest} : Wr.Dec<String>}
  {LawsBase.wire_fits(String.length(a)) == True{} : Bool}

law wire_strs_decoded_fit:
  for +s: String
  for +xs: List<&2, String>
  for +rest: String
  for h: {Wr.get_list(~String, ~Wr.get_str, s) == Wr.Got{xs, rest} : Wr.Dec<List<&2, String>>}
  {LawsBase.wire_strs_fit(xs) == True{} : Bool}

law wire_strs_example:
  {Wr.put_list(~String, ~Wr.put_str, ["ab", "c"], "") == "2,2,ab1,c" : String}

law wire_strs_decimal:
  for +xs: List<&2, String>
  for rest: String
  {Wr.put_list(~String, ~Wr.put_str, xs, rest) == LawsBase.wire_dec_strs(xs, rest) : String}

law wire_strs_reads_decimal:
  for +xs: List<&2, String>
  for rest: String
  for h: {LawsBase.wire_strs_fit(xs) == True{} : Bool}
  {Wr.get_list(~String, ~Wr.get_str, LawsBase.wire_dec_strs(xs, rest)) == Wr.Got{xs, rest} : Wr.Dec<List<&2, String>>}

law wire_list_reads_items:
  for ~A: Data
  for ~get: String -> Wr.Dec<A>
  for +s: String
  {Wr.get_list(~A, ~get, s) == LawsBase.wire_read_list(~A, ~get, s) : Wr.Dec<List<&2, A>>}

law wire_list_spells_items:
  for ~A: Data
  for ~put: A -> String -> String
  for +xs: List<&2, A>
  for rest: String
  {Wr.put_list(~A, ~put, xs, rest) == LawsBase.wire_dec(List.length(&2, A, xs), LawsBase.wire_put_items(~A, ~put, xs, rest)) : String}

law wire_list_short_example:
  {Wr.get_list(~List<&2, String>, ~(s => Wr.get_list(~String, ~Wr.get_str, s)), "2,1,1,a") == Wr.Bad{} : Wr.Dec<List<&2, List<&2, String>>>}

law wire_err_example_orig:
  for text: String
  {Wr.err(text) == SCon{'E', SCon{' ', text}} : String}
