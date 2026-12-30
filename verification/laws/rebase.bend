import Base
import ../bend/rebase.bend as R
import ../bend/ffi_rebase.bend as FR
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/harness/rebase.bend as RbSpec

def rb_flat(es: List<&2, R.Edit>) -> List<&2, Nat>:
  match es:
    case Nil{}:
      Nil{}
    case Con{e, rest}:
      match e:
        case R.Edit{s, t, +ls}:
          s <> (t <> (List.length(&2, Nat, ls) <> List.append(&2, Nat, ls, rb_flat(rest))))

def rb_nats(xs: List<&2, Nat>, rest: String) -> String:
  Wr.put_list(~Nat, ~Wr.put_nat, xs, rest)

def rb_w_req(b: List<&2, Nat>, h: List<&2, Nat>, es: List<&2, R.Edit>, rest: String) -> String:
  rb_nats(b, rb_nats(h, rb_nats(rb_flat(es), rest)))

def rb_nfit(+xs: List<&2, Nat>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Nat, xs)), LawsBase.wire_nats_fit(xs))

def rb_fit(+b: List<&2, Nat>, +h: List<&2, Nat>, es: List<&2, R.Edit>) -> Bool:
  Bool.and(rb_nfit(b), Bool.and(rb_nfit(h), rb_nfit(rb_flat(es))))

def rb_w_why(w: R.Why) -> String:
  match w:
    case R.Invalid{i}:
      Wr.put_nat(0n, Wr.put_nat(i, ""))
    case R.Moved{i}:
      Wr.put_nat(1n, Wr.put_nat(i, ""))
    case R.Ambiguous{i}:
      Wr.put_nat(2n, Wr.put_nat(i, ""))
    case R.Crossed{i}:
      Wr.put_nat(3n, Wr.put_nat(i, ""))
    case R.TooLarge{}:
      Wr.put_nat(4n, "")

def rb_w_reply(o: R.Outcome) -> String:
  match o:
    case R.Rebased{fs}:
      Wr.put_nat(0n, rb_nats(rb_flat(fs), ""))
    case R.Conflict{w}:
      Wr.put_nat(1n, rb_w_why(w))

def rb_work_max() -> Nat:
  1048576n

def rb_bounded.of(ok: Bool, +b: List<&2, Nat>, +h: List<&2, Nat>, +es: List<&2, R.Edit>) -> R.Outcome:
  match ok:
    case True{}:
      R.rebase(b, h, es)
    case False{}:
      R.Conflict{R.TooLarge{}}

def rb_answer(+b: List<&2, Nat>, +h: List<&2, Nat>, +es: List<&2, R.Edit>) -> R.Outcome:
  rb_bounded.of(Nat.is_le(Nat.mul(List.length(&2, R.Edit, es), Nat.add(List.length(&2, Nat, b), List.length(&2, Nat, h))), rb_work_max()), b, h, es)

def rb_invalid(o: R.Outcome) -> Maybe<&2, Nat>:
  match o:
    case R.Rebased{fs}:
      None{}
    case R.Conflict{w}:
      match w:
        case R.Invalid{i}:
          Some{i}
        case R.Moved{i}:
          None{}
        case R.Ambiguous{i}:
          None{}
        case R.Crossed{i}:
          None{}
        case R.TooLarge{}:
          None{}

def rb_at(w: R.Why, +i: Nat) -> R.Why:
  match w:
    case R.Invalid{k}:
      R.Invalid{i}
    case R.Moved{k}:
      R.Moved{i}
    case R.Ambiguous{k}:
      R.Ambiguous{i}
    case R.Crossed{k}:
      R.Crossed{i}
    case R.TooLarge{}:
      R.TooLarge{}

def rb_alone.at(o: R.Outcome, +i: Nat, r: R.Outcome) -> R.Outcome:
  match o:
    case R.Rebased{fs}:
      match fs:
        case Nil{}:
          r
        case Con{f, more}:
          match r:
            case R.Rebased{gs}:
              R.Rebased{f <> gs}
            case R.Conflict{w}:
              R.Conflict{w}
    case R.Conflict{w}:
      R.Conflict{rb_at(w, i)}

