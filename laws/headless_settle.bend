import Base
import ../bend/headless_settle.bend as Hs
import ../bend/ffi_headless_settle.bend as FHs
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/durable/headless.bend as Sp
import ../spec/durable/headless_wire.bend as SpW

def finished(x: Hs.Settle) -> Bool:
  match x:
    case Hs.Finished{}:
      True{}
    case Hs.Waiting{}:
      False{}
    case Hs.GiveUp{}:
      False{}

def waiting(x: Hs.Settle) -> Bool:
  match x:
    case Hs.Finished{}:
      False{}
    case Hs.Waiting{}:
      True{}
    case Hs.GiveUp{}:
      False{}

def gives_up(x: Hs.Settle) -> Bool:
  match x:
    case Hs.Finished{}:
      False{}
    case Hs.Waiting{}:
      False{}
    case Hs.GiveUp{}:
      True{}

law headless_settle_done_iff_quiet:
  for +f: Hs.Facts
  {finished(Hs.settle(f)) == Sp.quiet(f) : Bool}

law headless_settle_busy_never_done:
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{True{}, j, k, c, w, x, u, l})) == False{} : Bool}

law headless_settle_jobs_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, 1n+j, k, c, w, x, u, l})) == False{} : Bool}

law headless_settle_kernel_jobs_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, j, 1n+k, c, w, x, u, l})) == False{} : Bool}

law headless_settle_children_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, j, k, 1n+c, w, x, u, l})) == False{} : Bool}

law headless_settle_workflow_runs_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, j, k, c, 1n+w, x, u, l})) == False{} : Bool}

law headless_settle_wakes_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, j, k, c, w, 1n+x, u, l})) == False{} : Bool}

law headless_settle_unknown_never_done:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for l: Bool
  {finished(Hs.settle(Hs.Facts{b, j, k, c, w, x, True{}, l})) == False{} : Bool}

law headless_settle_give_up_needs_limit:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  {gives_up(Hs.settle(Hs.Facts{b, j, k, c, w, x, u, False{}})) == False{} : Bool}

law headless_settle_limit_exits:
  for b: Bool
  for j: Nat
  for k: Nat
  for c: Nat
  for w: Nat
  for x: Nat
  for u: Bool
  {waiting(Hs.settle(Hs.Facts{b, j, k, c, w, x, u, True{}})) == False{} : Bool}

law headless_settle_example:
  {[Hs.settle(Hs.Facts{False{}, 0n, 0n, 0n, 0n, 0n, False{}, False{}}), Hs.settle(Hs.Facts{False{}, 0n, 0n, 0n, 0n, 0n, False{}, True{}}), Hs.settle(Hs.Facts{False{}, 1n, 0n, 0n, 0n, 0n, False{}, False{}}), Hs.settle(Hs.Facts{False{}, 0n, 0n, 2n, 0n, 0n, False{}, True{}}), Hs.settle(Hs.Facts{False{}, 0n, 0n, 0n, 0n, 1n, False{}, False{}}), Hs.settle(Hs.Facts{False{}, 0n, 0n, 0n, 0n, 0n, True{}, False{}}), Hs.settle(Hs.Facts{True{}, 0n, 0n, 0n, 0n, 0n, False{}, False{}})] == [Hs.Finished{}, Hs.Finished{}, Hs.Waiting{}, Hs.GiveUp{}, Hs.Waiting{}, Hs.Waiting{}, Hs.Waiting{}] : List<&2, Hs.Settle>}

law headless_settle_entry_answers:
  for +f: Hs.Facts
  for fit: {SpW.fit_settle(f) == True{} : Bool}
  {FHs.ffi(SpW.w_settle_req(f, "")) == SpW.w_settle(Hs.settle(f), "") : String}

law headless_settle_entry_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FHs.ffi(s)) == False{} : Bool}
  exs f: Hs.Facts
  {s == SpW.w_settle_req(f, "") : String} & {SpW.fit_settle(f) == True{} : Bool}

law headless_settle_entry_malformed_exact:
  for +s: String
  for no: {SpW.read_settle(s) == None{} : Maybe<&2, Hs.Facts>}
  {FHs.ffi(s) == Wr.err("headless_settle: malformed request") : String}

law headless_settle_entry_example:
  {[FHs.ffi("F0,0,0,0,0,FF"), FHs.ffi("T0,0,0,0,0,FF"), FHs.ffi("F0,3,0,0,0,FT"), FHs.ffi("F0,0,1,0,0,FF"), FHs.ffi("F0,0,0,0,0,F"), FHs.ffi("F0,0,0,0,0,FFx"), FHs.ffi("F01,0,0,0,0,FF")] == ["0,", "1,", "2,", "1,", Wr.err("headless_settle: malformed request"), Wr.err("headless_settle: malformed request"), Wr.err("headless_settle: malformed request")] : List<&2, String>}
