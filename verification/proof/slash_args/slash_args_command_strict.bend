import Base
import ../../bend/slash_args.bend as Sa
import ../../laws/slash_args/model.bend as SlashArgs
import ../base/staging.bend as LStg

def strict.pick(on: Bool, dash: Bool, marker: Bool, empty: Bool, +ws: List<&2, String>, +s: String, e: {Bool.or(Bool.not(on), Bool.and(dash, Bool.or(Bool.not(marker), empty))) == True{} : Bool}) -> {Sa.command.pick(on, dash, Bool.and(marker, Bool.not(empty)), ws, s) == Sa.auto.words(ws, s) : Sa.Auto}:
  match on dash marker empty:
    case False{} _ _ _:
      {==}
    case True{} False{} _ _:
      LStg.stg.absurdF({Sa.ATask{Sa.command.tail(s)} == Sa.auto.words(ws, s) : Sa.Auto}, e)
    case True{} True{} False{} _:
      {==}
    case True{} True{} True{} True{}:
      {==}
    case True{} True{} True{} False{}:
      LStg.stg.absurdF({Sa.ATask{Sa.command.tail(Sa.command.tail(s))} == Sa.auto.words(ws, s) : Sa.Auto}, e)

def strict.words(ws: List<&2, String>, +s: String, e: {SlashArgs.sa_command_strict(ws) == True{} : Bool}) -> {Sa.command.words(ws, s) == Sa.auto.words(ws, s) : Sa.Auto}:
  match ws:
    case Nil{}:
      {==}
    case w <> Nil{}:
      {==}
    case +w <> +x <> +t:
      strict.pick(SlashArgs.sa_on(String.to_lower(w)), String.starts_with(x, "-"), String.eq(x, "--"), List.is_empty(&2, String, t), w <> x <> t, s, e)

def SlashArgs.slash_args_command_strict(s, strict):
  strict.words(Sa.words(s), s, strict)
