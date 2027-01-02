import Base
import ../../laws/review.bend as Review
import ../../bend/ffi_review.bend as F
import ../../bend/wire.bend as W

def rejected(reply: String) -> Type:
  {reply == "E review: malformed request" : String}

def field(t: Bool, f: Bool, rest: String, -stage: W.Dec<Bool> -> String, -P: Bool -> Type,
  bad: rejected(stage(W.Bad{})), good: @b: Bool -> P(True{}) -> rejected(stage(W.Got{b, rest})),
  premise: P(t || f)) -> rejected(stage(W.get_bool.pick(t, f, rest))):
  match t f:
    case True{} _:
      good(True{}, premise)
    case False{} True{}:
      good(False{}, premise)
    case False{} False{}:
      bad

def contradiction(-G: Type, e: {True{} == False{} : Bool}) -> G:
  %e : Bool.pick(Type, _, Unit, G)
  Unit{}

def Review.review_wire_domain(input, malformed):
  match input:
    case SNil{}:
      {==}
    case SCon{Chr{+a}, SNil{}}:
      field(Char.is_eq(Chr{a}, 'T'), Char.is_eq(Chr{a}, 'F'), "", F.same_input,
        _ => Unit, {==}, same => p => {==}, Unit{})
    case SCon{Chr{+a}, SCon{Chr{+b}, SNil{}}}:
      field(Char.is_eq(Chr{a}, 'T'), Char.is_eq(Chr{a}, 'F'), SCon{Chr{b}, SNil{}}, F.same_input,
        valid => {(valid && Review.review.flag(Chr{b})) == False{} : Bool}, {==}, same => p =>
          field(Char.is_eq(Chr{b}, 'T'), Char.is_eq(Chr{b}, 'F'), "", F.settled(same), valid => {valid == False{} : Bool},
            {==}, ended => e => contradiction(rejected(F.settled(same, W.Got{ended, SNil{}})), e), p), malformed)
    case SCon{Chr{+a}, SCon{Chr{+b}, SCon{c, rest}}}:
      field(Char.is_eq(Chr{a}, 'T'), Char.is_eq(Chr{a}, 'F'), SCon{Chr{b}, SCon{c, rest}}, F.same_input,
        _ => Unit, {==}, same => p =>
          field(Char.is_eq(Chr{b}, 'T'), Char.is_eq(Chr{b}, 'F'), SCon{c, rest}, F.settled(same), _ => Unit,
            {==}, ended => e => {==}, p), Unit{})
