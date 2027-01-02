import Base
import ../../bend/child.bend as Ch
import ../../bend/ffi_child.bend as FCh
import ../../laws/child/run.bend as ChildRun
import ../../laws/child/entry.bend as Entry
import ../base/nat.bend as N
import ./child_entry_answers_spelled.bend as Spelled

def pcs.Reaches(s: Ch.St) -> Type:
  &l:ChildRun.ChrLedger -> &cut:Maybe<&2, Bool> -> &open:Bool -> {ChildRun.chr_snapshot(l, cut, open) == s : Ch.St}

def pcs.ne(n: Nat, +gap: Nat) -> {False{} == Nat.is_eq(n, Nat.add(n, 1n+gap)) : Bool}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      pcs.ne(p, gap)

def pcs.miss(n: Nat, +gap: Nat) -> {None{} == Ch.fate(ChildRun.chr_archive(n), Nat.add(n, 1n+gap)) : Maybe<&2, Ch.Fate>}:
  match n:
    case 0n:
      {==}
    case 1n++p:
      %pcs.ne(p, gap) : {None{} == Maybe.or(&2, Ch.Fate, Ch.fate.here(_, Ch.Withdrawn{}), Ch.fate(ChildRun.chr_archive(p), 1n+Nat.add(p, 1n+gap))) : Maybe<&2, Ch.Fate>}
      %N.add_succ(p, 1n+gap) : {None{} == Ch.fate(ChildRun.chr_archive(p), _) : Maybe<&2, Ch.Fate>}
      pcs.miss(p, 1n+gap)

def pcs.find(+n: Nat, f: Maybe<&2, Ch.Fate>) -> {f == Ch.fate(ChildRun.chr_attempt(n, f), 1n+n) : Maybe<&2, Ch.Fate>}:
  match f:
    case None{}:
      %N.add_comm(n, 1n) : {None{} == Ch.fate(ChildRun.chr_archive(n), _) : Maybe<&2, Ch.Fate>}
      pcs.miss(n, 0n)
    case Some{x}:
      %N.eq_refl_rev(1n+n) : {Some{x} == Maybe.or(&2, Ch.Fate, Ch.fate.here(_, x), Ch.fate(ChildRun.chr_archive(n), 1n+n)) : Maybe<&2, Ch.Fate>}
      {==}

def pcs.acts(n: Nat, +a: Ch.Act) -> {ChildRun.chr_archive(n) == Ch.act(ChildRun.chr_archive(n), a) : List<&2, Ch.Sub>}:
  match n:
    case 0n:
      {==}
    case 1n++p:
      %pcs.acts(p, a) : {ChildRun.chr_archive(1n+p) == Ch.Sub{1n+p, Ch.Withdrawn{}} <> _ : List<&2, Ch.Sub>}
      {==}

def pcs.receipt_act(b: Bool, +n: Nat, +a: Ch.Act) -> {ChildRun.chr_receipt(n, b) == Ch.act(ChildRun.chr_receipt(n, b), a) : List<&2, Ch.Sub>}:
  match b:
    case False{}:
      %pcs.acts(n, a) : {ChildRun.chr_receipt(n, False{}) == Ch.Sub{1n+n, Ch.Read{}} <> _ : List<&2, Ch.Sub>}
      {==}
    case True{}:
      %pcs.acts(n, a) : {ChildRun.chr_receipt(n, True{}) == Ch.Sub{1n+n, Ch.Placed{}} <> _ : List<&2, Ch.Sub>}
      {==}

