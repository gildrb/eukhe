import Base
import ../../bend/doc_lines.bend as Dl
import ../../laws/doc_lines.bend as DocLines
import ./base.bend as LA

def pdl.roundtrip(+f: Dl.Doc) -> {Dl.persist(Dl.load(f)) == f : Dl.Doc}:
  match f:
    case Dl.Doc{+bom, +bs}:
      %LA.pdl.start_cat(Dl.split(bs), Dl.first(Dl.split(bs))) : {Dl.Doc{bom, _} == Dl.Doc{bom, bs} : Dl.Doc}
      %LA.pdl.split_cat(bs) : {Dl.Doc{bom, LA.pdl.cat(Dl.split(bs))} == Dl.Doc{bom, _} : Dl.Doc}
      {==}

def DocLines.load_persist_roundtrip(f):
  pdl.roundtrip(f)
