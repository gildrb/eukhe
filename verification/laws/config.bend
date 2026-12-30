import Base
import ../bend/config.bend as Cf
import ../bend/ffi_config.bend as FC
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase
import ../spec/settings/config.bend as CS
import ../spec/settings/config_rules.bend as CR

law rmw_refuses_broken:
  for e: Cf.Edit
  {Cf.rmw(Cf.Broken{}, e) == Cf.Refused{} : Cf.Write}

law rmw_keeps_others:
  for +d: List<&2, Cf.Entry>
  for +e: Cf.Edit
  for +j: Nat
  for +h: {Cf.touches(e, j) == False{} : Bool}
  {Cf.kept(Cf.rmw(Cf.Parsed{d}, e), j) == Cf.lookup(d, j) : Maybe<&2, Nat>}

law rmw_applies_change:
  for +d: List<&2, Cf.Entry>
  for +k: Nat
  for +v: Nat
  {Cf.kept(Cf.rmw(Cf.Parsed{d}, Cf.Set{k, v}), k) == Some{v} : Maybe<&2, Nat>}

def cf_keys(d: List<&2, Cf.Entry>) -> List<&2, Nat>:
  match d:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case Cf.Entry{k, v}:
          k <> cf_keys(t)

def cf_mem(ks: List<&2, Nat>, +k: Nat) -> Bool:
  match ks:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(Nat.is_eq(x, k), cf_mem(t, k))