def pcs.act(l: ChildRun.ChrLedger, +a: Ch.Act, +cut: Maybe<&2, Bool>, +open: Bool) -> pcs.Reaches(Ch.St{Ch.St.ph(ChildRun.chr_snapshot(l, None{}, True{})), cut, open, Ch.act(Ch.St.inbox(ChildRun.chr_snapshot(l, None{}, True{})), a)}):
  match l:
    case ChildRun.Monitoring{w}:
      (ChildRun.Monitoring{w}, (cut, (open, {==})))
    case ChildRun.Debt{k, +n, f}:
      match f:
        case None{}:
          %pcs.acts(n, a) : pcs.Reaches(Ch.St{Ch.Owing{k, 1n+n}, cut, open, _})
          (ChildRun.Debt{k, n, None{}}, (cut, (open, {==})))
        case Some{x}:
          +y = Ch.Fate.act(a, 1n+n, x)
          %pcs.acts(n, a) : pcs.Reaches(Ch.St{Ch.Owing{k, 1n+n}, cut, open, Ch.Sub{1n+n, y} <> _})
          (ChildRun.Debt{k, n, Some{y}}, (cut, (open, {==})))
    case ChildRun.SilentEnd{}:
      (ChildRun.SilentEnd{}, (cut, (open, {==})))
    case ChildRun.Receipted{+n, +b}:
      %pcs.receipt_act(b, n, a) : pcs.Reaches(Ch.St{Ch.Ended{}, cut, open, _})
      (ChildRun.Receipted{n, b}, (cut, (open, {==})))

def pcs.owed(f: Maybe<&2, Ch.Fate>, k: Ch.Report, +n: Nat, +open: Bool) -> pcs.Reaches(Ch.owe(f, k, 1n+n, open, ChildRun.chr_attempt(n, f))):
  match f:
    case None{}:
      match open:
        case False{}:
          (ChildRun.Debt{k, n, None{}}, (None{}, (False{}, {==})))
        case True{}:
          (ChildRun.Debt{k, n, Some{Ch.Queued{}}}, (None{}, (True{}, {==})))
    case Some{Ch.Queued{}}:
      (ChildRun.Debt{k, n, Some{Ch.Queued{}}}, (None{}, (open, {==})))
    case Some{Ch.Withdrawn{}}:
      (ChildRun.Debt{k, 1n+n, None{}}, (None{}, (open, {==})))
    case Some{Ch.Read{}}:
      (ChildRun.Receipted{n, False{}}, (None{}, (open, {==})))
    case Some{Ch.Placed{}}:
      (ChildRun.Receipted{n, True{}}, (None{}, (open, {==})))

def pcs.watched(x: Ch.Next, open: Bool) -> pcs.Reaches(Ch.St{Ch.watched(x), None{}, open, Nil{}}):
  match x:
    case Ch.Watch{w}:
      (ChildRun.Monitoring{w}, (None{}, (open, {==})))
    case Ch.Owe{k}:
      (ChildRun.Debt{k, 0n, None{}}, (None{}, (open, {==})))
    case Ch.Quiet{}:
      (ChildRun.SilentEnd{}, (None{}, (open, {==})))

def pcs.poll(l: ChildRun.ChrLedger, cut: Maybe<&2, Bool>, +open: Bool, +cfg: Ch.Cfg, +dt: Nat, o: Ch.Obs) -> pcs.Reaches(Ch.step(cfg, ChildRun.chr_snapshot(l, cut, open), Ch.Poll{dt, o})):
  match l:
    case ChildRun.Monitoring{w}:
      match cut:
        case None{}:
          pcs.watched(Ch.look(cfg, w, 1n+dt, o), open)
        case Some{True{}}:
          (ChildRun.Debt{Ch.Cancelled{}, 0n, None{}}, (None{}, (open, {==})))
        case Some{False{}}:
          (ChildRun.SilentEnd{}, (None{}, (open, {==})))
    case ChildRun.Debt{k, +n, +f}:
      match cut:
        case None{}:
          %pcs.find(n, f) : pcs.Reaches(Ch.owe(_, k, 1n+n, open, ChildRun.chr_attempt(n, f)))
          pcs.owed(f, k, n, open)
        case Some{d}:
          (ChildRun.Debt{k, n, f}, (None{}, (open, {==})))
    case ChildRun.SilentEnd{}:
      match cut:
        case None{}:
          (ChildRun.SilentEnd{}, (None{}, (open, {==})))
        case Some{d}:
          (ChildRun.SilentEnd{}, (None{}, (open, {==})))
    case ChildRun.Receipted{n, b}:
      match cut:
        case None{}:
          (ChildRun.Receipted{n, b}, (None{}, (open, {==})))
        case Some{d}:
          (ChildRun.Receipted{n, b}, (None{}, (open, {==})))

