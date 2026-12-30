import Base
import ../../bend/ffi_tiny.bend as FTn
import ../../bend/tiny.bend as Tn
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

law tiny_pick_in_chain:
  for +chain: List<&2, Nat>
  for +up: List<&2, Nat>
  for +m: Nat
  for used: {Tn.pick(chain, up) == Tn.Use{m} : Tn.Pick}
  {Bool.and(Tn.elem(chain, m), Tn.elem(up, m)) == True{} : Bool}

law tiny_pick_first:
  for +pre: List<&2, Nat>
  for +m: Nat
  for +post: List<&2, Nat>
  for +up: List<&2, Nat>
  for before: {Tn.none_up(pre, up) == True{} : Bool}
  for here: {Tn.elem(up, m) == True{} : Bool}
  {Tn.pick(List.append(&2, Nat, pre, m <> post), up) == Tn.Use{m} : Tn.Pick}

law tiny_pick_unavailable:
  for +chain: List<&2, Nat>
  for +up: List<&2, Nat>
  for none: {Tn.none_up(chain, up) == True{} : Bool}
  {Tn.pick(chain, up) == Tn.Unavailable{} : Tn.Pick}

law tiny_elem_finds:
  for +pre: List<&2, Nat>
  for +x: Nat
  for +post: List<&2, Nat>
  {Tn.elem(List.append(&2, Nat, pre, x <> post), x) == True{} : Bool}

law tiny_elem_only_members:
  for +xs: List<&2, Nat>
  for +x: Nat
  for hit: {Tn.elem(xs, x) == True{} : Bool}
  exs pre: List<&2, Nat>
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, x <> post) : List<&2, Nat>}

law tiny_none_up_misses:
  for +pre: List<&2, Nat>
  for +x: Nat
  for +post: List<&2, Nat>
  for +up: List<&2, Nat>
  for none: {Tn.none_up(List.append(&2, Nat, pre, x <> post), up) == True{} : Bool}
  {Tn.elem(up, x) == False{} : Bool}

law tiny_none_up_only_when_none:
  for +xs: List<&2, Nat>
  for +up: List<&2, Nat>
  for some: {Tn.none_up(xs, up) == False{} : Bool}
  exs pre: List<&2, Nat>
  exs x: Nat
  exs post: List<&2, Nat>
  {xs == List.append(&2, Nat, pre, x <> post) : List<&2, Nat>} & {Tn.elem(up, x) == True{} : Bool}

law tiny_every_need_served:
  for +es: List<&2, Tn.Ev>
  for +w: Tn.W
  {List.length(&2, Tn.Got, Tn.gots(es, w)) == Tn.needs(es) : Nat}

law tiny_worker_current:
  for +es: List<&2, Tn.Ev>
  {Tn.W.tag(Tn.run(es, Tn.NoWorker{})) == Tn.last_tag(es, None{}) : Maybe<&2, Nat>}

law tiny_same_tag_joins:
  for +o: Nat
  for +t: Nat
  for +p: Nat
  {Tn.got(Tn.Worker{o, t}, Tn.Need{p, t}) == [Tn.Joined{}] : List<&2, Tn.Got>}

law tiny_needs_counts:
  for +a: List<&2, Tn.Ev>
  for +b: List<&2, Tn.Ev>
  for +p: Nat
  for +t: Nat
  {Tn.needs(List.append(&2, Tn.Ev, a, b)) == Nat.add(Tn.needs(a), Tn.needs(b)) : Nat} & {[Tn.needs([Tn.Need{p, t}]), Tn.needs([Tn.Gone{}])] == [1n, 0n] : List<&2, Nat>}

law tiny_last_tag_is_last:
  for +es: List<&2, Tn.Ev>
  for +m: Maybe<&2, Nat>
  for +p: Nat
  for +t: Nat
  {Tn.last_tag(List.append(&2, Tn.Ev, es, [Tn.Need{p, t}]), m) == Some{t} : Maybe<&2, Nat>} & {Tn.last_tag(List.append(&2, Tn.Ev, es, [Tn.Gone{}]), m) == None{} : Maybe<&2, Nat>} & {Tn.last_tag(Nil{}, m) == m : Maybe<&2, Nat>}

