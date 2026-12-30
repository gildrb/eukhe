import Base
import ../bend/ffi_echo.bend as FEc

def ec_feed(evs: List<&2, String>, r: FEc.St & String) -> List<&2, String>:
  match evs:
    case Nil{}:
      (st, out) = r
      [out]
    case e <> t:
      (st, out) = r
      out <> ec_feed(t, FEc.step(st, e))

def ec_if_event(m: Maybe<&2, String>, r: String) -> Maybe<&2, String>:
  match m:
    case None{}:
      None{}
    case Some{e}:
      Some{r}

def ec_before(evs: List<&2, String>, i: Nat) -> String:
  match i:
    case 0n:
      ""
    case 1n+j:
      Maybe.default(&2, String, List.get(&2, String, evs, j), "")

law echo_stepper_counts:
  for +input: String
  for +k: U32
  for read: {U32.read(input) == Some{k} : Maybe<&2, U32>}
  for +evs: List<&2, String>
  for +i: Nat
  {List.get(&2, String, ec_feed(evs, FEc.open(input)), 0n) == Some{U32.show(k)} : Maybe<&2, String>} &
  {List.get(&2, String, ec_feed(evs, FEc.open(input)), 1n+i) == ec_if_event(List.get(&2, String, evs, i), String.append(Nat.show(Nat.add(U32.to_nat(k), 1n+i)), SCon{' ', ec_before(evs, i)})) : Maybe<&2, String>}

law echo_stepper_refused:
  for +input: String
  for no: {U32.read(input) == None{} : Maybe<&2, U32>}
  for +evs: List<&2, String>
  for +i: Nat
  {List.get(&2, String, ec_feed(evs, FEc.open(input)), 0n) == Some{"E echo: open wants a decimal U32"} : Maybe<&2, String>} &
  {List.get(&2, String, ec_feed(evs, FEc.open(input)), 1n+i) == ec_if_event(List.get(&2, String, evs, i), "E echo: the open was refused") : Maybe<&2, String>}

law echo_example:
  {ec_feed(["é", "😀"], FEc.open("5")) == ["5", "6 ", "7 é"] : List<&2, String>} &
  {ec_feed(["x"], FEc.open("five")) == ["E echo: open wants a decimal U32", "E echo: the open was refused"] : List<&2, String>}
