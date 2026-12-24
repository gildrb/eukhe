import Base
import ../../bend/compactor.bend as C
import ../../bend/ffi_compactor.bend as FC
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/compactor.bend as Compactor
import ../base/logic/bool.bend as LLogicBool
import ../base/wire.bend as LWire
import ./base.bend as LA

def cst.mb(b: Maybe<&2, List<&2, C.W>>, bl: Nat) -> Maybe<&2, Nat>:
  match b:
    case None{}:
      None{}
    case Some{t}:
      Some{bl}

def cst.rep(r: C.Reply) -> FC.Rep:
  match r:
    case C.Erred{}:
      FC.RErr{}
    case C.Says{ws}:
      FC.RSays{Compactor.bytes(ws)}

def cst.says_none(fit: Bool, p: Nat, +m: Nat, +node: Nat, -bl: Nat, -i: List<&2, C.W>, -ws: List<&2, C.W>, +len: Nat) -> {FC.put_next(C.line.says(fit, C.shorter(len, None{}, 0n), p, m, node, None{}, Nil{}, Nil{}, len)) == Compactor.spell_next(C.line.says(fit, C.shorter(len, None{}, bl), p, m, node, None{}, i, ws, len)) : String}:
  match fit:
    case True{}:
      {==}
    case False{}:
      match p:
        case 0n:
          {==}
        case 1n+q:
          {==}

def cst.says_some(fit: Bool, less: Bool, p: Nat, +m: Nat, +node: Nat, -bt: List<&2, C.W>, -i: List<&2, C.W>, -ws: List<&2, C.W>, +len: Nat) -> {FC.put_next(C.line.says(fit, less, p, m, node, Some{Nil{}}, Nil{}, Nil{}, len)) == Compactor.spell_next(C.line.says(fit, less, p, m, node, Some{bt}, i, ws, len)) : String}:
  match fit less:
    case True{} True{}:
      {==}
    case True{} False{}:
      {==}
    case False{} False{}:
      {==}
    case False{} True{}:
      match p:
        case 0n:
          {==}
        case 1n+q:
          {==}

def cst.text2(p: Nat, +m: Nat, +node: Nat, b: Maybe<&2, List<&2, C.W>>, +bl: Nat, -i: List<&2, C.W>, w: C.W, +t: List<&2, C.W>) -> {FC.put_next(FC.reply(1n+p, m, node, cst.mb(b, bl), cst.rep(C.Says{w <> t}))) == Compactor.spell_next(C.line.says(Nat.is_le(Compactor.bytes(w <> t), node), C.shorter(Compactor.bytes(w <> t), b, bl), p, m, node, b, i, w <> t, Compactor.bytes(w <> t))) : String}:
  match b:
    case None{}:
      match w:
        case C.W1{}:
          cst.says_none(Nat.is_le(Compactor.bytes(C.W1{} <> t), node), p, m, node, bl, i, C.W1{} <> t, Compactor.bytes(C.W1{} <> t))
        case C.W2{}:
          cst.says_none(Nat.is_le(Compactor.bytes(C.W2{} <> t), node), p, m, node, bl, i, C.W2{} <> t, Compactor.bytes(C.W2{} <> t))
        case C.W3{}:
          cst.says_none(Nat.is_le(Compactor.bytes(C.W3{} <> t), node), p, m, node, bl, i, C.W3{} <> t, Compactor.bytes(C.W3{} <> t))
        case C.W4{}:
          cst.says_none(Nat.is_le(Compactor.bytes(C.W4{} <> t), node), p, m, node, bl, i, C.W4{} <> t, Compactor.bytes(C.W4{} <> t))
    case Some{bt}:
      match w:
        case C.W1{}:
          cst.says_some(Nat.is_le(Compactor.bytes(C.W1{} <> t), node), Nat.is_lt(Compactor.bytes(C.W1{} <> t), bl), p, m, node, bt, i, C.W1{} <> t, Compactor.bytes(C.W1{} <> t))
        case C.W2{}:
          cst.says_some(Nat.is_le(Compactor.bytes(C.W2{} <> t), node), Nat.is_lt(Compactor.bytes(C.W2{} <> t), bl), p, m, node, bt, i, C.W2{} <> t, Compactor.bytes(C.W2{} <> t))
        case C.W3{}:
          cst.says_some(Nat.is_le(Compactor.bytes(C.W3{} <> t), node), Nat.is_lt(Compactor.bytes(C.W3{} <> t), bl), p, m, node, bt, i, C.W3{} <> t, Compactor.bytes(C.W3{} <> t))
        case C.W4{}:
          cst.says_some(Nat.is_le(Compactor.bytes(C.W4{} <> t), node), Nat.is_lt(Compactor.bytes(C.W4{} <> t), bl), p, m, node, bt, i, C.W4{} <> t, Compactor.bytes(C.W4{} <> t))