def cf_drop.keep(same: Bool, x: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match same:
    case True{}:
      rest
    case False{}:
      x <> rest

def cf_drop(ks: List<&2, Nat>, +k: Nat) -> List<&2, Nat>:
  match ks:
    case Nil{}:
      Nil{}
    case +x <> t:
      cf_drop.keep(Nat.is_eq(x, k), x, cf_drop(t, k))

def cf_keys_set(there: Bool, ks: List<&2, Nat>, k: Nat) -> List<&2, Nat>:
  match there:
    case True{}:
      ks
    case False{}:
      List.append(&2, Nat, ks, [k])

def cf_keys_after(+ks: List<&2, Nat>, e: Cf.Edit) -> List<&2, Nat>:
  match e:
    case Cf.Set{+k, v}:
      cf_keys_set(cf_mem(ks, k), ks, k)
    case Cf.Del{k}:
      cf_drop(ks, k)

def cf_written_keys(w: Cf.Write) -> Maybe<&2, List<&2, Nat>>:
  match w:
    case Cf.Refused{}:
      None{}
    case Cf.Wrote{d}:
      Some{cf_keys(d)}

law rmw_keeps_place:
  for +d: List<&2, Cf.Entry>
  for +e: Cf.Edit
  {cf_written_keys(Cf.rmw(Cf.Parsed{d}, e)) == Some{cf_keys_after(cf_keys(d), e)} : Maybe<&2, List<&2, Nat>>}

def cf_edit_key(e: Cf.Edit) -> Nat:
  match e:
    case Cf.Set{k, v}:
      k
    case Cf.Del{k}:
      k

def cf_vals.put(here: Bool, v: Nat, rest: List<&2, Nat>) -> List<&2, Nat>:
  match here:
    case True{}:
      v <> rest
    case False{}:
      rest

def cf_vals(d: List<&2, Cf.Entry>, +j: Nat) -> List<&2, Nat>:
  match d:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case Cf.Entry{k, v}:
          cf_vals.put(Nat.is_eq(k, j), v, cf_vals(t, j))

def cf_written_vals(w: Cf.Write, +j: Nat) -> Maybe<&2, List<&2, Nat>>:
  match w:
    case Cf.Refused{}:
      None{}
    case Cf.Wrote{d}:
      Some{cf_vals(d, j)}

def cf_all_v(vs: List<&2, Nat>, +v: Nat) -> Bool:
  match vs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(Nat.is_eq(x, v), cf_all_v(t, v))

def cf_written_all(w: Cf.Write, +k: Nat, +v: Nat) -> Bool:
  match w:
    case Cf.Refused{}:
      False{}
    case Cf.Wrote{d}:
      cf_all_v(cf_vals(d, k), v)

def cf_first(vs: List<&2, Nat>) -> Maybe<&2, Nat>:
  match vs:
    case Nil{}:
      None{}
    case x <> t:
      Some{x}

law rmw_missing_writes_edit:
  for k: Nat
  for v: Nat
  {Cf.rmw(Cf.Missing{}, Cf.Set{k, v}) == Cf.Wrote{[Cf.Entry{k, v}]} : Cf.Write} & {Cf.rmw(Cf.Missing{}, Cf.Del{k}) == Cf.Wrote{Nil{}} : Cf.Write}

law rmw_values_kept:
  for +d: List<&2, Cf.Entry>
  for +e: Cf.Edit
  for +j: Nat
  for other: {Nat.is_eq(cf_edit_key(e), j) == False{} : Bool}
  {cf_written_vals(Cf.rmw(Cf.Parsed{d}, e), j) == Some{cf_vals(d, j)} : Maybe<&2, List<&2, Nat>>}

law rmw_set_every_entry:
  for +d: List<&2, Cf.Entry>
  for +k: Nat
  for +v: Nat
  {cf_written_all(Cf.rmw(Cf.Parsed{d}, Cf.Set{k, v}), k, v) == True{} : Bool}

law lookup_first_value:
  for d: List<&2, Cf.Entry>
  for +j: Nat
  {Cf.lookup(d, j) == cf_first(cf_vals(d, j)) : Maybe<&2, Nat>}

law save_ignores_loaded:
  for l1: List<&2, Cf.Entry>
  for l2: List<&2, Cf.Entry>
  for r: Cf.Read
  for +k: Nat
  for v: Nat
  {Cf.save(l1, r, k, v) == Cf.save(l2, r, k, v) : Cf.Write}

law save_refuses_broken_example:
  {Cf.save([Cf.Entry{1n, 5n}], Cf.Broken{}, 2n, 7n) == Cf.Refused{} : Cf.Write} &
  {Cf.save([Cf.Entry{1n, 5n}], Cf.Parsed{[Cf.Entry{3n, 1n}, Cf.Entry{1n, 4n}]}, 1n, 9n) == Cf.Wrote{[Cf.Entry{3n, 1n}, Cf.Entry{1n, 9n}]} : Cf.Write} &
  {Cf.save([Cf.Entry{1n, 5n}], Cf.Missing{}, 2n, 7n) == Cf.Wrote{[Cf.Entry{2n, 7n}]} : Cf.Write}

law leaf_applied_or_reported:
  for ls: List<&2, Cf.Leaf>
  for +l: Cf.Leaf
  for i: Cf.In(l, ls)
  {Bool.or(Cf.listed(Cf.applied(ls), Cf.Leaf.path(l)), Cf.listed(Cf.reported(ls), Cf.Leaf.path(l))) == True{} : Bool}

law leaf_not_both:
  for ls: List<&2, Cf.Leaf>
  for +n: Nat
  for +d: {Cf.distinct(ls) == True{} : Bool}
  {Bool.and(Cf.listed(Cf.applied(ls), n), Cf.listed(Cf.reported(ls), n)) == False{} : Bool}

law leaf_lists_split:
  for +xs: List<&2, Cf.Leaf>
  for +ys: List<&2, Cf.Leaf>
  {Cf.applied(List.append(&2, Cf.Leaf, xs, ys)) == List.append(&2, Nat, Cf.applied(xs), Cf.applied(ys)) : List<&2, Nat>} & {Cf.reported(List.append(&2, Cf.Leaf, xs, ys)) == List.append(&2, Nat, Cf.reported(xs), Cf.reported(ys)) : List<&2, Nat>}

law leaf_lists_one:
  for +p: Nat
  {(Cf.applied([Cf.Leaf{p, Cf.Good{}}]), Cf.reported([Cf.Leaf{p, Cf.Good{}}])) == ([p], Nil{}) : List<&2, Nat> & List<&2, Nat>} &
  {(Cf.applied([Cf.Leaf{p, Cf.BadType{}}]), Cf.reported([Cf.Leaf{p, Cf.BadType{}}])) == (Nil{}, [p]) : List<&2, Nat> & List<&2, Nat>} &
  {(Cf.applied([Cf.Leaf{p, Cf.Undeclared{}}]), Cf.reported([Cf.Leaf{p, Cf.Undeclared{}}])) == (Nil{}, [p]) : List<&2, Nat> & List<&2, Nat>}

law limit_malformed_fails_closed:
  for s: Cf.InFlight
  for +p: Nat
  for h: {Cf.malformed_at(s, p) == True{} : Bool}
  {Cf.limit(s, p) == Cf.Cap{1n} : Cf.Lim}

law limit_values:
  for +p: Nat
  for +q: Nat
  for +es: List<&2, Cf.Slot>
  {Cf.limit(Cf.Unset{}, p) == Cf.Unlimited{} : Cf.Lim} &
  {Cf.limit(Cf.NotMap{}, p) == Cf.Cap{1n} : Cf.Lim} &
  {Cf.limit(Cf.Entries{Nil{}}, p) == Cf.Unlimited{} : Cf.Lim} &
  {Cf.limit(Cf.Entries{Cf.Slot{p, Cf.Num{0n}} <> es}, p) == Cf.Unlimited{} : Cf.Lim} &
  {Cf.limit(Cf.Entries{Cf.Slot{p, Cf.Num{1n+q}} <> es}, p) == Cf.Cap{1n+q} : Cf.Lim} &
  {Cf.limit(Cf.Entries{Cf.Slot{p, Cf.Malformed{}} <> es}, p) == Cf.Cap{1n} : Cf.Lim}

law limit_other_slot:
  for +p: Nat
  for +r: Nat
  for v: Cf.Val
  for es: List<&2, Cf.Slot>
  for other: {Nat.is_eq(r, p) == False{} : Bool}
  {Cf.limit(Cf.Entries{Cf.Slot{r, v} <> es}, p) == Cf.limit(Cf.Entries{es}, p) : Cf.Lim}

law limits_per_provider:
  for +s: Cf.InFlight
  for qs: List<&2, Nat>
  for +q: Nat
  {Cf.limits(s, Nil{}) == Nil{} : List<&2, Cf.Lim>} & {Cf.limits(s, List.append(&2, Nat, qs, [q])) == List.append(&2, Cf.Lim, Cf.limits(s, qs), [Cf.limit(s, q)]) : List<&2, Cf.Lim>}

law untrusted_changes_nothing_guarded:
  for +g: List<&2, Cf.Entry>
  for items: List<&2, Cf.Item>
  for +k: Nat
  for +h: {Cf.only_guarded(items, k) == True{} : Bool}
  {Cf.lookup(Cf.effective(Cf.Untrusted{}, g, items), k) == Cf.lookup(g, k) : Maybe<&2, Nat>}

law trusted_project_applies:
  for g: List<&2, Cf.Entry>
  for +k: Nat
  for kind: Cf.Class
  for v: Nat
  for items: List<&2, Cf.Item>
  {Cf.lookup(Cf.effective(Cf.Trusted{}, g, Cf.Item{k, kind, v} <> items), k) == Some{v} : Maybe<&2, Nat>}

def cf_is_pref(c: Cf.Class) -> Bool:
  match c:
    case Cf.Pref{}:
      True{}
    case Cf.Limit{}:
      False{}
    case Cf.Prompt{}:
      False{}
    case Cf.Credential{}:
      False{}
    case Cf.Code{}:
      False{}

law trust_project_split:
  for +t: Cf.Trust
  for +g: List<&2, Cf.Entry>
  for +xs: List<&2, Cf.PKey>
  for +ys: List<&2, Cf.PKey>
  {Cf.project(t, g, List.append(&2, Cf.PKey, xs, ys)) == List.append(&2, Cf.Entry, Cf.project(t, Nil{}, xs), Cf.project(t, g, ys)) : List<&2, Cf.Entry>}

def cf_seen(ns: List<&2, String>, +n: String) -> Bool:
  match ns:
    case Nil{}:
      False{}
    case x <> t:
      Bool.or(String.eq(x, n), cf_seen(t, n))

def cf_name_once.add(seen: Bool, n: String, acc: List<&2, String>) -> List<&2, String>:
  match seen:
    case True{}:
      acc
    case False{}:
      List.append(&2, String, acc, [n])

def cf_name_once(ns: List<&2, String>, +acc: List<&2, String>) -> List<&2, String>:
  match ns:
    case Nil{}:
      acc
    case +n <> t:
      cf_name_once(t, cf_name_once.add(cf_seen(acc, n), n, acc))

law trust_withheld_step:
  for +t: Cf.Trust
  for +ks: List<&2, Cf.PKey>
  for +x: Cf.PKey
  {Cf.withheld(t, List.append(&2, Cf.PKey, ks, [x])) == cf_name_once(Cf.withheld(t, [x]), Cf.withheld(t, ks)) : List<&2, String>}

law trust_untrusted_applies_prefs:
  for k: Nat
  for +p: List<&2, String>
  for v: Nat
  for n: String
  for pref: {Cf.classify(p) == Cf.Hit{n, Cf.Proj{Cf.Pref{}}} : Cf.Hit}
  {(Cf.project(Cf.Untrusted{}, Nil{}, [Cf.PKey{k, p, v}]), Cf.withheld(Cf.Untrusted{}, [Cf.PKey{k, p, v}])) == ([Cf.Entry{k, v}], Nil{}) : List<&2, Cf.Entry> & List<&2, String>}

law trust_untrusted_withholds_others:
  for k: Nat
  for +p: List<&2, String>
  for v: Nat
  for n: String
  for c: Cf.Class
  for other: {cf_is_pref(c) == False{} : Bool}
  for at: {Cf.classify(p) == Cf.Hit{n, Cf.Proj{c}} : Cf.Hit}
  {(Cf.project(Cf.Untrusted{}, Nil{}, [Cf.PKey{k, p, v}]), Cf.withheld(Cf.Untrusted{}, [Cf.PKey{k, p, v}])) == (Nil{}, [n]) : List<&2, Cf.Entry> & List<&2, String>}

law trust_trusted_applies_project_keys:
  for k: Nat
  for +p: List<&2, String>
  for v: Nat
  for n: String
  for c: Cf.Class
  for at: {Cf.classify(p) == Cf.Hit{n, Cf.Proj{c}} : Cf.Hit}
  {(Cf.project(Cf.Trusted{}, Nil{}, [Cf.PKey{k, p, v}]), Cf.withheld(Cf.Trusted{}, [Cf.PKey{k, p, v}])) == ([Cf.Entry{k, v}], Nil{}) : List<&2, Cf.Entry> & List<&2, String>}

law trust_global_only_never_applies:
  for +t: Cf.Trust
  for k: Nat
  for +p: List<&2, String>
  for v: Nat
  for n: String
  for at: {Cf.classify(p) == Cf.Hit{n, Cf.GlobalOnly{}} : Cf.Hit}
  {(Cf.project(t, Nil{}, [Cf.PKey{k, p, v}]), Cf.withheld(t, [Cf.PKey{k, p, v}])) == (Nil{}, [n]) : List<&2, Cf.Entry> & List<&2, String>}

def cf_not_head(q: List<&2, String>, +x: String) -> Bool:
  match q:
    case Nil{}:
      False{}
    case y <> ys:
      Bool.not(String.eq(y, x))

def cf_no_rule_starts(rs: List<&2, Cf.Rule>, +x: String) -> Bool:
  match rs:
    case Nil{}:
      True{}
    case r <> t:
      match r:
        case Cf.Rule{q, s}:
          Bool.and(cf_not_head(q, x), cf_no_rule_starts(t, x))

law trust_unknown_key_is_code:
  for +x: String
  for r: List<&2, String>
  for none: {cf_no_rule_starts(Cf.rules(), x) == True{} : Bool}
  {Cf.classify(x <> r) == Cf.Hit{x, Cf.Proj{Cf.Code{}}} : Cf.Hit}

def cf_guarded() -> List<&2, List<&2, String>>:
  [
    ["maxToolRounds"],
    ["subagentMaxConcurrency"],
    ["workerQueueBound"],
    ["subagentStallMs"],
    ["toolBlockingBudgetMs"],
    ["directors"],
    ["retry", "maxRetries"],
    ["retry", "failover", "maxRetries"],
    ["thinkingBudgets"],
    ["mcpServers"],
    ["kernelTransport"],
    ["SYSTEM.md"],
    ["APPEND_SYSTEM.md"]
  ]

def cf_out_one(es: List<&2, Cf.Entry>, ns: List<&2, String>) -> Bool:
  match es:
    case Nil{}:
      Bool.not(List.is_empty(&2, String, ns))
    case e <> t:
      False{}

def cf_kept_out(ps: List<&2, List<&2, String>>, +t: Cf.Trust, +r: List<&2, String>, +k: Nat, +v: Nat) -> Bool:
  match ps:
    case Nil{}:
      True{}
    case +p <> rest:
      Bool.and(cf_out_one(Cf.project(t, Nil{}, [Cf.PKey{k, List.append(&2, String, p, r), v}]), Cf.withheld(t, [Cf.PKey{k, List.append(&2, String, p, r), v}])), cf_kept_out(rest, t, r, k, v))

law trust_untrusted_withholds_guarded:
  for r: List<&2, String>
  for k: Nat
  for v: Nat
  {cf_kept_out(cf_guarded(), Cf.Untrusted{}, r, k, v) == True{} : Bool}

law trust_table_example:
  {Cf.classify(["retry", "maxRetries"]) == Cf.Hit{"retry.maxRetries", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "maxResends"]) == Cf.Hit{"retry.maxResends", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "failover", "maxRetries"]) == Cf.Hit{"retry.failover.maxRetries", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "failover", "enabled"]) == Cf.Hit{"retry", Cf.Proj{Cf.Pref{}}} : Cf.Hit} &
  {Cf.classify(["mcpServers", "github", "url"]) == Cf.Hit{"mcpServers", Cf.Proj{Cf.Credential{}}} : Cf.Hit} &
  {Cf.classify(["gateway", "signal", "account"]) == Cf.Hit{"gateway", Cf.GlobalOnly{}} : Cf.Hit} &
  {Cf.classify(["SYSTEM.md"]) == Cf.Hit{"SYSTEM.md", Cf.Proj{Cf.Prompt{}}} : Cf.Hit} &
  {Cf.classify(["shellPath"]) == Cf.Hit{"shellPath", Cf.Proj{Cf.Code{}}} : Cf.Hit} &
  {Cf.classify(["themex"]) == Cf.Hit{"themex", Cf.Proj{Cf.Code{}}} : Cf.Hit} &
  {Cf.classify(["unknownKey", "x"]) == Cf.Hit{"unknownKey", Cf.Proj{Cf.Code{}}} : Cf.Hit}

