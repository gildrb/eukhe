import Base
import ../base/logic/logic.bend as Logic
import ../../bend/doc_commit.bend as Cm
import ../../laws/doc_commit.bend as DocCommit
import ./base.bend as LA

def dcf.ren(h: Bool, +s: Nat, +t: Nat, +pre: List<&2, Cm.Entry>, +b: Nat, +post: List<&2, Cm.Entry>, free: {h == False{} : Bool}) -> {List.get(&2, Cm.Entry, Cm.Mv.es(Cm.move.go(s, t, h, List.append(&2, Cm.Entry, pre, Cm.Entry{s, b} <> post))), List.length(&2, Cm.Entry, pre)) == Some{Cm.Entry{t, b}} : Maybe<&2, Cm.Entry>}:
  match h:
    case True{}:
      Logic.absurd_true({List.get(&2, Cm.Entry, Cm.Mv.es(Cm.move.go(s, t, True{}, List.append(&2, Cm.Entry, pre, Cm.Entry{s, b} <> post))), List.length(&2, Cm.Entry, pre)) == Some{Cm.Entry{t, b}} : Maybe<&2, Cm.Entry>}, free)
    case False{}:
      LA.dcl.renamed_at(s, t, pre, s, b, post, Cm.Entry{t, b}, LA.dcl.put_src(t, s, b, Cm.rename(s, t, post), Nat.is_eq(s, s), LA.dcl.nat_refl(s)))

def DocCommit.move_renames_source_in_place(s, t, pre, b, post, free):
  dcf.ren(Cm.has(t, List.append(&2, Cm.Entry, pre, Cm.Entry{s, b} <> post)), s, t, pre, b, post, free)