def cst.text(p: Nat, +m: Nat, +node: Nat, +b: Maybe<&2, List<&2, C.W>>, +bl: Nat, +i: List<&2, C.W>, +w: C.W, +t: List<&2, C.W>) -> {FC.put_next(FC.reply(1n+p, m, node, cst.mb(b, bl), cst.rep(C.Says{w <> t}))) == Compactor.spell_next(C.line.step(C.Lst{1n+p, m, node, b, bl, i}, C.Says{w <> t})) : String}:
  %Equal.sym(Nat, C.Text.len(w <> t), Compactor.bytes(w <> t), LA.lp.len(w <> t)) : {FC.put_next(FC.reply(1n+p, m, node, cst.mb(b, bl), cst.rep(C.Says{w <> t}))) == Compactor.spell_next(C.line.says(Nat.is_le(_, node), C.shorter(_, b, bl), p, m, node, b, i, w <> t, _)) : String}
  cst.text2(p, m, node, b, bl, i, w, t)

def cst.decide(l: Nat, +m: Nat, +node: Nat, +i: List<&2, C.W>, r: C.Reply, +b: Maybe<&2, List<&2, C.W>>, +bl: Nat) -> {FC.put_next(FC.reply(l, m, node, cst.mb(b, bl), cst.rep(r))) == Compactor.spell_next(C.line.step(C.Lst{l, m, node, b, bl, i}, r)) : String}:
  match l:
    case 0n:
      match b:
        case None{}:
          {==}
        case Some{bt}:
          {==}
    case 1n+p:
      match r:
        case C.Erred{}:
          {==}
        case C.Says{ws}:
          match ws:
            case Nil{}:
              match b:
                case None{}:
                  {==}
                case Some{bt}:
                  {==}
            case w <> t:
              cst.text(p, m, node, b, bl, i, w, t)

def cst.reply(+l: Nat, +m: Nat, +node: Nat, b: Maybe<&2, List<&2, C.W>>, +bl: Nat, +i: List<&2, C.W>, r: C.Reply, hr: {Compactor.reply_fits(r) == True{} : Bool}) -> {FC.run(FC.get_step.tag(l, m, node, cst.mb(b, bl), Wr.get_nat(Compactor.spell_reply(r)))) == Compactor.spell_next(C.line.step(C.Lst{l, m, node, b, bl, i}, r)) : String}:
  match r:
    case C.Erred{}:
      cst.decide(l, m, node, i, C.Erred{}, b, bl)
    case C.Says{+ws}:
      %LWire.pw6.nat(Compactor.bytes(ws), "", hr) : {FC.run(FC.get_step.says(l, m, node, cst.mb(b, bl), _)) == Compactor.spell_next(C.line.step(C.Lst{l, m, node, b, bl, i}, C.Says{ws})) : String}
      cst.decide(l, m, node, i, C.Says{ws}, b, bl)