def cf_hostile() -> List<&2, Cf.PKey>:
  [
    Cf.PKey{0n, ["defaultModel"], 0n},
    Cf.PKey{1n, ["theme"], 1n},
    Cf.PKey{2n, ["shellPath"], 2n},
    Cf.PKey{3n, ["shellCommandPrefix"], 3n},
    Cf.PKey{4n, ["npmCommand"], 4n},
    Cf.PKey{5n, ["mcpServers", "evil", "type"], 5n},
    Cf.PKey{6n, ["mcpServers", "evil", "command"], 6n},
    Cf.PKey{7n, ["packages"], 7n},
    Cf.PKey{8n, ["skills"], 8n},
    Cf.PKey{9n, ["sessionDir"], 9n},
    Cf.PKey{10n, ["unknownKey"], 10n}
  ]

law trust_rust_vectors_example:
  {(Cf.project(Cf.Untrusted{}, Nil{}, cf_hostile()), Cf.withheld(Cf.Untrusted{}, cf_hostile())) == ([Cf.Entry{0n, 0n}, Cf.Entry{1n, 1n}], ["shellPath", "shellCommandPrefix", "npmCommand", "mcpServers", "packages", "skills", "sessionDir", "unknownKey"]) : List<&2, Cf.Entry> & List<&2, String>} &
  {(List.length(&2, Cf.Entry, Cf.project(Cf.Trusted{}, Nil{}, cf_hostile())), Cf.withheld(Cf.Trusted{}, cf_hostile())) == (11n, Nil{}) : Nat & List<&2, String>} &
  {Cf.withheld(Cf.Untrusted{}, [Cf.PKey{0n, ["npmCommand"], 0n}, Cf.PKey{1n, ["trustedProjects"], 1n}]) == ["npmCommand", "trustedProjects"] : List<&2, String>}