def pcs.next(n: Nat) -> {False{} == Nat.is_eq(n, 1n+n) : Bool}:
  match n:
    case 0n:
      {==}
    case 1n+p:
      pcs.next(p)

def pcs.consumed(+n: Nat, x: Ch.Fate) -> {ChildRun.chr_receipt(n, ChildRun.chr_placed(Some{x})) == Ch.Sub{1n+n, Ch.Fate.read(x)} <> ChildRun.chr_archive(n) : List<&2, Ch.Sub>}:
  match x:
    case Ch.Queued{}:
      {==}
    case Ch.Withdrawn{}:
      {==}
    case Ch.Placed{}:
      {==}
    case Ch.Read{}:
      {==}

def pcs.collected(b: Bool, +n: Nat, k: Ch.Report, cut: Maybe<&2, Bool>, open: Bool) -> pcs.Reaches(Ch.St{Ch.Owing{k, 1n+n}, cut, open, ChildRun.chr_receipt(n, b)}):
  match b:
    case False{}:
      (ChildRun.Debt{k, n, Some{Ch.Read{}}}, (cut, (open, {==})))
    case True{}:
      (ChildRun.Debt{k, n, Some{Ch.Placed{}}}, (cut, (open, {==})))

def pcs.read(+n: Nat, f: Maybe<&2, Ch.Fate>) -> {ChildRun.chr_receipt(n, ChildRun.chr_placed(f)) == Ch.read.sub(ChildRun.chr_attempt(n, f), 1n+n) : List<&2, Ch.Sub>}:
  match n:
    case 0n:
      match f:
        case None{}:
          {==}
        case Some{Ch.Queued{}}:
          {==}
        case Some{Ch.Withdrawn{}}:
          {==}
        case Some{Ch.Read{}}:
          {==}
        case Some{Ch.Placed{}}:
          {==}
    case 1n+p:
      match f:
        case None{}:
          %pcs.next(p) : {ChildRun.chr_receipt(1n+p, False{}) == Ch.read.at(_, 2n+p, Ch.Sub{1n+p, Ch.Withdrawn{}}, ChildRun.chr_archive(p)) : List<&2, Ch.Sub>}
          {==}
        case Some{+x}:
          %N.eq_refl_rev(2n+p) : {ChildRun.chr_receipt(1n+p, ChildRun.chr_placed(Some{x})) == Ch.read.at(_, 2n+p, Ch.Sub{2n+p, x}, ChildRun.chr_archive(1n+p)) : List<&2, Ch.Sub>}
          pcs.consumed(1n+p, x)

def pcs.frame(+l: ChildRun.ChrLedger, +cut: Maybe<&2, Bool>, +open: Bool) -> Ch.St:
  +s = ChildRun.chr_snapshot(l, None{}, True{})
  Ch.St{Ch.St.ph(s), cut, open, Ch.St.inbox(s)}

def pcs.unpack(+l: ChildRun.ChrLedger, +cut: Maybe<&2, Bool>, +open: Bool) -> {pcs.frame(l, cut, open) == ChildRun.chr_snapshot(l, cut, open) : Ch.St}:
  match l:
    case ChildRun.Monitoring{w}:
      {==}
    case ChildRun.Debt{k, n, f}:
      {==}
    case ChildRun.SilentEnd{}:
      {==}
    case ChildRun.Receipted{n, b}:
      {==}

def pcs.frame_reached(+l: ChildRun.ChrLedger, +cut: Maybe<&2, Bool>, +open: Bool) -> pcs.Reaches(pcs.frame(l, cut, open)):
  (l, (cut, (open, Equal.sym(Ch.St, pcs.frame(l, cut, open), ChildRun.chr_snapshot(l, cut, open), pcs.unpack(l, cut, open)))))