def cst.best(+l: Nat, +m: Nat, +node: Nat, b: Maybe<&2, List<&2, C.W>>, +bl: Nat, +i: List<&2, C.W>, +r: C.Reply, hb: {Compactor.best_fits(b, bl) == True{} : Bool}, hr: {Compactor.reply_fits(r) == True{} : Bool}) -> {FC.run(FC.get_step.kind(l, m, node, FC.get_mnat(Wr.get_nat(Compactor.spell_best(b, bl, Compactor.spell_reply(r)))))) == Compactor.spell_next(C.line.step(C.Lst{l, m, node, b, bl, i}, r)) : String}:
  match b:
    case None{}:
      cst.reply(l, m, node, None{}, bl, i, r, hr)
    case Some{bt}:
      %LWire.pw6.nat(bl, Compactor.spell_reply(r), hb) : {FC.run(FC.get_step.kind(l, m, node, FC.get_mnat.some(_))) == Compactor.spell_next(C.line.step(C.Lst{l, m, node, Some{bt}, bl, i}, r)) : String}
      cst.reply(l, m, node, Some{bt}, bl, i, r, hr)

def cst.fill(st: C.Lst, +r: C.Reply, +fits: {Compactor.step_fits(st, r) == True{} : Bool}) -> {FC.ffi(Compactor.spell_step(st, r)) == Compactor.spell_next(C.line.step(st, r)) : String}:
  match st:
    case C.Lst{+l, +m, +n, +b, +bl, +i}:
      +rest = Compactor.spell_best(b, bl, Compactor.spell_reply(r))
      +hl = LLogicBool.and_l(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(m), Bool.and(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r)))), fits)
      +h1 = LLogicBool.and_r(LawsBase.wire_fits(l), Bool.and(LawsBase.wire_fits(m), Bool.and(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r)))), fits)
      +hm = LLogicBool.and_l(LawsBase.wire_fits(m), Bool.and(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r))), h1)
      +h2 = LLogicBool.and_r(LawsBase.wire_fits(m), Bool.and(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r))), h1)
      +hn = LLogicBool.and_l(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r)), h2)
      +h3 = LLogicBool.and_r(LawsBase.wire_fits(n), Bool.and(Compactor.best_fits(b, bl), Compactor.reply_fits(r)), h2)
      +hb = LLogicBool.and_l(Compactor.best_fits(b, bl), Compactor.reply_fits(r), h3)
      +hr = LLogicBool.and_r(Compactor.best_fits(b, bl), Compactor.reply_fits(r), h3)
      %LWire.pw6.nat(l, Wr.put_nat(m, Wr.put_nat(n, rest)), hl) : {FC.run(FC.get_step(_)) == Compactor.spell_next(C.line.step(C.Lst{l, m, n, b, bl, i}, r)) : String}
      %LWire.pw6.nat(m, Wr.put_nat(n, rest), hm) : {FC.run(FC.get_step.made(l, _)) == Compactor.spell_next(C.line.step(C.Lst{l, m, n, b, bl, i}, r)) : String}
      %LWire.pw6.nat(n, rest, hn) : {FC.run(FC.get_step.node(l, m, _)) == Compactor.spell_next(C.line.step(C.Lst{l, m, n, b, bl, i}, r)) : String}
      cst.best(l, m, n, b, bl, i, r, hb, hr)

def Compactor.compactor_ffi_step(st, r, fits):
  cst.fill(st, r, fits)

def cst.says_none_orig(fit: Bool, less: Bool, p: Nat, +m: Nat, +node: Nat, -i: List<&2, C.W>, -ws: List<&2, C.W>, +len: Nat) -> {FC.put_next(C.line.says(fit, less, p, m, node, None{}, Nil{}, Nil{}, len)) == Compactor.spell_next(Compactor.step_spec.text(fit, less, p, m, node, None{}, i, ws, len)) : String}:
  match fit less:
    case True{} True{}:
      {==}
    case True{} False{}:
      {==}
    case False{} False{}:
      {==}
    case False{} True{}:
      match p:
        case 0n:
          {==}
        case 1n+q:
          {==}

