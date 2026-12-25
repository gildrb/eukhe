import Base
import ../../bend/shape.bend as S
import ../../bend/ffi_shape.bend as FS
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase
import ../incident_shapes.bend as IncidentShapes
import ../image_marker_shapes.bend as ImageMarkerShapes
import ../arg_token_shapes.bend as ArgTokenShapes
import ../autolink_shapes.bend as AutolinkShapes
import ../preview_shapes.bend as PreviewShapes

def sp_err() -> String:
  Wr.err("shape: malformed request")

def sp_shape_of.in(inc: Bool, img: Bool, arg: Bool, link: Bool, prev: Bool, +id: Nat) -> Maybe<&2, S.Shape>:
  match inc img arg link prev:
    case True{} _ _ _ _:
      List.get(&2, S.Shape, IncidentShapes.sp_table(), id)
    case False{} True{} _ _ _:
      List.get(&2, S.Shape, [ImageMarkerShapes.sp_marker()], Nat.sub(id, 100n))
    case False{} False{} True{} _ _:
      List.get(&2, S.Shape, ArgTokenShapes.sp_table(), Nat.sub(id, 110n))
    case False{} False{} False{} True{} _:
      List.get(&2, S.Shape, AutolinkShapes.sp_table(), Nat.sub(id, 120n))
    case False{} False{} False{} False{} True{}:
      List.get(&2, S.Shape, PreviewShapes.sp_table(), Nat.sub(id, 130n))
    case False{} False{} False{} False{} False{}:
      None{}

def sp_shape_of(+id: Nat) -> Maybe<&2, S.Shape>:
  sp_shape_of.in(Nat.is_lt(id, 100n), Nat.is_lt(id, 110n), Nat.is_lt(id, 120n), Nat.is_lt(id, 130n), Nat.is_lt(id, 200n), id)

def sp_shapes.cons(m: Maybe<&2, S.Shape>, r: Maybe<&2, List<&2, S.Shape>>) -> Maybe<&2, List<&2, S.Shape>>:
  match m:
    case None{}:
      None{}
    case Some{sh}:
      match r:
        case None{}:
          None{}
        case Some{shs}:
          Some{sh <> shs}

def sp_shapes(ids: List<&2, Nat>) -> Maybe<&2, List<&2, S.Shape>>:
  match ids:
    case Nil{}:
      Some{Nil{}}
    case i <> t:
      sp_shapes.cons(sp_shape_of(i), sp_shapes(t))

def sp_w_req(q: FS.Req, rest: String) -> String:
  match q:
    case FS.QFirst{ids, text}:
      Wr.put_nat(0n, LawsBase.wire_spell_nats(ids, Wr.put_str(text, rest)))
    case FS.QAll{id, text}:
      Wr.put_nat(1n, Wr.put_nat(id, Wr.put_str(text, rest)))

def sp_fit_req(q: FS.Req) -> Bool:
  match q:
    case FS.QFirst{+ids, text}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, ids)), LawsBase.wire_nats_fit(ids)), LawsBase.wire_fits(String.length(text)))
    case FS.QAll{id, text}:
      Bool.and(LawsBase.wire_fits(id), LawsBase.wire_fits(String.length(text)))

def sp_w_cap(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{s}:
      Wr.put_nat(1n, Wr.put_str(s, rest))

def sp_w_caps.items(cs: List<&2, Maybe<&2, String>>, rest: String) -> String:
  match cs:
    case Nil{}:
      rest
    case c <> t:
      sp_w_cap(c, sp_w_caps.items(t, rest))

def sp_w_fit(f: S.Fit, rest: String) -> String:
  match f:
    case S.Fit{at, to, +cs}:
      Wr.put_nat(at, Wr.put_nat(to, Wr.put_nat(List.length(&2, Maybe<&2, String>, cs), sp_w_caps.items(cs, rest))))

def sp_w_fits.items(fs: List<&2, S.Fit>, rest: String) -> String:
  match fs:
    case Nil{}:
      rest
    case f <> t:
      sp_w_fit(f, sp_w_fits.items(t, rest))

def sp_w_found(m: Maybe<&2, S.Found>) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, "")
    case Some{x}:
      match x:
        case S.Found{i, f}:
          Wr.put_nat(1n, Wr.put_nat(i, sp_w_fit(f, "")))

