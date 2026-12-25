import Base
import ../bend/staging.bend as Sg
import ../bend/listing.bend as Ls
import ../bend/ffi_staging.bend as FSg
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law sweep_never_live:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +k: Sg.Sort
  for +s: Bool
  for +o: Bool
  for +post: List<&2, Sg.Node>
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, k, True{}, s, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>}

law sweep_never_young:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +k: Sg.Sort
  for +h: Bool
  for +o: Bool
  for +post: List<&2, Sg.Node>
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, k, h, False{}, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>}

law sweep_stays_out:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +k: Sg.Sort
  for +h: Bool
  for +s: Bool
  for +post: List<&2, Sg.Node>
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, k, h, s, False{}} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>}

law sweep_reaches_every_depth:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +k: Sg.Sort
  for +post: List<&2, Sg.Node>
  for sw: {Sg.Sort.swept(k) == True{} : Bool}
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, k, False{}, True{}, True{}} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.Node{i, k, False{}, True{}, True{}} <> Sg.sweep(post)) : List<&2, Sg.Node>}

law list_one_location:
  for +es: List<&2, Sg.Ent>
  for +n: Nat
  {Bool.and(Sg.mem(n, Sg.durables(es)), Sg.mem(n, Sg.legacies(es, es))) == False{} : Bool}

law list_import_lists_storage:
  for +es: List<&2, Sg.Ent>
  for +s: Nat
  {Sg.mem(s, Sg.durables(Sg.imported(s, es))) == True{} : Bool}

law list_import_keeps_others:
  for +es: List<&2, Sg.Ent>
  for +s: Nat
  for +n: Nat
  for ne: {Nat.is_eq(s, n) == False{} : Bool}
  {Sg.mem(n, Sg.listing(Sg.imported(s, es))) == Sg.mem(n, Sg.listing(es)) : Bool}

law sweep_never_other_sort:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +h: Bool
  for +s: Bool
  for +o: Bool
  for +post: List<&2, Sg.Node>
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Store{}, h, s, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>} & {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Plain{}, h, s, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>} & {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Other{}, h, s, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>} & {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Lock{True{}}, h, s, o} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.sweep(post)) : List<&2, Sg.Node>}

law sweep_takes_leftover_sorts:
  for +pre: List<&2, Sg.Node>
  for +i: Nat
  for +post: List<&2, Sg.Node>
  {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Leftover{}, False{}, True{}, True{}} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.Node{i, Sg.Leftover{}, False{}, True{}, True{}} <> Sg.sweep(post)) : List<&2, Sg.Node>} & {Sg.sweep(List.append(&2, Sg.Node, pre, Sg.Node{i, Sg.Lock{False{}}, False{}, True{}, True{}} <> post)) == List.append(&2, Sg.Node, Sg.sweep(pre), Sg.Node{i, Sg.Lock{False{}}, False{}, True{}, True{}} <> Sg.sweep(post)) : List<&2, Sg.Node>} & {Sg.sweep(Nil{}) == Nil{} : List<&2, Sg.Node>}

def sp_in(+c: Char, cs: String) -> Bool:
  match cs:
    case SNil{}:
      False{}
    case SCon{x, t}:
      Bool.or(Char.is_eq(c, x), sp_in(c, t))

def sp_hexn(n: Nat, s: String) -> Bool:
  match n:
    case 0n:
      String.is_empty(s)
    case 1n+k:
      match s:
        case SNil{}:
          False{}
        case SCon{c, t}:
          Bool.and(sp_in(c, "0123456789abcdef"), sp_hexn(k, t))

type SpLab is Data:
  SpImport{}
  SpFork{}
  SpDeleted{}

def sp_label(l: SpLab) -> String:
  match l:
    case SpImport{}:
      "import"
    case SpFork{}:
      "fork"
    case SpDeleted{}:
      "deleted"

def sp_mint(t: String, l: SpLab, id: String) -> String:
  SCon{'.', String.append(t, SCon{'.', String.append(sp_label(l), SCon{'-', id})})}