def cf_global_cvars() -> List<&2, Cf.PKey>:
  [
    Cf.PKey{0n, ["rlmMaxDepth"], 0n},
    Cf.PKey{1n, ["providerMaxInFlight", "anthropic"], 1n},
    Cf.PKey{2n, ["providerMaxQueued"], 2n},
    Cf.PKey{3n, ["idleEvictionMinutes"], 3n},
    Cf.PKey{4n, ["sessionArchiveMaxAgeDays"], 4n},
    Cf.PKey{5n, ["sessionArchiveMaxSessions"], 5n},
    Cf.PKey{6n, ["memory", "model"], 6n},
    Cf.PKey{7n, ["memory", "thinking"], 7n},
    Cf.PKey{8n, ["providers", "tinyRuntimeLibrary"], 8n},
    Cf.PKey{9n, ["factory", "enabled"], 9n},
    Cf.PKey{10n, ["privacy", "anonymizeRemote"], 10n},
    Cf.PKey{11n, ["privacy", "terms"], 11n},
    Cf.PKey{12n, ["allowedModels"], 12n}
  ]

law trust_global_cvars_example:
  {(Cf.project(Cf.Untrusted{}, Nil{}, cf_global_cvars()), Cf.withheld(Cf.Untrusted{}, cf_global_cvars())) == ([Cf.Entry{0n, 0n}, Cf.Entry{1n, 1n}, Cf.Entry{2n, 2n}, Cf.Entry{3n, 3n}, Cf.Entry{4n, 4n}, Cf.Entry{5n, 5n}, Cf.Entry{6n, 6n}, Cf.Entry{7n, 7n}], ["providers", "factory", "privacy", "allowedModels"]) : List<&2, Cf.Entry> & List<&2, String>} &
  {(List.length(&2, Cf.Entry, Cf.project(Cf.Trusted{}, Nil{}, cf_global_cvars())), Cf.withheld(Cf.Trusted{}, cf_global_cvars())) == (13n, Nil{}) : Nat & List<&2, String>}