def pcs.step(e: Ch.Ev, +l: ChildRun.ChrLedger, +cut: Maybe<&2, Bool>, +open: Bool, +cfg: Ch.Cfg) -> pcs.Reaches(Ch.step(cfg, pcs.frame(l, cut, open), e)):
  match e:
    case Ch.Poll{+dt, +o}:
      %Equal.sym(Ch.St, pcs.frame(l, cut, open), ChildRun.chr_snapshot(l, cut, open), pcs.unpack(l, cut, open)) : pcs.Reaches(Ch.step(cfg, _, Ch.Poll{dt, o}))
      pcs.poll(l, cut, open, cfg, dt, o)
    case Ch.Deliver{m}:
      pcs.act(l, Ch.Place{m}, cut, open)
    case Ch.Withdraw{m}:
      pcs.act(l, Ch.Pull{m}, cut, open)
    case Ch.Abort{}:
      pcs.act(l, Ch.PullAll{}, cut, open)
    case Ch.Shut{}:
      pcs.act(l, Ch.PullAll{}, cut, False{})
    case Ch.Reopen{}:
      pcs.frame_reached(l, cut, True{})
    case Ch.Cut{d}:
      pcs.frame_reached(l, Ch.mark(cut, d), open)
    case Ch.Collect{}:
      match l:
        case ChildRun.Monitoring{w}:
          (ChildRun.Monitoring{w}, (cut, (open, {==})))
        case ChildRun.Debt{k, +n, +f}:
          %pcs.read(n, f) : pcs.Reaches(Ch.St{Ch.Owing{k, 1n+n}, cut, open, _})
          pcs.collected(ChildRun.chr_placed(f), n, k, cut, open)
        case ChildRun.SilentEnd{}:
          (ChildRun.SilentEnd{}, (cut, (open, {==})))
        case ChildRun.Receipted{n, b}:
          (ChildRun.Receipted{n, b}, (cut, (open, {==})))

def pcs.run(xs: List<&2, Ch.Ev>, +cfg: Ch.Cfg, +s: Ch.St, r: pcs.Reaches(s)) -> pcs.Reaches(Ch.run(xs, cfg, s)):
  match xs:
    case Nil{}:
      r
    case +e <> +t:
      (+l, (+cut, (+open, h))) = r
      %h : pcs.Reaches(Ch.run(t, cfg, Ch.step(cfg, _, e)))
      %pcs.unpack(l, cut, open) : pcs.Reaches(Ch.run(t, cfg, Ch.step(cfg, _, e)))
      pcs.run(t, cfg, Ch.step(cfg, pcs.frame(l, cut, open), e), pcs.step(e, l, cut, open, cfg))

def pcs.fixed(l: ChildRun.ChrLedger, d: Bool, +a: Ch.Act) -> {ChildRun.chr_final(l, d) == Ch.act(ChildRun.chr_final(l, d), a) : List<&2, Ch.Sub>}:
  match l:
    case ChildRun.Monitoring{w}:
      match d:
        case True{}:
          {==}
        case False{}:
          {==}
    case ChildRun.Debt{k, n, f}:
      pcs.receipt_act(ChildRun.chr_placed(f), n, a)
    case ChildRun.SilentEnd{}:
      {==}
    case ChildRun.Receipted{n, b}:
      pcs.receipt_act(b, n, a)

def pcs.Stale(+cfg: Ch.Cfg, +later: List<&2, Ch.Ev>, +cut: Maybe<&2, Bool>, +open: Bool, +xs: List<&2, Ch.Sub>, expected: List<&2, Ch.Sub>) -> Type:
  +s = Ch.run(later, cfg, Ch.St{Ch.Ended{}, cut, open, xs})
  {Ch.St.ph(s) == Ch.Ended{} : Ch.Ph} & {Ch.St.inbox(s) == expected : List<&2, Ch.Sub>}