def sp_descend(m: Sg.Met) -> Bool:
  match m:
    case Sg.MKeep{}:
      False{}
    case Sg.MDescend{}:
      True{}
    case Sg.MLeftover{}:
      False{}
    case Sg.MOrphan{}:
      False{}

def sp_descends(ms: List<&2, Sg.Met>) -> List<&2, Bool>:
  match ms:
    case Nil{}:
      Nil{}
    case m <> rest:
      sp_descend(m) <> sp_descends(rest)

def sp_time_le.by(c: Cmp, +an: Nat, +bn: Nat) -> Bool:
  match c:
    case LT{}:
      True{}
    case EQ{}:
      Nat.is_le(an, bn)
    case GT{}:
      False{}

def sp_time_le(a: Sg.Time, b: Sg.Time) -> Bool:
  match a:
    case Sg.Time{asec, an}:
      match b:
        case Sg.Time{bsec, bn}:
          sp_time_le.by(Nat.cmp(asec, bsec), an, bn)

def sp_day_after(t: Sg.Time) -> Sg.Time:
  match t:
    case Sg.Time{ts, tn}:
      Sg.Time{Nat.add(ts, 86400n), tn}

def sp_old(+now: Sg.Time, t: Sg.Time) -> Bool:
  sp_time_le(sp_day_after(t), now)