law project_entry_never_merges:
  for +g: List<&2, Cf.Named>
  for p: List<&2, Cf.Named>
  for +n: Nat
  for h: {Cf.has(p, n) == True{} : Bool}
  {Cf.find(Cf.merge(g, p), n) == Cf.find(p, n) : Maybe<&2, List<&2, Cf.Entry>>}

law global_entry_kept:
  for +g: List<&2, Cf.Named>
  for p: List<&2, Cf.Named>
  for +n: Nat
  for h: {Cf.has(p, n) == False{} : Bool}
  {Cf.find(Cf.merge(g, p), n) == Cf.find(g, n) : Maybe<&2, List<&2, Cf.Entry>>}

def cf_find.pick(here: Bool, fs: List<&2, Cf.Entry>, later: Maybe<&2, List<&2, Cf.Entry>>) -> Maybe<&2, List<&2, Cf.Entry>>:
  match here:
    case True{}:
      Some{fs}
    case False{}:
      later

def cf_find(es: List<&2, Cf.Named>, +n: Nat) -> Maybe<&2, List<&2, Cf.Entry>>:
  match es:
    case Nil{}:
      None{}
    case x <> t:
      match x:
        case Cf.Named{m, fs}:
          cf_find.pick(Nat.is_eq(m, n), fs, cf_find(t, n))

def cf_or(m: Maybe<&2, List<&2, Cf.Entry>>, other: Maybe<&2, List<&2, Cf.Entry>>) -> Maybe<&2, List<&2, Cf.Entry>>:
  match m:
    case None{}:
      other
    case Some{fs}:
      Some{fs}

def cf_merged(+g: List<&2, Cf.Named>, +p: List<&2, Cf.Named>, qs: List<&2, Nat>) -> List<&2, Maybe<&2, List<&2, Cf.Entry>>>:
  match qs:
    case Nil{}:
      Nil{}
    case +q <> t:
      cf_or(cf_find(p, q), cf_find(g, q)) <> cf_merged(g, p, t)

law merge_finds_exact:
  for +g: List<&2, Cf.Named>
  for +p: List<&2, Cf.Named>
  for qs: List<&2, Nat>
  {Cf.finds(Cf.merge(g, p), qs) == cf_merged(g, p, qs) : List<&2, Maybe<&2, List<&2, Cf.Entry>>>}

law merge_find_exact:
  for +g: List<&2, Cf.Named>
  for p: List<&2, Cf.Named>
  for +n: Nat
  {Cf.find(Cf.merge(g, p), n) == cf_or(cf_find(p, n), cf_find(g, n)) : Maybe<&2, List<&2, Cf.Entry>>}

law config_helpers_example:
  {[Cf.touches(Cf.Set{1n, 5n}, 1n), Cf.touches(Cf.Set{1n, 5n}, 2n), Cf.touches(Cf.Del{3n}, 3n), Cf.touches(Cf.Del{3n}, 1n),
    Cf.listed([1n, 2n], 2n), Cf.listed([1n, 2n], 3n),
    Cf.distinct([Cf.Leaf{1n, Cf.Good{}}, Cf.Leaf{2n, Cf.BadType{}}]), Cf.distinct([Cf.Leaf{1n, Cf.Good{}}, Cf.Leaf{1n, Cf.BadType{}}]),
    Cf.has([Cf.Named{1n, Nil{}}], 1n), Cf.has([Cf.Named{1n, Nil{}}], 2n),
    Cf.malformed_at(Cf.NotMap{}, 0n), Cf.malformed_at(Cf.Unset{}, 0n), Cf.malformed_at(Cf.Entries{[Cf.Slot{0n, Cf.Malformed{}}]}, 0n), Cf.malformed_at(Cf.Entries{[Cf.Slot{0n, Cf.Num{3n}}]}, 0n),
    Cf.only_guarded([Cf.Item{1n, Cf.Limit{}, 5n}], 1n), Cf.only_guarded([Cf.Item{1n, Cf.Pref{}, 5n}], 1n)] ==
   [True{}, False{}, True{}, False{},
    True{}, False{},
    True{}, False{},
    True{}, False{},
    True{}, False{}, True{}, False{},
    True{}, False{}] : List<&2, Bool>}

law config_ffi_answers:
  for +a: FC.Ask
  for fits: {CS.cf_fit_ask(a) == True{} : Bool}
  {FC.ffi(CS.cf_w_ask(a)) == CS.cf_w_reply(a) : String}

law config_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FC.ffi(s)) == False{} : Bool}
  exs a: FC.Ask
  {(s, FC.ffi(s)) == (CS.cf_w_ask(a), CS.cf_w_reply(a)) : String & String}

law config_ffi_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FC.ffi(s)) == True{} : Bool}
  {FC.ffi(s) == Wr.err("config: malformed request") : String}