def pcs.same(+cfg: Ch.Cfg, +later: List<&2, Ch.Ev>, +cut: Maybe<&2, Bool>, +open: Bool, +l: ChildRun.ChrLedger, +d: Bool, +a: Ch.Act, ih: pcs.Stale(cfg, later, cut, open, ChildRun.chr_final(l, d), ChildRun.chr_final(l, d))) -> pcs.Stale(cfg, later, cut, open, Ch.act(ChildRun.chr_final(l, d), a), ChildRun.chr_final(l, d)):
  %pcs.fixed(l, d, a) : pcs.Stale(cfg, later, cut, open, _, ChildRun.chr_final(l, d))
  ih

def pcs.stale(later: List<&2, Ch.Ev>, +cfg: Ch.Cfg, +cut: Maybe<&2, Bool>, +open: Bool, +l: ChildRun.ChrLedger, +d: Bool) -> pcs.Stale(cfg, later, cut, open, ChildRun.chr_final(l, d), ChildRun.chr_final(l, d)):
  match later:
    case Nil{}:
      ({==}, {==})
    case e <> +t:
      match e:
        case Ch.Poll{dt, o}:
          match cut:
            case None{}:
              pcs.stale(t, cfg, None{}, open, l, d)
            case Some{b}:
              pcs.stale(t, cfg, None{}, open, l, d)
        case Ch.Deliver{m}:
          pcs.same(cfg, t, cut, open, l, d, Ch.Place{m}, pcs.stale(t, cfg, cut, open, l, d))
        case Ch.Withdraw{m}:
          pcs.same(cfg, t, cut, open, l, d, Ch.Pull{m}, pcs.stale(t, cfg, cut, open, l, d))
        case Ch.Abort{}:
          pcs.same(cfg, t, cut, open, l, d, Ch.PullAll{}, pcs.stale(t, cfg, cut, open, l, d))
        case Ch.Shut{}:
          pcs.same(cfg, t, cut, False{}, l, d, Ch.PullAll{}, pcs.stale(t, cfg, cut, False{}, l, d))
        case Ch.Reopen{}:
          pcs.stale(t, cfg, cut, True{}, l, d)
        case Ch.Cut{b}:
          pcs.stale(t, cfg, Ch.mark(cut, b), open, l, d)
        case Ch.Collect{}:
          pcs.stale(t, cfg, cut, open, l, d)

def pcs.ack(b: Bool, +n: Nat, k: Ch.Report, +open: Bool) -> {Ch.St{Ch.Ended{}, None{}, open, ChildRun.chr_receipt(n, b)} == Ch.owe(Ch.fate(ChildRun.chr_receipt(n, b), 1n+n), k, 1n+n, open, ChildRun.chr_receipt(n, b)) : Ch.St}:
  match b:
    case False{}:
      %pcs.find(n, Some{Ch.Read{}}) : {Ch.St{Ch.Ended{}, None{}, open, ChildRun.chr_receipt(n, False{})} == Ch.owe(_, k, 1n+n, open, ChildRun.chr_receipt(n, False{})) : Ch.St}
      {==}
    case True{}:
      %pcs.find(n, Some{Ch.Placed{}}) : {Ch.St{Ch.Ended{}, None{}, open, ChildRun.chr_receipt(n, True{})} == Ch.owe(_, k, 1n+n, open, ChildRun.chr_receipt(n, True{})) : Ch.St}
      {==}