def sp_all_old(+now: Sg.Time, ts: List<&2, Sg.Time>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> rest:
      Bool.and(sp_old(now, t), sp_all_old(now, rest))

def sp_removes(p: Sg.Plan) -> Bool:
  match p:
    case Sg.PKeep{}:
      False{}
    case Sg.PRmDir{}:
      True{}
    case Sg.PRmDirLock{}:
      True{}
    case Sg.PRmFile{}:
      True{}

def sp_sort(c: Sg.Cand) -> Sg.Sort:
  match c:
    case Sg.CDir{}:
      Sg.Leftover{}
    case Sg.CLock{}:
      Sg.Lock{False{}}

def sp_held(l: Sg.Lock) -> Bool:
  match l:
    case Sg.LHeld{}:
      True{}
    case Sg.LFree{}:
      False{}
    case Sg.LAbsent{}:
      False{}

def sp_probed(c: Sg.Cand, l: Sg.Lock) -> Bool:
  match c:
    case Sg.CDir{}:
      True{}
    case Sg.CLock{}:
      match l:
        case Sg.LHeld{}:
          True{}
        case Sg.LFree{}:
          True{}
        case Sg.LAbsent{}:
          False{}

def sp_w_name(n: Sg.Name, rest: String) -> String:
  match n:
    case Sg.Utf{s}:
      Wr.put_nat(0n, Wr.put_str(s, rest))
    case Sg.Raw{}:
      Wr.put_nat(1n, rest)

def sp_w_form(k: Sg.Form, rest: String) -> String:
  match k:
    case Sg.KDir{m}:
      Wr.put_nat(0n, Wr.put_bool(m, rest))
    case Sg.KFile{}:
      Wr.put_nat(1n, rest)
    case Sg.KOther{}:
      Wr.put_nat(2n, rest)

def sp_w_seen(e: Sg.Seen, rest: String) -> String:
  match e:
    case Sg.Seen{n, k}:
      sp_w_name(n, sp_w_form(k, rest))

def sp_w_time(t: Sg.Time, rest: String) -> String:
  match t:
    case Sg.Time{s, n}:
      Wr.put_nat(s, Wr.put_nat(n, rest))

def sp_w_cwd(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{s}:
      Wr.put_nat(1n, Wr.put_str(s, rest))

def sp_w_obs(o: Ls.Obs, rest: String) -> String:
  match o:
    case Ls.Obs{e, c, ts}:
      sp_w_seen(e, sp_w_cwd(c, Wr.put_list(~Sg.Time, ~sp_w_time, ts, rest)))

def sp_w_cand(c: Sg.Cand, rest: String) -> String:
  match c:
    case Sg.CDir{}:
      Wr.put_nat(0n, rest)
    case Sg.CLock{}:
      Wr.put_nat(1n, rest)

def sp_w_lock(l: Sg.Lock, rest: String) -> String:
  match l:
    case Sg.LHeld{}:
      Wr.put_nat(0n, rest)
    case Sg.LFree{}:
      Wr.put_nat(1n, rest)
    case Sg.LAbsent{}:
      Wr.put_nat(2n, rest)

def sp_w_req(r: FSg.Req, rest: String) -> String:
  match r:
    case FSg.Publish{b}:
      Wr.put_nat(0n, Wr.put_bool(b, rest))
    case FSg.Meet{es}:
      Wr.put_nat(1n, Wr.put_list(~Sg.Seen, ~sp_w_seen, es, rest))
    case FSg.Judge{c, l, now, own, inner}:
      Wr.put_nat(2n, sp_w_cand(c, sp_w_lock(l, sp_w_time(now, sp_w_time(own, Wr.put_list(~Sg.Time, ~sp_w_time, inner, rest))))))
    case FSg.Scan{es}:
      Wr.put_nat(3n, Wr.put_list(~Sg.Seen, ~sp_w_seen, es, rest))
    case FSg.Rows{os}:
      Wr.put_nat(4n, Wr.put_list(~Ls.Obs, ~sp_w_obs, os, rest))

def sp_w_verdict(v: Sg.Verdict, rest: String) -> String:
  match v:
    case Sg.Moved{}:
      Wr.put_nat(0n, rest)
    case Sg.Taken{}:
      Wr.put_nat(1n, rest)

def sp_w_met(m: Sg.Met, rest: String) -> String:
  match m:
    case Sg.MKeep{}:
      Wr.put_nat(0n, rest)
    case Sg.MDescend{}:
      Wr.put_nat(1n, rest)
    case Sg.MLeftover{}:
      Wr.put_nat(2n, rest)
    case Sg.MOrphan{}:
      Wr.put_nat(3n, rest)

def sp_w_plan(p: Sg.Plan, rest: String) -> String:
  match p:
    case Sg.PKeep{}:
      Wr.put_nat(0n, rest)
    case Sg.PRmDir{}:
      Wr.put_nat(1n, rest)
    case Sg.PRmDirLock{}:
      Wr.put_nat(2n, rest)
    case Sg.PRmFile{}:
      Wr.put_nat(3n, rest)

def sp_w_pick(p: Ls.Pick, rest: String) -> String:
  match p:
    case Ls.PSkip{}:
      Wr.put_nat(0n, rest)
    case Ls.PStore{s}:
      Wr.put_nat(1n, Wr.put_str(s, rest))
    case Ls.PLegacy{s}:
      Wr.put_nat(2n, Wr.put_str(s, rest))

def sp_w_row(r: Ls.Row, rest: String) -> String:
  match r:
    case Ls.Row{i, p, t}:
      Wr.put_nat(i, sp_w_pick(p, sp_w_time(t, rest)))

def sp_w_reply(r: FSg.Req) -> String:
  match r:
    case FSg.Publish{b}:
      sp_w_verdict(Sg.settle(b), "")
    case FSg.Meet{es}:
      Wr.put_list(~Sg.Met, ~sp_w_met, Sg.meet(es), "")
    case FSg.Judge{c, l, now, own, inner}:
      sp_w_plan(Sg.judge(c, l, now, own, inner), "")
    case FSg.Scan{es}:
      Wr.put_list(~Ls.Pick, ~sp_w_pick, Ls.scan(es), "")
    case FSg.Rows{os}:
      Wr.put_list(~Ls.Row, ~sp_w_row, Ls.rows(os), "")

def sp_fit_str(+s: String) -> Bool:
  LawsBase.wire_fits(String.length(s))

def sp_fit_seen(e: Sg.Seen) -> Bool:
  match e:
    case Sg.Seen{n, k}:
      match n:
        case Sg.Utf{s}:
          sp_fit_str(s)
        case Sg.Raw{}:
          True{}

def sp_fit_seens.all(es: List<&2, Sg.Seen>) -> Bool:
  match es:
    case Nil{}:
      True{}
    case e <> rest:
      Bool.and(sp_fit_seen(e), sp_fit_seens.all(rest))

def sp_fit_seens(+es: List<&2, Sg.Seen>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Sg.Seen, es)), sp_fit_seens.all(es))