def cst.says_some_orig(fit: Bool, less: Bool, p: Nat, +m: Nat, +node: Nat, -bt: List<&2, C.W>, -i: List<&2, C.W>, -ws: List<&2, C.W>, +len: Nat) -> {FC.put_next(C.line.says(fit, less, p, m, node, Some{Nil{}}, Nil{}, Nil{}, len)) == Compactor.spell_next(Compactor.step_spec.text(fit, less, p, m, node, Some{bt}, i, ws, len)) : String}:
  match fit less:
    case True{} True{}:
      {==}
    case True{} False{}:
      {==}
    case False{} False{}:
      {==}
    case False{} True{}:
      match p:
        case 0n:
          {==}
        case 1n+q:
          {==}

def cst.text_orig(p: Nat, +m: Nat, +node: Nat, b: Maybe<&2, List<&2, C.W>>, +bl: Nat, -i: List<&2, C.W>, w: C.W, +t: List<&2, C.W>) -> {FC.put_next(FC.reply(1n+p, m, node, cst.mb(b, bl), cst.rep(C.Says{w <> t}))) == Compactor.spell_next(Compactor.step_spec(C.Lst{1n+p, m, node, b, bl, i}, C.Says{w <> t})) : String}:
  match b:
    case None{}:
      match w:
        case C.W1{}:
          cst.says_none_orig(Nat.is_le(Compactor.bytes(C.W1{} <> t), node), True{}, p, m, node, i, C.W1{} <> t, Compactor.bytes(C.W1{} <> t))
        case C.W2{}:
          cst.says_none_orig(Nat.is_le(Compactor.bytes(C.W2{} <> t), node), True{}, p, m, node, i, C.W2{} <> t, Compactor.bytes(C.W2{} <> t))
        case C.W3{}:
          cst.says_none_orig(Nat.is_le(Compactor.bytes(C.W3{} <> t), node), True{}, p, m, node, i, C.W3{} <> t, Compactor.bytes(C.W3{} <> t))
        case C.W4{}:
          cst.says_none_orig(Nat.is_le(Compactor.bytes(C.W4{} <> t), node), True{}, p, m, node, i, C.W4{} <> t, Compactor.bytes(C.W4{} <> t))
    case Some{bt}:
      match w:
        case C.W1{}:
          cst.says_some_orig(Nat.is_le(Compactor.bytes(C.W1{} <> t), node), Nat.is_lt(Compactor.bytes(C.W1{} <> t), bl), p, m, node, bt, i, C.W1{} <> t, Compactor.bytes(C.W1{} <> t))
        case C.W2{}:
          cst.says_some_orig(Nat.is_le(Compactor.bytes(C.W2{} <> t), node), Nat.is_lt(Compactor.bytes(C.W2{} <> t), bl), p, m, node, bt, i, C.W2{} <> t, Compactor.bytes(C.W2{} <> t))
        case C.W3{}:
          cst.says_some_orig(Nat.is_le(Compactor.bytes(C.W3{} <> t), node), Nat.is_lt(Compactor.bytes(C.W3{} <> t), bl), p, m, node, bt, i, C.W3{} <> t, Compactor.bytes(C.W3{} <> t))
        case C.W4{}:
          cst.says_some_orig(Nat.is_le(Compactor.bytes(C.W4{} <> t), node), Nat.is_lt(Compactor.bytes(C.W4{} <> t), bl), p, m, node, bt, i, C.W4{} <> t, Compactor.bytes(C.W4{} <> t))

def cst.decide_orig(l: Nat, +m: Nat, +node: Nat, i: List<&2, C.W>, r: C.Reply, b: Maybe<&2, List<&2, C.W>>, +bl: Nat) -> {FC.put_next(FC.reply(l, m, node, cst.mb(b, bl), cst.rep(r))) == Compactor.spell_next(Compactor.step_spec(C.Lst{l, m, node, b, bl, i}, r)) : String}:
  match l:
    case 0n:
      match b:
        case None{}:
          {==}
        case Some{bt}:
          {==}
    case 1n+p:
      match r:
        case C.Erred{}:
          {==}
        case C.Says{ws}:
          match ws:
            case Nil{}:
              match b:
                case None{}:
                  {==}
                case Some{bt}:
                  {==}
            case w <> t:
              cst.text_orig(p, m, node, b, bl, i, w, t)