def pcs.debt(+cfg: Ch.Cfg, +k: Ch.Report, +n: Nat, +f: Maybe<&2, Ch.Fate>, +d: Bool, +open: Bool, +dt: Nat, +o: Ch.Obs, +later: List<&2, Ch.Ev>) -> ChildRun.chr_close(cfg, ChildRun.chr_snapshot(ChildRun.Debt{k, n, f}, None{}, open), ChildRun.Debt{k, n, f}, d, open, dt, o, later):
  +b = ChildRun.chr_placed(f)
  +xs = ChildRun.chr_receipt(n, b)
  +p = {Ch.Owing{k, 1n+n} : Ch.Ph}
  %pcs.read(n, f) : {ChildRun.chr_snapshot(ChildRun.Debt{k, n, f}, None{}, open) == Ch.St{p, None{}, open, ChildRun.chr_attempt(n, f)} : Ch.St} & {Ch.St{p, None{}, open, _} == Ch.St{p, None{}, open, xs} : Ch.St} & ChildRun.chr_sealed(cfg, Ch.step(cfg, Ch.St{p, None{}, open, _}, Ch.Poll{dt, o}), later, open, xs)
  %pcs.ack(b, n, k, open) : {ChildRun.chr_snapshot(ChildRun.Debt{k, n, f}, None{}, open) == Ch.St{p, None{}, open, ChildRun.chr_attempt(n, f)} : Ch.St} & {Ch.St{p, None{}, open, xs} == Ch.St{p, None{}, open, xs} : Ch.St} & ChildRun.chr_sealed(cfg, _, later, open, xs)
  ({==}, ({==}, ({==}, pcs.stale(later, cfg, None{}, open, ChildRun.Debt{k, n, f}, d))))

def pcs.mark(+ph: Ch.Ph, cut: Maybe<&2, Bool>, +del: Bool, +open: Bool, +xs: List<&2, Ch.Sub>, +cfg: Ch.Cfg, dt: Nat, o: Ch.Obs) -> {Ch.St{Ch.cut.ph(ph, Bool.or(ChildRun.chr_deletes(cut), del)), None{}, open, xs} == Ch.run([Ch.Cut{del}, Ch.Poll{dt, o}], cfg, Ch.St{ph, cut, open, xs}) : Ch.St}:
  match cut:
    case None{}:
      {==}
    case Some{b}:
      {==}

def pcs.close(+l: ChildRun.ChrLedger, +cfg: Ch.Cfg, +d: Bool, +open: Bool, +ack: Nat, +reply: Ch.Obs, +later: List<&2, Ch.Ev>) -> ChildRun.chr_close(cfg, Ch.St{Ch.cut.ph(Ch.St.ph(ChildRun.chr_snapshot(l, None{}, True{})), d), None{}, open, Ch.St.inbox(ChildRun.chr_snapshot(l, None{}, True{}))}, l, d, open, ack, reply, later):
  match l:
    case ChildRun.Monitoring{w}:
      match d:
        case True{}:
          pcs.debt(cfg, Ch.Cancelled{}, 0n, None{}, True{}, open, ack, reply, later)
        case False{}:
          ({==}, ({==}, ({==}, pcs.stale(later, cfg, None{}, open, ChildRun.SilentEnd{}, False{}))))
    case ChildRun.Debt{k, n, f}:
      pcs.debt(cfg, k, n, f, d, open, ack, reply, later)
    case ChildRun.SilentEnd{}:
      ({==}, ({==}, ({==}, pcs.stale(later, cfg, None{}, open, ChildRun.SilentEnd{}, d))))
    case ChildRun.Receipted{n, b}:
      ({==}, ({==}, ({==}, pcs.stale(later, cfg, None{}, open, ChildRun.Receipted{n, b}, d))))

def pcs.delivered(b: Bool, +n: Nat) -> ChildRun.chr_no_resubmit(ChildRun.chr_receipt(n, b)):
  match b:
    case False{}:
      h => Entry.child_entry_answers_spelled(FCh.AskMove{Some{Ch.Read{}}, 1n+n}, h)
    case True{}:
      h => Entry.child_entry_answers_spelled(FCh.AskMove{Some{Ch.Placed{}}, 1n+n}, h)

def pcs.no_resubmit(l: ChildRun.ChrLedger, d: Bool) -> ChildRun.chr_no_resubmit(ChildRun.chr_final(l, d)):
  match l:
    case ChildRun.Monitoring{w}:
      match d:
        case True{}:
          pcs.delivered(False{}, 0n)
        case False{}:
          Unit{}
    case ChildRun.Debt{k, n, f}:
      pcs.delivered(ChildRun.chr_placed(f), n)
    case ChildRun.SilentEnd{}:
      Unit{}
    case ChildRun.Receipted{n, b}:
      pcs.delivered(b, n)