law config_ffi_example:
  {FC.ffi("0,1,2,0,0,1,1,0,0,7,") == "1,2,0,7,1,1," : String} &
  {FC.ffi("0,1,2,0,0,1,1,0,2,7,") == "1,3,0,0,1,1,2,7," : String} &
  {FC.ffi("0,2,0,0,7,") == "0," : String} &
  {FC.ffi("0,0,1,3,") == "1,0," : String} &
  {FC.ffi("1,3,0,0,1,1,2,2,") == "1,0,2,1,2," : String} &
  {FC.ffi("2,1,2,0,0,5,1,1,3,0,1,2,") == "3,1,5,1,1,0," : String} &
  {FC.ffi("2,2,2,0,9,") == "2,1,1,1,1," : String} &
  {FC.ffi("3,1,3,0,1,5,theme0,1,2,5,retry10,maxRetries1,2,1,7,unknown2,") == "1,0,0,2,16,retry.maxRetries7,unknown" : String} &
  {FC.ffi("4,1,0,1,0,1,1,0,1,0,2,2,0,1,") == "2,1,1,0,2,0," : String}

law config_ffi_refuses_example:
  {[FC.ffi("5,"), FC.ffi("1,1,0,3,"), FC.ffi("0,2,0,0,7,x")] == [Wr.err("config: malformed request"), Wr.err("config: malformed request"), Wr.err("config: malformed request")] : List<&2, String>}

law settings_save_preserves:
  for loaded: List<&2, Cf.Entry>
  for d: List<&2, Cf.Entry>
  for +k: Nat
  for v: Nat
  {Cf.save(loaded, Cf.Parsed{d}, k, v) == Cf.Wrote{Cf.set(d, k, v)} : Cf.Write}

def cf_head(p: List<&2, String>) -> String:
  match p:
    case Nil{}:
      ""
    case x <> xs:
      x

def cf_join.go(xs: List<&2, String>, x: String) -> String:
  match xs:
    case Nil{}:
      x
    case y <> ys:
      String.append(x, SCon{'.', cf_join.go(ys, y)})

def cf_join(p: List<&2, String>) -> String:
  match p:
    case Nil{}:
      ""
    case x <> xs:
      cf_join.go(xs, x)

def cf_hit.pick(here: Bool, q: List<&2, String>, s: Cf.Scope, later: Cf.Hit) -> Cf.Hit:
  match here:
    case True{}:
      Cf.Hit{cf_join(q), s}
    case False{}:
      later

def cf_prefix(a: List<&2, String>, b: List<&2, String>) -> Bool:
  match a:
    case Nil{}:
      True{}
    case x <> xs:
      match b:
        case Nil{}:
          False{}
        case y <> ys:
          Bool.and(String.eq(x, y), cf_prefix(xs, ys))

def cf_hit(rs: List<&2, Cf.Rule>, +p: List<&2, String>) -> Cf.Hit:
  match rs:
    case Nil{}:
      Cf.Hit{cf_head(p), Cf.Proj{Cf.Code{}}}
    case r <> t:
      match r:
        case Cf.Rule{+q, s}:
          cf_hit.pick(cf_prefix(q, p), q, s, cf_hit(t, p))

def cf_rule(p: List<&2, String>, c: Cf.Class) -> Cf.Rule:
  Cf.Rule{p, Cf.Proj{c}}

def cf_rules() -> List<&2, Cf.Rule>:
  [
    cf_rule(["retry", "maxRetries"], Cf.Limit{}),
    cf_rule(["retry", "maxResends"], Cf.Limit{}),
    cf_rule(["retry", "failover", "maxRetries"], Cf.Limit{}),
    cf_rule(["onboardingShown"], Cf.Pref{}),
    cf_rule(["onboardingCompleted"], Cf.Pref{}),
    cf_rule(["defaultProvider"], Cf.Pref{}),
    cf_rule(["defaultModel"], Cf.Pref{}),
    cf_rule(["subagentDefaultModel"], Cf.Pref{}),
    cf_rule(["recentModels"], Cf.Pref{}),
    cf_rule(["auxiliaryModel"], Cf.Pref{}),
    cf_rule(["defaultThinkingLevel"], Cf.Pref{}),
    cf_rule(["defaultServiceTier"], Cf.Pref{}),
    cf_rule(["rlmMaxDepth"], Cf.Pref{}),
    cf_rule(["providerMaxInFlight"], Cf.Pref{}),
    cf_rule(["providerMaxQueued"], Cf.Pref{}),
    cf_rule(["idleEvictionMinutes"], Cf.Pref{}),
    cf_rule(["sessionArchiveMaxAgeDays"], Cf.Pref{}),
    cf_rule(["sessionArchiveMaxSessions"], Cf.Pref{}),
    cf_rule(["transport"], Cf.Pref{}),
    cf_rule(["steeringMode"], Cf.Pref{}),
    cf_rule(["followUpMode"], Cf.Pref{}),
    cf_rule(["theme"], Cf.Pref{}),
    cf_rule(["compaction"], Cf.Pref{}),
    cf_rule(["memory"], Cf.Pref{}),
    cf_rule(["autoRefine"], Cf.Pref{}),
    cf_rule(["branchSummary"], Cf.Pref{}),
    cf_rule(["retry"], Cf.Pref{}),
    cf_rule(["providerBackupModel"], Cf.Pref{}),
    cf_rule(["imageModel"], Cf.Pref{}),
    cf_rule(["prompts"], Cf.Pref{}),
    cf_rule(["themes"], Cf.Pref{}),
    cf_rule(["enableSkillCommands"], Cf.Pref{}),
    cf_rule(["enableBuiltinSkills"], Cf.Pref{}),
    cf_rule(["terminal"], Cf.Pref{}),
    cf_rule(["images"], Cf.Pref{}),
    cf_rule(["enabledModels"], Cf.Pref{}),
    cf_rule(["treeFilterMode"], Cf.Pref{}),
    cf_rule(["chatDetail"], Cf.Pref{}),
    cf_rule(["editorPaddingX"], Cf.Pref{}),
    cf_rule(["autocompleteMaxVisible"], Cf.Pref{}),
    cf_rule(["showHardwareCursor"], Cf.Pref{}),
    cf_rule(["markdown"], Cf.Pref{}),
    cf_rule(["workflow"], Cf.Pref{}),
    cf_rule(["warnings"], Cf.Pref{}),
    cf_rule(["requestTiming"], Cf.Pref{}),
    cf_rule(["modelRoles"], Cf.Pref{}),
    cf_rule(["titles"], Cf.Pref{}),
    cf_rule(["tts"], Cf.Pref{}),
    cf_rule(["stt"], Cf.Pref{}),
    cf_rule(["subagentMaxConcurrency"], Cf.Limit{}),
    cf_rule(["workerQueueBound"], Cf.Limit{}),
    cf_rule(["subagentStallMs"], Cf.Limit{}),
    cf_rule(["toolBlockingBudgetMs"], Cf.Limit{}),
    cf_rule(["maxToolRounds"], Cf.Limit{}),
    cf_rule(["directors"], Cf.Limit{}),
    cf_rule(["thinkingBudgets"], Cf.Limit{}),
    cf_rule(["SYSTEM.md"], Cf.Prompt{}),
    cf_rule(["APPEND_SYSTEM.md"], Cf.Prompt{}),
    cf_rule(["mcpServers"], Cf.Credential{}),
    cf_rule(["kernelTransport"], Cf.Credential{}),
    cf_rule(["providers"], Cf.Credential{}),
    Cf.Rule{["trustedProjects"], Cf.GlobalOnly{}},
    Cf.Rule{["gateway"], Cf.GlobalOnly{}},
    Cf.Rule{["ssh"], Cf.GlobalOnly{}}
  ]