def rb_alone.go(+b: List<&2, Nat>, +h: List<&2, Nat>, es: List<&2, R.Edit>, +i: Nat) -> R.Outcome:
  match es:
    case Nil{}:
      R.Rebased{Nil{}}
    case Con{e, rest}:
      rb_alone.at(R.rebase(b, h, [e]), i, rb_alone.go(b, h, rest, 1n+i))

def rb_alone(+b: List<&2, Nat>, +h: List<&2, Nat>, +es: List<&2, R.Edit>) -> R.Outcome:
  RbSpec.crossed(rb_alone.go(b, h, es, 0n), List.length(&2, Nat, h))

type Ask is Data:
  Ask{base: List<&2, Nat>, head: List<&2, Nat>, edits: List<&2, R.Edit>}

def rb_w_ask(q: Ask) -> String:
  match q:
    case Ask{b, h, es}:
      rb_w_req(b, h, es, "")

def rb_fit_ask(q: Ask) -> Bool:
  match q:
    case Ask{+b, +h, es}:
      rb_fit(b, h, es)

law rebase_invalid_first:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  {rb_invalid(R.rebase(b, h, es)) == RbSpec.bad(es, List.length(&2, Nat, b)) : Maybe<&2, Nat>}

law rebase_each_alone:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  for ok: {RbSpec.valid(es, List.length(&2, Nat, b)) == True{} : Bool}
  for stale: {RbSpec.same(b, h) == False{} : Bool}
  {R.rebase(b, h, es) == rb_alone(b, h, es) : R.Outcome}

law rebase_identity_when_head_is_base:
  for +b: List<&2, Nat>
  for +es: List<&2, R.Edit>
  for ok: {RbSpec.valid(es, List.length(&2, Nat, b)) == True{} : Bool}
  {R.rebase(b, b, es) == R.Rebased{es} : R.Outcome}

law rebase_disjoint_lands:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +s: Nat
  for +t: Nat
  for +p: List<&2, Nat>
  for +j: Nat
  for apart: {Nat.is_lt(s, t) == True{} : Bool}
  for inside: {Nat.is_le(t, List.length(&2, Nat, b)) == True{} : Bool}
  for stale: {RbSpec.same(b, h) == False{} : Bool}
  for once_b: {RbSpec.copies(b, RbSpec.region(b, R.Edit{s, t, p})) == [s] : List<&2, Nat>}
  for once_h: {RbSpec.copies(h, RbSpec.region(b, R.Edit{s, t, p})) == [j] : List<&2, Nat>}
  {R.rebase(b, h, [R.Edit{s, t, p}]) == R.Rebased{[R.Edit{j, Nat.add(j, Nat.sub(t, s)), p}]} : R.Outcome}

law rebase_conflict_no_write:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +xs: List<&2, R.Edit>
  for +e: R.Edit
  for +ys: List<&2, R.Edit>
  for stale: {RbSpec.same(b, h) == False{} : Bool}
  for gone: {RbSpec.held(b, h, e) == Nil{} : List<&2, Nat>}
  {RbSpec.is_conflict(R.rebase(b, h, List.append(&2, R.Edit, xs, e <> ys))) == True{} : Bool}

law rebase_ambiguous_refused:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +e: R.Edit
  for ok: {RbSpec.valid([e], List.length(&2, Nat, b)) == True{} : Bool}
  for stale: {RbSpec.same(b, h) == False{} : Bool}
  for many: {RbSpec.many(b, h, e) == True{} : Bool}
  {R.rebase(b, h, [e]) == R.Conflict{R.Ambiguous{0n}} : R.Outcome}