law tiny_ffi_request_round_trip:
  for +chain: List<&2, Nat>
  for +up: List<&2, Nat>
  for +rest: String
  for h: {Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, chain)), LawsBase.wire_nats_fit(chain)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, up)), LawsBase.wire_nats_fit(up))) == True{} : Bool}
  {FTn.get_req(FTn.put_req(FTn.Req{chain, up}, rest)) == Wr.Got{FTn.Req{chain, up}, rest} : Wr.Dec<FTn.Req>}

law tiny_ffi_answers:
  for +chain: List<&2, Nat>
  for +up: List<&2, Nat>
  for h: {Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, chain)), LawsBase.wire_nats_fit(chain)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, up)), LawsBase.wire_nats_fit(up))) == True{} : Bool}
  {FTn.ffi(FTn.put_req(FTn.Req{chain, up}, "")) == FTn.put_pick(Tn.pick(chain, up), "") : String}

def tiny_spell_req(q: FTn.Req, rest: String) -> String:
  match q:
    case FTn.Req{c, u}:
      LawsBase.wire_spell_nats(c, LawsBase.wire_spell_nats(u, rest))

def tiny_req_fits(q: FTn.Req) -> Bool:
  match q:
    case FTn.Req{+c, +u}:
      Bool.and(Bool.and(LawsBase.wire_fits(List.length(&2, Nat, c)), LawsBase.wire_nats_fit(c)), Bool.and(LawsBase.wire_fits(List.length(&2, Nat, u)), LawsBase.wire_nats_fit(u)))

def tiny_spell_pick(p: Tn.Pick) -> String:
  match p:
    case Tn.Use{m}:
      Wr.put_nat(0n, Wr.put_nat(m, ""))
    case Tn.Unavailable{}:
      Wr.put_nat(1n, "")

def tiny_spell_answer(q: FTn.Req) -> String:
  match q:
    case FTn.Req{+c, +u}:
      tiny_spell_pick(Tn.pick(c, u))

law tiny_ffi_answers_spelled:
  for +q: FTn.Req
  for fits: {tiny_req_fits(q) == True{} : Bool}
  {FTn.ffi(tiny_spell_req(q, "")) == tiny_spell_answer(q) : String}

law tiny_ffi_left_over_spelled:
  for +q: FTn.Req
  for fits: {tiny_req_fits(q) == True{} : Bool}
  for +c: Char
  for +t: String
  {FTn.ffi(tiny_spell_req(q, SCon{c, t})) == Wr.err("tiny: input left over") : String}

law tiny_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FTn.ffi(s)) == False{} : Bool}
  exs q: FTn.Req
  {(s, (tiny_req_fits(q), FTn.ffi(s))) == (tiny_spell_req(q, ""), (True{}, tiny_spell_answer(q))) : String & (Bool & String)}

law tiny_ffi_malformed_unless_request:
  for +s: String
  for other: {String.eq(FTn.ffi(s), Wr.err("tiny: malformed request")) == False{} : Bool}
  exs q: FTn.Req
  exs rest: String
  {(s, tiny_req_fits(q)) == (tiny_spell_req(q, rest), True{}) : String & Bool}

law tiny_ffi_tags_example:
  {[FTn.ffi("2,0,1,1,1,"), FTn.ffi("1,0,1,1,"), FTn.ffi("0,1,0,"), FTn.ffi("2,0,1,1,0,"), FTn.ffi("1,0,"), FTn.ffi("0,2,0,"), FTn.ffi("1,0,0,x")] == ["0,1,", "1,", "1,", "0,0,", Wr.err("tiny: malformed request"), Wr.err("tiny: malformed request"), Wr.err("tiny: input left over")] : List<&2, String>}