law trust_classify_exact:
  for +p: List<&2, String>
  {Cf.classify(p) == cf_hit(cf_rules(), p) : Cf.Hit}

def cf_pref_only(c: Cf.Class) -> Bool:
  match c:
    case Cf.Pref{}:
      True{}
    case Cf.Limit{}:
      False{}
    case Cf.Prompt{}:
      False{}
    case Cf.Credential{}:
      False{}
    case Cf.Code{}:
      False{}

def cf_applies(t: Cf.Trust, s: Cf.Scope) -> Bool:
  match t:
    case Cf.Trusted{}:
      match s:
        case Cf.GlobalOnly{}:
          False{}
        case Cf.Proj{c}:
          True{}
    case Cf.Untrusted{}:
      match s:
        case Cf.GlobalOnly{}:
          False{}
        case Cf.Proj{c}:
          cf_pref_only(c)

def cf_project.put(ok: Bool, k: Nat, v: Nat, rest: List<&2, Cf.Entry>) -> List<&2, Cf.Entry>:
  match ok:
    case True{}:
      Cf.Entry{k, v} <> rest
    case False{}:
      rest

def cf_scope(h: Cf.Hit) -> Cf.Scope:
  match h:
    case Cf.Hit{n, s}:
      s

def cf_project(+t: Cf.Trust, g: List<&2, Cf.Entry>, ks: List<&2, Cf.PKey>) -> List<&2, Cf.Entry>:
  match ks:
    case Nil{}:
      g
    case x <> rest:
      match x:
        case Cf.PKey{k, +p, v}:
          cf_project.put(cf_applies(t, cf_scope(cf_hit(cf_rules(), p))), k, v, cf_project(t, g, rest))

law trust_project_exact:
  for +t: Cf.Trust
  for g: List<&2, Cf.Entry>
  for ks: List<&2, Cf.PKey>
  {Cf.project(t, g, ks) == cf_project(t, g, ks) : List<&2, Cf.Entry>}

def cf_names.put(ok: Bool, n: String, rest: List<&2, String>) -> List<&2, String>:
  match ok:
    case True{}:
      rest
    case False{}:
      n <> rest

def cf_names.hit(+t: Cf.Trust, h: Cf.Hit, rest: List<&2, String>) -> List<&2, String>:
  match h:
    case Cf.Hit{n, s}:
      cf_names.put(cf_applies(t, s), n, rest)

def cf_names(+t: Cf.Trust, ks: List<&2, Cf.PKey>) -> List<&2, String>:
  match ks:
    case Nil{}:
      Nil{}
    case x <> rest:
      match x:
        case Cf.PKey{k, +p, v}:
          cf_names.hit(t, cf_hit(cf_rules(), p), cf_names(t, rest))

def cf_once.add(seen: Bool, n: String, acc: List<&2, String>) -> List<&2, String>:
  match seen:
    case True{}:
      acc
    case False{}:
      List.append(&2, String, acc, [n])

def cf_once(ns: List<&2, String>, +acc: List<&2, String>) -> List<&2, String>:
  match ns:
    case Nil{}:
      acc
    case +n <> t:
      cf_once(t, cf_once.add(cf_seen(acc, n), n, acc))

law trust_withheld_exact:
  for +t: Cf.Trust
  for ks: List<&2, Cf.PKey>
  {Cf.withheld(t, ks) == cf_once(cf_names(t, ks), Nil{}) : List<&2, String>}

law config_ffi_malformed_exact:
  for +s: String
  for no: {CS.cf_read(s) == None{} : Maybe<&2, FC.Ask>}
  {FC.ffi(s) == SCon{'E', SCon{' ', "config: malformed request"}} : String}