def sp_w_first(m: Maybe<&2, List<&2, S.Shape>>, text: String) -> String:
  match m:
    case None{}:
      sp_err()
    case Some{shs}:
      sp_w_found(S.first(shs, text))

def sp_w_all(m: Maybe<&2, S.Shape>, text: String) -> String:
  match m:
    case None{}:
      sp_err()
    case Some{sh}:
      +fs = S.all(sh, text)
      Wr.put_nat(List.length(&2, S.Fit, fs), sp_w_fits.items(fs, ""))

def sp_w_reply(q: FS.Req) -> String:
  match q:
    case FS.QFirst{ids, text}:
      sp_w_first(sp_shapes(ids), text)
    case FS.QAll{id, text}:
      sp_w_all(sp_shape_of(id), text)

law shape_entry_decides:
  for +q: FS.Req
  for h: {sp_fit_req(q) == True{} : Bool}
  {FS.ffi(sp_w_req(q, "")) == sp_w_reply(q) : String}

law shape_entry_left_over:
  for +q: FS.Req
  for +rest: String
  for h: {sp_fit_req(q) == True{} : Bool}
  for more: {String.is_empty(rest) == False{} : Bool}
  {FS.ffi(sp_w_req(q, rest)) == sp_err() : String}

law shape_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FS.ffi(s)) == False{} : Bool}
  exs q: FS.Req
  {(s, (sp_fit_req(q), FS.ffi(s))) == (sp_w_req(q, ""), (True{}, sp_w_reply(q))) : String & (Bool & String)}

law shape_entry_unknown_request:
  for +n: Nat
  for +rest: String
  {FS.ffi(Wr.put_nat(2n+n, rest)) == sp_err() : String}

law shape_entry_unknown_shape:
  for +id: Nat
  for +ids: List<&2, Nat>
  for +text: String
  for no: {sp_shape_of(id) == None{} : Maybe<&2, S.Shape>}
  for h1: {sp_fit_req(FS.QAll{id, text}) == True{} : Bool}
  for h2: {sp_fit_req(FS.QFirst{id <> ids, text}) == True{} : Bool}
  {(FS.ffi(sp_w_req(FS.QAll{id, text}, "")), FS.ffi(sp_w_req(FS.QFirst{id <> ids, text}, ""))) == (sp_err(), sp_err()) : String & String}

law shape_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FS.ffi(s), sp_err()) == False{} : Bool}
  exs q: FS.Req
  exs rest: String
  {(s, sp_fit_req(q)) == (sp_w_req(q, rest), True{}) : String & Bool}

law shape_entry_example:
  {[FS.ffi("0,2,27,28,33,Error: Unknown active session: ab"), FS.ffi("1,27,45,AUTHENTICATION FAILED x authentication failed"), FS.ffi("0,1,0,4,x.so"), FS.ffi("2,"), FS.ffi("1,99,1,x"), FS.ffi("1,27,1,x!")] == ["1,1,7,33,1,1,2,ab", "2,0,21,0,24,45,0,", "0,", sp_err(), sp_err(), sp_err()] : List<&2, String>}

law shape_entry_premises_witness:
  {(sp_fit_req(FS.QAll{31n, "a"}), (sp_fit_req(FS.QFirst{[31n], "a"}), (sp_shape_of(31n), FS.ffi("")))) == (True{}, (True{}, (None{}, sp_err()))) : Bool & (Bool & (Maybe<&2, S.Shape> & String))}
