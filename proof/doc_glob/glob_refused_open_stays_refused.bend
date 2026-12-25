import Base
import ../base/logic/logic.bend as Logic
import ../../bend/ffi_doc_glob.bend as FGb
import ../../bend/wire.bend as Wr
import ../../laws/doc_glob.bend as DocGlob

def grs.lim(+s: Nat, m: Maybe<&2, Maybe<&2, Nat>>, refused: {String.eq(DocGlob.glob.Snd(FGb.open.lim(s, m)), Wr.err("doc_glob: malformed open")) == True{} : Bool}) -> {(FGb.Shut{}, Wr.err("doc_glob: malformed open")) == FGb.open.lim(s, m) : FGb.St & String}:
  match m:
    case None{}:
      {==}
    case Some{lim}:
      Logic.absurd_true({(FGb.Shut{}, Wr.err("doc_glob: malformed open")) == FGb.open.lim(s, Some{lim}) : FGb.St & String}, Equal.sym(Bool, False{}, True{}, refused))

def grs.shut(d: Wr.Dec<Nat>, refused: {String.eq(DocGlob.glob.Snd(FGb.open.got(d)), Wr.err("doc_glob: malformed open")) == True{} : Bool}) -> {(FGb.Shut{}, Wr.err("doc_glob: malformed open")) == FGb.open.got(d) : FGb.St & String}:
  match d:
    case Wr.Got{s, r}:
      grs.lim(s, FGb.lim.tag(Wr.get_nat(r)), refused)
    case Wr.Bad{}:
      {==}

def grs.texts(ts: List<&2, String>, +o: String) -> {DocGlob.glob.Texts(ts, (FGb.Shut{}, o)) == o <> DocGlob.glob.Rep(List.length(&2, String, ts), Wr.err("doc_glob: the open was refused")) : List<&2, String>}:
  match ts:
    case Nil{}:
      {==}
    case x <> t:
      %grs.texts(t, Wr.err("doc_glob: the open was refused")) : {o <> DocGlob.glob.Texts(t, (FGb.Shut{}, Wr.err("doc_glob: the open was refused"))) == o <> _ : List<&2, String>}
      {==}

def DocGlob.glob_refused_open_stays_refused(x, ts, refused):
  %grs.shut(Wr.get_nat(x), refused) : {DocGlob.glob.Texts(ts, _) == Wr.err("doc_glob: malformed open") <> DocGlob.glob.Rep(List.length(&2, String, ts), Wr.err("doc_glob: the open was refused")) : List<&2, String>}
  grs.texts(ts, Wr.err("doc_glob: malformed open"))