def sp_fit_time(t: Sg.Time) -> Bool:
  match t:
    case Sg.Time{s, n}:
      Bool.and(LawsBase.wire_fits(s), LawsBase.wire_fits(n))

def sp_fit_times.all(ts: List<&2, Sg.Time>) -> Bool:
  match ts:
    case Nil{}:
      True{}
    case t <> rest:
      Bool.and(sp_fit_time(t), sp_fit_times.all(rest))

def sp_fit_times(+ts: List<&2, Sg.Time>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Sg.Time, ts)), sp_fit_times.all(ts))

def sp_fit_cwd(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{s}:
      sp_fit_str(s)

def sp_fit_obs(o: Ls.Obs) -> Bool:
  match o:
    case Ls.Obs{e, c, ts}:
      Bool.and(sp_fit_seen(e), Bool.and(sp_fit_cwd(c), sp_fit_times(ts)))

def sp_fit_obss.all(os: List<&2, Ls.Obs>) -> Bool:
  match os:
    case Nil{}:
      True{}
    case o <> rest:
      Bool.and(sp_fit_obs(o), sp_fit_obss.all(rest))

def sp_fit_obss(+os: List<&2, Ls.Obs>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Ls.Obs, os)), sp_fit_obss.all(os))

def sp_fit_req(r: FSg.Req) -> Bool:
  match r:
    case FSg.Publish{b}:
      True{}
    case FSg.Meet{es}:
      sp_fit_seens(es)
    case FSg.Judge{c, l, now, own, inner}:
      Bool.and(sp_fit_time(now), Bool.and(sp_fit_time(own), sp_fit_times(inner)))
    case FSg.Scan{es}:
      sp_fit_seens(es)
    case FSg.Rows{os}:
      sp_fit_obss(os)

law meet_leftover_minted:
  for +es: List<&2, Sg.Seen>
  for +k: Nat
  for judged: {List.get(&2, Sg.Met, Sg.meet(es), k) == Some{Sg.MLeftover{}} : Maybe<&2, Sg.Met>}
  exs t: String
  exs l: SpLab
  exs id: String
  exs m: Bool
  {List.get(&2, Sg.Seen, es, k) == Some{Sg.Seen{Sg.Utf{sp_mint(t, l, id)}, Sg.KDir{m}}} : Maybe<&2, Sg.Seen>} & {String.is_empty(t) == False{} : Bool} & {sp_hexn(32n, id) == True{} : Bool}

law meet_orphan_minted:
  for +es: List<&2, Sg.Seen>
  for +k: Nat
  for judged: {List.get(&2, Sg.Met, Sg.meet(es), k) == Some{Sg.MOrphan{}} : Maybe<&2, Sg.Met>}
  exs t: String
  exs l: SpLab
  exs id: String
  {List.get(&2, Sg.Seen, es, k) == Some{Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}}} : Maybe<&2, Sg.Seen>} & {String.is_empty(t) == False{} : Bool} & {sp_hexn(32n, id) == True{} : Bool} & {LawsBase.text_has_name(sp_mint(t, l, id), es) == False{} : Bool}

law meet_minted_anywhere:
  for +pre: List<&2, Sg.Seen>
  for +post: List<&2, Sg.Seen>
  for +t: String
  for +l: SpLab
  for +id: String
  for +m: Bool
  for full: {String.is_empty(t) == False{} : Bool}
  for u: {sp_hexn(32n, id) == True{} : Bool}
  {List.get(&2, Sg.Met, Sg.meet(List.append(&2, Sg.Seen, pre, Sg.Seen{Sg.Utf{sp_mint(t, l, id)}, Sg.KDir{m}} <> post)), List.length(&2, Sg.Seen, pre)) == Some{Sg.MLeftover{}} : Maybe<&2, Sg.Met>}