def pcs.wire(+l: ChildRun.ChrLedger, +d: Bool) -> @fits:{Entry.wire_ph_fits(Ch.St.ph(ChildRun.chr_snapshot(l, None{}, True{}))) == True{} : Bool} -> {FCh.ffi(Entry.ch_spell_req(FCh.AskAbort{Ch.St.ph(ChildRun.chr_snapshot(l, None{}, True{})), d}, "")) == Entry.ch_spell_ph(ChildRun.chr_due(l, d), "") : String}:
  match l:
    case ChildRun.Monitoring{w}:
      match d:
        case True{}:
          h => Entry.child_entry_answers_spelled(FCh.AskAbort{Ch.Watching{w}, True{}}, h)
        case False{}:
          h => Entry.child_entry_answers_spelled(FCh.AskAbort{Ch.Watching{w}, False{}}, h)
    case ChildRun.Debt{k, n, f}:
      h => Entry.child_entry_answers_spelled(FCh.AskAbort{Ch.Owing{k, 1n+n}, d}, h)
    case ChildRun.SilentEnd{}:
      h => Entry.child_entry_answers_spelled(FCh.AskAbort{Ch.Ended{}, d}, h)
    case ChildRun.Receipted{n, b}:
      h => Entry.child_entry_answers_spelled(FCh.AskAbort{Ch.Ended{}, d}, h)

def pcs.finish(+l: ChildRun.ChrLedger, +cut: Maybe<&2, Bool>, +open: Bool, +cfg: Ch.Cfg, +del: Bool, +dt: Nat, +o: Ch.Obs, +ack: Nat, +reply: Ch.Obs, +later: List<&2, Ch.Ev>) -> ChildRun.chr_safety(cfg, pcs.frame(l, cut, open), del, dt, o, ack, reply, later):
  +s = ChildRun.chr_snapshot(l, None{}, True{})
  +d = Bool.or(ChildRun.chr_deletes(cut), del)
  close = {(%pcs.mark(Ch.St.ph(s), cut, del, open, Ch.St.inbox(s), cfg, dt, o) : ChildRun.chr_close(cfg, _, l, d, open, ack, reply, later); pcs.close(l, cfg, d, open, ack, reply, later)) : ChildRun.chr_close(cfg, Ch.run([Ch.Cut{del}, Ch.Poll{dt, o}], cfg, pcs.frame(l, cut, open)), l, d, open, ack, reply, later)}
  (l, (pcs.unpack(l, cut, open), (close, (pcs.no_resubmit(l, d), pcs.wire(l, d)))))

def pcs.safe(+cfg: Ch.Cfg, +s: Ch.St, r: pcs.Reaches(s), del: Bool, dt: Nat, obs: Ch.Obs, ack: Nat, reply: Ch.Obs, later: List<&2, Ch.Ev>) -> ChildRun.chr_safety(cfg, s, del, dt, obs, ack, reply, later):
  (+l, (+cut, (+open, h))) = r
  %h : ChildRun.chr_safety(cfg, _, del, dt, obs, ack, reply, later)
  %pcs.unpack(l, cut, open) : ChildRun.chr_safety(cfg, _, del, dt, obs, ack, reply, later)
  pcs.finish(l, cut, open, cfg, del, dt, obs, ack, reply, later)

def ChildRun.child_settlement_safety(cfg, prefix, del, dt, obs, ack, reply, later):
  pcs.safe(cfg, Ch.run(prefix, cfg, Ch.St.init(cfg)), pcs.run(prefix, cfg, Ch.St.init(cfg), (ChildRun.Monitoring{Ch.W.fresh(cfg, None{})}, (None{}, (True{}, {==})))), del, dt, obs, ack, reply, later)