law rebase_result_applies:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  for +fs: List<&2, R.Edit>
  for got: {R.rebase(b, h, es) == R.Rebased{fs} : R.Outcome}
  {RbSpec.replays(b, h, es, fs) == True{} : Bool}

law rebase_example:
  {[R.rebase([1n, 2n, 3n], [4n, 2n, 3n], [R.Edit{2n, 3n, [5n]}]), R.rebase([1n, 2n, 3n], [1n, 6n, 3n], [R.Edit{1n, 2n, [7n]}]), R.rebase([1n, 2n], [1n, 3n, 2n], [R.Edit{1n, 1n, [9n]}]), R.rebase([1n, 2n, 3n], [2n, 3n], [R.Edit{2n, 3n, [8n]}]), R.rebase([1n, 1n, 1n, 1n], [1n, 1n, 1n, 1n, 1n], [R.Edit{1n, 2n, [9n]}]), R.rebase([1n, 2n, 3n, 4n, 5n, 6n], [1n, 2n, 3n, 4n, 7n, 5n, 6n], [R.Edit{1n, 2n, [8n]}, R.Edit{5n, 6n, [9n]}]), R.rebase([1n, 2n], [1n, 2n], [R.Edit{1n, 1n, [9n]}, R.Edit{1n, 1n, [9n]}]), R.rebase([1n, 2n], [3n, 1n, 2n], [R.Edit{1n, 3n, [9n]}]), R.rebase([1n, 2n, 3n, 4n], [3n, 4n, 1n, 2n], [R.Edit{0n, 1n, [8n]}, R.Edit{2n, 3n, [9n]}]), R.rebase([1n, 2n], [1n, 2n, 3n], [R.Edit{0n, 0n, [9n]}])] == [R.Rebased{[R.Edit{2n, 3n, [5n]}]}, R.Conflict{R.Moved{0n}}, R.Conflict{R.Moved{0n}}, R.Rebased{[R.Edit{1n, 2n, [8n]}]}, R.Conflict{R.Ambiguous{0n}}, R.Rebased{[R.Edit{1n, 2n, [8n]}, R.Edit{6n, 7n, [9n]}]}, R.Conflict{R.Invalid{1n}}, R.Conflict{R.Invalid{0n}}, R.Conflict{R.Crossed{1n}}, R.Rebased{[R.Edit{0n, 0n, [9n]}]}] : List<&2, R.Outcome>}

law rebase_entry_answers:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  for fit: {rb_fit(b, h, es) == True{} : Bool}
  {FR.ffi(rb_w_req(b, h, es, "")) == rb_w_reply(rb_answer(b, h, es)) : String}

law rebase_entry_left_over:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  for +c: Char
  for +t: String
  for fit: {rb_fit(b, h, es) == True{} : Bool}
  {FR.ffi(rb_w_req(b, h, es, SCon{c, t})) == Wr.err("rebase: malformed request") : String}

law rebase_entry_reads:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FR.ffi(s)) == False{} : Bool}
  exs q: Ask
  {s == rb_w_ask(q) : String} & {rb_fit_ask(q) == True{} : Bool}

law rebase_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FR.ffi(s)) == True{} : Bool}
  {FR.ffi(s) == Wr.err("rebase: malformed request") : String}

law rebase_entry_example:
  {[FR.ffi("3,1,2,3,3,4,2,3,4,2,3,1,5,"), FR.ffi("3,1,2,3,3,1,6,3,4,1,2,1,7,"), FR.ffi("2,1,2,2,1,2,2,1,1,"), FR.ffi("2,1,2,2,1,2,0,x"), FR.ffi("0,0,0,")] == ["0,4,2,3,1,5,", "1,1,0,", Wr.err("rebase: malformed request"), Wr.err("rebase: malformed request"), "0,0,"] : List<&2, String>}

law rebase_refines:
  for +b: List<&2, Nat>
  for +h: List<&2, Nat>
  for +es: List<&2, R.Edit>
  {R.rebase(b, h, es) == RbSpec.rebase(b, h, es) : R.Outcome}