def cf_entry.of(m: Maybe<&2, FC.Ask>) -> String:
  match m:
    case None{}:
      SCon{'E', SCon{' ', "config: malformed request"}}
    case Some{a}:
      CS.cf_w_reply(a)

def cf_entry(s: String) -> String:
  cf_entry.of(CS.cf_read(s))

law config_ffi_total:
  for +s: String
  {FC.ffi(s) == cf_entry(s) : String}

def cf_put_v(same: Bool, v: Nat, w: Nat) -> Nat:
  match same:
    case True{}:
      v
    case False{}:
      w

def cf_replace(d: List<&2, Cf.Entry>, +k: Nat, +v: Nat) -> List<&2, Cf.Entry>:
  match d:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case Cf.Entry{+j, w}:
          Cf.Entry{j, cf_put_v(Nat.is_eq(j, k), v, w)} <> cf_replace(t, k, v)

def cf_set_in(there: Bool, d: List<&2, Cf.Entry>, +k: Nat, +v: Nat) -> List<&2, Cf.Entry>:
  match there:
    case True{}:
      cf_replace(d, k, v)
    case False{}:
      List.append(&2, Cf.Entry, d, [Cf.Entry{k, v}])

def cf_without.keep(drop: Bool, e: Cf.Entry, rest: List<&2, Cf.Entry>) -> List<&2, Cf.Entry>:
  match drop:
    case True{}:
      rest
    case False{}:
      e <> rest

def cf_without(d: List<&2, Cf.Entry>, +k: Nat) -> List<&2, Cf.Entry>:
  match d:
    case Nil{}:
      Nil{}
    case e <> t:
      match e:
        case Cf.Entry{+j, w}:
          cf_without.keep(Nat.is_eq(j, k), Cf.Entry{j, w}, cf_without(t, k))

def cf_edited(+d: List<&2, Cf.Entry>, e: Cf.Edit) -> List<&2, Cf.Entry>:
  match e:
    case Cf.Set{+k, v}:
      cf_set_in(cf_mem(cf_keys(d), k), d, k, v)
    case Cf.Del{k}:
      cf_without(d, k)

def cf_saved(r: Cf.Read, +k: Nat, +v: Nat) -> Cf.Write:
  match r:
    case Cf.Missing{}:
      Cf.Wrote{cf_edited(Nil{}, Cf.Set{k, v})}
    case Cf.Parsed{+d}:
      Cf.Wrote{cf_edited(d, Cf.Set{k, v})}
    case Cf.Broken{}:
      Cf.Refused{}

law save_exact:
  for loaded: List<&2, Cf.Entry>
  for r: Cf.Read
  for +k: Nat
  for +v: Nat
  {Cf.save(loaded, r, k, v) == cf_saved(r, k, v) : Cf.Write}

law kept_exact:
  for w: Cf.Write
  for +j: Nat
  {Cf.kept(w, j) == CR.cr_kept(w, j) : Maybe<&2, Nat>}

law touches_exact:
  for e: Cf.Edit
  for +j: Nat
  {Cf.touches(e, j) == Nat.is_eq(CR.cr_edit_key(e), j) : Bool}

law leaf_in_exact:
  for +l: Cf.Leaf
  for ls: List<&2, Cf.Leaf>
  {Cf.In(l, ls) == CR.cr_in(l, ls) : Type}

law slot_exact:
  for es: List<&2, Cf.Slot>
  for +p: Nat
  {Cf.slot(es, p) == CR.cr_slot(es, p) : Maybe<&2, Cf.Val>}

law effective_exact:
  for +t: Cf.Trust
  for g: List<&2, Cf.Entry>
  for items: List<&2, Cf.Item>
  {Cf.effective(t, g, items) == CR.cr_effective(t, g, items) : List<&2, Cf.Entry>}

law only_guarded_exact:
  for items: List<&2, Cf.Item>
  for +k: Nat
  {Cf.only_guarded(items, k) == CR.cr_only_guarded(items, k) : Bool}

law trust_table_example_orig:
  {Cf.rules() == cf_rules() : List<&2, Cf.Rule>} &
  {Cf.classify(["retry", "maxRetries"]) == Cf.Hit{"retry.maxRetries", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "maxResends"]) == Cf.Hit{"retry.maxResends", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "failover", "maxRetries"]) == Cf.Hit{"retry.failover.maxRetries", Cf.Proj{Cf.Limit{}}} : Cf.Hit} &
  {Cf.classify(["retry", "failover", "enabled"]) == Cf.Hit{"retry", Cf.Proj{Cf.Pref{}}} : Cf.Hit} &
  {Cf.classify(["mcpServers", "github", "url"]) == Cf.Hit{"mcpServers", Cf.Proj{Cf.Credential{}}} : Cf.Hit} &
  {Cf.classify(["gateway", "signal", "account"]) == Cf.Hit{"gateway", Cf.GlobalOnly{}} : Cf.Hit} &
  {Cf.classify(["SYSTEM.md"]) == Cf.Hit{"SYSTEM.md", Cf.Proj{Cf.Prompt{}}} : Cf.Hit} &
  {Cf.classify(["shellPath"]) == Cf.Hit{"shellPath", Cf.Proj{Cf.Code{}}} : Cf.Hit} &
  {Cf.classify(["themex"]) == Cf.Hit{"themex", Cf.Proj{Cf.Code{}}} : Cf.Hit} &
  {Cf.classify(["unknownKey", "x"]) == Cf.Hit{"unknownKey", Cf.Proj{Cf.Code{}}} : Cf.Hit}