law meet_orphan_anywhere:
  for +pre: List<&2, Sg.Seen>
  for +post: List<&2, Sg.Seen>
  for +t: String
  for +l: SpLab
  for +id: String
  for full: {String.is_empty(t) == False{} : Bool}
  for u: {sp_hexn(32n, id) == True{} : Bool}
  for gone: {LawsBase.text_has_name(sp_mint(t, l, id), List.append(&2, Sg.Seen, pre, Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}} <> post)) == False{} : Bool}
  {List.get(&2, Sg.Met, Sg.meet(List.append(&2, Sg.Seen, pre, Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}} <> post)), List.length(&2, Sg.Seen, pre)) == Some{Sg.MOrphan{}} : Maybe<&2, Sg.Met>}

law meet_lock_beside_kept:
  for +pre: List<&2, Sg.Seen>
  for +post: List<&2, Sg.Seen>
  for +t: String
  for +l: SpLab
  for +id: String
  for there: {LawsBase.text_has_name(sp_mint(t, l, id), List.append(&2, Sg.Seen, pre, Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}} <> post)) == True{} : Bool}
  {List.get(&2, Sg.Met, Sg.meet(List.append(&2, Sg.Seen, pre, Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}} <> post)), List.length(&2, Sg.Seen, pre)) == Some{Sg.MKeep{}} : Maybe<&2, Sg.Met>}

law meet_minted_leftover:
  for +t: String
  for +l: SpLab
  for +id: String
  for +m: Bool
  for full: {String.is_empty(t) == False{} : Bool}
  for u: {sp_hexn(32n, id) == True{} : Bool}
  {Sg.meet([Sg.Seen{Sg.Utf{sp_mint(t, l, id)}, Sg.KDir{m}}]) == [Sg.MLeftover{}] : List<&2, Sg.Met>}

law meet_minted_orphan:
  for +t: String
  for +l: SpLab
  for +id: String
  for +m: Bool
  for full: {String.is_empty(t) == False{} : Bool}
  for u: {sp_hexn(32n, id) == True{} : Bool}
  {Sg.meet([Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}}]) == [Sg.MOrphan{}] : List<&2, Sg.Met>} & {Sg.meet([Sg.Seen{Sg.Utf{String.append(sp_mint(t, l, id), ".lock")}, Sg.KFile{}}, Sg.Seen{Sg.Utf{sp_mint(t, l, id)}, Sg.KDir{m}}]) == [Sg.MKeep{}, Sg.MLeftover{}] : List<&2, Sg.Met>}

