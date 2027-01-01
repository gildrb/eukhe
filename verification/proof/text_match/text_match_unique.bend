import Base
import ../../laws/text_match.bend as L
import ../../bend/ffi_text_match.bend as F
import ../../bend/text_match.bend as T
import ../../bend/wire.bend as W

def unique(+exact: T.Count, +alternate: T.Count) ->
  L.text_match.unique(exact, alternate, F.answer(T.choose(exact, alternate))):
  match exact alternate:
    case T.Single{} _:
      (Inr{Inl{({==}, {==})}}, (Inr{{==}}, Inl{Inl{{==}}}))
    case T.Multiple{} _:
      (Inl{{==}}, (Inl{Inr{{==}}}, Inl{Inr{{==}}}))
    case T.Absent{} T.Single{}:
      (Inr{Inr{({==}, ({==}, {==}))}}, (Inl{Inl{{==}}}, Inr{Inr{{==}}}))
    case T.Absent{} T.Absent{}:
      (Inl{{==}}, (Inl{Inl{{==}}}, Inr{Inl{Inl{{==}}}}))
    case T.Absent{} T.Multiple{}:
      (Inl{{==}}, (Inl{Inl{{==}}}, Inr{Inl{Inr{{==}}}}))

def decoded(+n: T.Count, +rest: String) -> {W.Got{n, rest} == F.read_count(SCon{L.text_match.tag(n), rest}) : W.Dec<T.Count>}:
  match n:
    case T.Absent{}:
      {==}
    case T.Single{}:
      {==}
    case T.Multiple{}:
      {==}

def L.text_match_unique(exact, alternate):
  %decoded(exact, SCon{L.text_match.tag(alternate), ""}) : L.text_match.unique(exact, alternate, F.exact(_))
  %decoded(alternate, "") : L.text_match.unique(exact, alternate, F.alternate(exact, _))
  unique(exact, alternate)