law meet_names_example:
  {Sg.meet([Sg.Seen{Sg.Utf{".s1.import-0123456789abcdef0123456789abcdef"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{".s12.deleted-0123456789abcdef0123456789abcdef"}, Sg.KDir{True{}}}, Sg.Seen{Sg.Utf{"session-1"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{"s2"}, Sg.KDir{True{}}}, Sg.Seen{Sg.Utf{".s3.fork-0123456789abcdef0123456789abcdef.lock"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{".s1.import-0123456789abcdef0123456789abcdef.lock"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{".s6.import-not-a-uuid"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{".s7.export-0123456789abcdef0123456789abcdef"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{"s8.import-0123456789abcdef0123456789abcdef"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{"..import-0123456789abcdef0123456789abcdef"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{".s9.fork-0123456789ABCDEF0123456789ABCDEF"}, Sg.KDir{False{}}}, Sg.Seen{Sg.Utf{".s10.import-0123456789abcdef0123456789abcdef"}, Sg.KFile{}}, Sg.Seen{Sg.Utf{".s11.fork-0123456789abcdef0123456789abcdef"}, Sg.KOther{}}, Sg.Seen{Sg.Raw{}, Sg.KDir{False{}}}, Sg.Seen{Sg.Raw{}, Sg.KDir{True{}}}]) == [Sg.MLeftover{}, Sg.MLeftover{}, Sg.MDescend{}, Sg.MKeep{}, Sg.MOrphan{}, Sg.MKeep{}, Sg.MDescend{}, Sg.MDescend{}, Sg.MDescend{}, Sg.MDescend{}, Sg.MDescend{}, Sg.MKeep{}, Sg.MKeep{}, Sg.MDescend{}, Sg.MKeep{}] : List<&2, Sg.Met>}

def sp_open_dir(e: Sg.Seen) -> Bool:
  match e:
    case Sg.Seen{n, k}:
      match k:
        case Sg.KDir{main}:
          Bool.not(main)
        case Sg.KFile{}:
          False{}
        case Sg.KOther{}:
          False{}

def sp_leftover(m: Sg.Met) -> Bool:
  match m:
    case Sg.MLeftover{}:
      True{}
    case Sg.MKeep{}:
      False{}
    case Sg.MDescend{}:
      False{}
    case Sg.MOrphan{}:
      False{}

def sp_enters(es: List<&2, Sg.Seen>, ms: List<&2, Sg.Met>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> er:
      match ms:
        case Nil{}:
          Nil{}
        case m <> mr:
          Bool.and(sp_open_dir(e), Bool.not(sp_leftover(m))) <> sp_enters(er, mr)

law sweep_stays_out_real:
  for +es: List<&2, Sg.Seen>
  {sp_descends(Sg.meet(es)) == sp_enters(es, Sg.meet(es)) : List<&2, Bool>}

law judge_gone_lock_kept:
  for +now: Sg.Time
  for +own: Sg.Time
  for +inner: List<&2, Sg.Time>
  {Sg.judge(Sg.CLock{}, Sg.LAbsent{}, now, own, inner) == Sg.PKeep{} : Sg.Plan}

law sweep_never_live_real:
  for +c: Sg.Cand
  for +now: Sg.Time
  for +own: Sg.Time
  for +inner: List<&2, Sg.Time>
  {Sg.judge(c, Sg.LHeld{}, now, own, inner) == Sg.PKeep{} : Sg.Plan}

law sweep_never_young_real:
  for +c: Sg.Cand
  for +l: Sg.Lock
  for +now: Sg.Time
  for +own: Sg.Time
  for +inner: List<&2, Sg.Time>
  for young: {sp_all_old(now, own <> inner) == False{} : Bool}
  {Sg.judge(c, l, now, own, inner) == Sg.PKeep{} : Sg.Plan}

law sweep_takes_stale_free_real:
  for +now: Sg.Time
  for +own: Sg.Time
  for +inner: List<&2, Sg.Time>
  for old: {sp_all_old(now, own <> inner) == True{} : Bool}
  {Sg.judge(Sg.CDir{}, Sg.LFree{}, now, own, inner) == Sg.PRmDirLock{} : Sg.Plan} & {Sg.judge(Sg.CDir{}, Sg.LAbsent{}, now, own, inner) == Sg.PRmDir{} : Sg.Plan} & {Sg.judge(Sg.CLock{}, Sg.LFree{}, now, own, inner) == Sg.PRmFile{} : Sg.Plan}

law judge_refines:
  for +i: Nat
  for +c: Sg.Cand
  for +l: Sg.Lock
  for +now: Sg.Time
  for +own: Sg.Time
  for +inner: List<&2, Sg.Time>
  for probed: {sp_probed(c, l) == True{} : Bool}
  {Sg.removes(Sg.Node{i, sp_sort(c), sp_held(l), sp_all_old(now, own <> inner), True{}}) == sp_removes(Sg.judge(c, l, now, own, inner)) : Bool}

law judge_day_example:
  {Sg.judge(Sg.CDir{}, Sg.LFree{}, Sg.Time{200000n, 5n}, Sg.Time{113600n, 5n}, []) == Sg.PRmDirLock{} : Sg.Plan} & {Sg.judge(Sg.CDir{}, Sg.LFree{}, Sg.Time{200000n, 4n}, Sg.Time{113600n, 5n}, []) == Sg.PKeep{} : Sg.Plan}

law staging_entry_answers:
  for +r: FSg.Req
  for h: {sp_fit_req(r) == True{} : Bool}
  {FSg.ffi(sp_w_req(r, "")) == sp_w_reply(r) : String}

law staging_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FSg.ffi(s)) == False{} : Bool}
  exs r: FSg.Req
  {s == sp_w_req(r, "") : String} & {sp_fit_req(r) == True{} : Bool}

law staging_entry_left_over_spelled:
  for +r: FSg.Req
  for h: {sp_fit_req(r) == True{} : Bool}
  for +c: Char
  for +t: String
  {FSg.ffi(sp_w_req(r, SCon{c, t})) == Wr.err("staging: input left over") : String}

law staging_entry_malformed_unless_request:
  for +s: String
  for other: {String.eq(FSg.ffi(s), Wr.err("staging: malformed request")) == False{} : Bool}
  exs r: FSg.Req
  exs rest: String
  {(s, sp_fit_req(r)) == (sp_w_req(r, rest), True{}) : String & Bool}

law staging_entry_errors_example:
  {[FSg.ffi("5,"), FSg.ffi("0,TX")] == [Wr.err("staging: malformed request"), Wr.err("staging: input left over")] : List<&2, String>}

law staging_entry_example:
  {FSg.ffi("0,T") == "1," : String} & {FSg.ffi("0,F") == "0," : String} & {FSg.ffi("1,2,0,43,.s1.import-0123456789abcdef0123456789abcdef0,F0,9,session-10,F") == "2,2,1," : String} & {FSg.ffi("2,0,1,200000,0,113600,0,1,50000,0,") == "2," : String} & {FSg.ffi("3,2,0,9,durable-10,T0,14,legacy-1.jsonl1,") == "2,1,9,durable-12,8,legacy-1" : String} & {FSg.ffi("4,1,0,1,a0,T1,2,/p1,30,5,") == "1,0,1,1,a30,5," : String}

law publish_never_overwrites:
  for +s: Nat
  for +t: Nat
  for +es: List<&2, Sg.Entry>
  for taken: {Sg.has(t, es) == True{} : Bool}
  {Sg.publish(s, t, es) == Sg.Pub{False{}, es} : Sg.Pub}

law publish_moves:
  for +s: Nat
  for +t: Nat
  for +es: List<&2, Sg.Entry>
  for free: {Sg.has(t, es) == False{} : Bool}
  {Sg.Pub.ok(Sg.publish(s, t, es)) == True{} : Bool}

def sp_moved(v: Sg.Verdict) -> Bool:
  match v:
    case Sg.Moved{}:
      True{}
    case Sg.Taken{}:
      False{}

law publish_settle_refines:
  for +s: Nat
  for +t: Nat
  for +es: List<&2, Sg.Entry>
  {sp_moved(Sg.settle(Sg.has(t, es))) == Sg.Pub.ok(Sg.publish(s, t, es)) : Bool}

def sp_met.dir(sw: Bool, main: Bool) -> Sg.Met:
  match sw:
    case True{}:
      Sg.MLeftover{}
    case False{}:
      match main:
        case True{}:
          Sg.MKeep{}
        case False{}:
          Sg.MDescend{}

def sp_met.raw(k: Sg.Form) -> Sg.Met:
  match k:
    case Sg.KDir{main}:
      sp_met.dir(False{}, main)
    case Sg.KFile{}:
      Sg.MKeep{}
    case Sg.KOther{}:
      Sg.MKeep{}

def sp_met.lock(sw: Bool, there: Bool) -> Sg.Met:
  match sw:
    case True{}:
      match there:
        case True{}:
          Sg.MKeep{}
        case False{}:
          Sg.MOrphan{}
    case False{}:
      Sg.MKeep{}

type SpCut is Data:
  SpCut{before: String, after: String}

def sp_cut.cons(c: Char, p: SpCut) -> Maybe<&2, SpCut>:
  match p:
    case SpCut{b, a}:
      Some{SpCut{SCon{c, b}, a}}

def sp_cut.dot(d: Bool, t: String) -> Maybe<&2, SpCut>:
  match d:
    case True{}:
      Some{SpCut{SNil{}, t}}
    case False{}:
      None{}

def sp_cut.put(r: Maybe<&2, SpCut>, d: Bool, c: Char, t: String) -> Maybe<&2, SpCut>:
  match r:
    case Some{p}:
      sp_cut.cons(c, p)
    case None{}:
      sp_cut.dot(d, t)

def sp_cut(w: String) -> Maybe<&2, SpCut>:
  match w:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      sp_cut.put(sp_cut(t), Char.is_eq(c, '.'), c, t)

def sp_if(ok: Bool, m: Maybe<&2, String>) -> Maybe<&2, String>:
  match ok:
    case True{}:
      m
    case False{}:
      None{}

def sp_unprefix(p: String, s: String) -> Maybe<&2, String>:
  match p:
    case SNil{}:
      Some{s}
    case SCon{x, pt}:
      match s:
        case SNil{}:
          None{}
        case SCon{y, st}:
          sp_if(Char.is_eq(x, y), sp_unprefix(pt, st))

def sp_uuid(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{s}:
      sp_hexn(32n, s)

def sp_tail(+a: String) -> Bool:
  Bool.or(sp_uuid(sp_unprefix("import-", a)), Bool.or(sp_uuid(sp_unprefix("fork-", a)), sp_uuid(sp_unprefix("deleted-", a))))

def sp_swept.cut(m: Maybe<&2, SpCut>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{p}:
      match p:
        case SpCut{b, a}:
          Bool.and(Bool.not(String.is_empty(b)), sp_tail(a))

def sp_swept(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.and(Char.is_eq(c, '.'), sp_swept.cut(sp_cut(t)))

def sp_met.file(m: Maybe<&2, String>, all: List<&2, Sg.Seen>) -> Sg.Met:
  match m:
    case None{}:
      Sg.MKeep{}
    case Some{+x}:
      sp_met.lock(sp_swept(x), LawsBase.text_has_name(x, all))

def sp_met.utf(k: Sg.Form, +s: String, all: List<&2, Sg.Seen>) -> Sg.Met:
  match k:
    case Sg.KDir{main}:
      sp_met.dir(sp_swept(s), main)
    case Sg.KFile{}:
      sp_met.file(LawsBase.text_unsuffix(".lock", s), all)
    case Sg.KOther{}:
      Sg.MKeep{}

def sp_met(e: Sg.Seen, all: List<&2, Sg.Seen>) -> Sg.Met:
  match e:
    case Sg.Seen{n, k}:
      match n:
        case Sg.Utf{s}:
          sp_met.utf(k, s, all)
        case Sg.Raw{}:
          sp_met.raw(k)

def sp_meet.go(es: List<&2, Sg.Seen>, +all: List<&2, Sg.Seen>) -> List<&2, Sg.Met>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      sp_met(e, all) <> sp_meet.go(rest, all)

def sp_meet(+es: List<&2, Sg.Seen>) -> List<&2, Sg.Met>:
  sp_meet.go(es, es)

law meet_exact:
  for +es: List<&2, Sg.Seen>
  {Sg.meet(es) == sp_meet(es) : List<&2, Sg.Met>}

def sp_plain.k(k: Sg.Form, sw: Bool) -> Bool:
  match k:
    case Sg.KDir{main}:
      Bool.and(Bool.not(sw), Bool.not(main))
    case Sg.KFile{}:
      False{}
    case Sg.KOther{}:
      False{}

def sp_plain(e: Sg.Seen) -> Bool:
  match e:
    case Sg.Seen{n, k}:
      match n:
        case Sg.Utf{s}:
          sp_plain.k(k, sp_swept(s))
        case Sg.Raw{}:
          sp_plain.k(k, False{})

def sp_plains(es: List<&2, Sg.Seen>) -> List<&2, Bool>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      sp_plain(e) <> sp_plains(rest)

law sweep_stays_out_real_orig:
  for +es: List<&2, Sg.Seen>
  {sp_descends(Sg.meet(es)) == sp_plains(es) : List<&2, Bool>}
