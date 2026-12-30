import Base
import ../bend/kernel_local.bend as KL
import ../bend/ffi_kernel_local.bend as FKL
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

law kernel_offline_once_fetched:
  for env: Bool
  {KL.acts.fetching(KL.plan(True{}, True{}, env)) == False{} : Bool}

law kernel_downloads_only_absent:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.fetching(KL.plan(uv, python, env)) == Bool.not(Bool.and(uv, python)) : Bool}

law kernel_uv_fetched_iff_absent:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.fetches_uv(KL.plan(uv, python, env)) == Bool.not(uv) : Bool}

law kernel_python_fetched_iff_absent:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.fetches_python(KL.plan(uv, python, env)) == Bool.not(python) : Bool}

law kernel_env_made_iff_absent:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.makes_env(KL.plan(uv, python, env)) == Bool.not(env) : Bool}

law kernel_fetch_verified_before_use:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.verified(KL.plan(uv, python, env)) == True{} : Bool}

law kernel_setup_uses_only_present:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.ready(KL.plan(uv, python, env), uv, python, env) == True{} : Bool}

law kernel_setup_ends_started:
  for uv: Bool
  for python: Bool
  for env: Bool
  {KL.acts.ends_started(KL.plan(uv, python, env)) == True{} : Bool}

type KlStep is Data:
  KlFetchUv{}
  KlFetchPython{}
  KlMakeEnv{}

def kl_step_of(x: KL.Act) -> Maybe<&2, KlStep>:
  match x:
    case KL.FetchUv{h}:
      match h:
        case True{}:
          Some{KlFetchUv{}}
        case False{}:
          None{}
    case KL.FetchPython{h}:
      match h:
        case True{}:
          Some{KlFetchPython{}}
        case False{}:
          None{}
    case KL.MakeEnv{}:
      Some{KlMakeEnv{}}
    case KL.Run{}:
      None{}

def kl_is_run(x: KL.Act) -> Bool:
  match x:
    case KL.FetchUv{h}:
      False{}
    case KL.FetchPython{h}:
      False{}
    case KL.MakeEnv{}:
      False{}
    case KL.Run{}:
      True{}

def kl_place(s: KlStep) -> Nat:
  match s:
    case KlFetchUv{}:
      0n
    case KlFetchPython{}:
      1n
    case KlMakeEnv{}:
      2n

def kl_ordered.next(more: List<&2, KlStep>, x: KlStep) -> Bool:
  match more:
    case Nil{}:
      True{}
    case +y <> rest:
      Bool.and(Nat.is_lt(kl_place(x), kl_place(y)), kl_ordered.next(rest, y))

def kl_ordered(xs: List<&2, KlStep>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> rest:
      kl_ordered.next(rest, x)

def kl_guard(ok: Bool, m: Maybe<&2, List<&2, KlStep>>) -> Maybe<&2, List<&2, KlStep>>:
  match ok:
    case True{}:
      m
    case False{}:
      None{}

def kl_steps.cons(m: Maybe<&2, KlStep>, r: Maybe<&2, List<&2, KlStep>>) -> Maybe<&2, List<&2, KlStep>>:
  match m:
    case None{}:
      None{}
    case Some{s}:
      match r:
        case None{}:
          None{}
        case Some{ss}:
          Some{s <> ss}

def kl_steps.go(more: List<&2, KL.Act>, +x: KL.Act) -> Maybe<&2, List<&2, KlStep>>:
  match more:
    case Nil{}:
      kl_guard(kl_is_run(x), Some{Nil{}})
    case y <> rest:
      kl_steps.cons(kl_step_of(x), kl_steps.go(rest, y))

def kl_steps.ordered(r: Maybe<&2, List<&2, KlStep>>) -> Maybe<&2, List<&2, KlStep>>:
  match r:
    case None{}:
      None{}
    case Some{+ss}:
      kl_guard(kl_ordered(ss), Some{ss})

def kl_rust_steps(xs: List<&2, KL.Act>) -> Maybe<&2, List<&2, KlStep>>:
  match xs:
    case Nil{}:
      None{}
    case x <> rest:
      kl_steps.ordered(kl_steps.go(rest, x))

def kl_steps(uv: Bool, python: Bool, env: Bool) -> List<&2, KlStep>:
  match uv python env:
    case True{} True{} True{}:
      []
    case True{} True{} False{}:
      [KlMakeEnv{}]
    case True{} False{} True{}:
      [KlFetchPython{}]
    case True{} False{} False{}:
      [KlFetchPython{}, KlMakeEnv{}]
    case False{} True{} True{}:
      [KlFetchUv{}]
    case False{} True{} False{}:
      [KlFetchUv{}, KlMakeEnv{}]
    case False{} False{} True{}:
      [KlFetchUv{}, KlFetchPython{}]
    case False{} False{} False{}:
      [KlFetchUv{}, KlFetchPython{}, KlMakeEnv{}]

law kernel_plan_read_by_rust:
  for uv: Bool
  for python: Bool
  for env: Bool
  {kl_rust_steps(KL.plan(uv, python, env)) == Some{kl_steps(uv, python, env)} : Maybe<&2, List<&2, KlStep>>}

def kl_is_fetch(x: KL.Act) -> Bool:
  match x:
    case KL.FetchUv{h}:
      True{}
    case KL.FetchPython{h}:
      True{}
    case KL.MakeEnv{}:
      False{}
    case KL.Run{}:
      False{}

law kernel_fetching_finds_a_fetch:
  for pre: List<&2, KL.Act>
  for x: KL.Act
  for post: List<&2, KL.Act>
  for fetch: {kl_is_fetch(x) == True{} : Bool}
  {KL.acts.fetching(List.append(&2, KL.Act, pre, x <> post)) == True{} : Bool}

law kernel_fetching_means_a_fetch:
  for +xs: List<&2, KL.Act>
  for fetches: {KL.acts.fetching(xs) == True{} : Bool}
  exs pre: List<&2, KL.Act>
  exs x: KL.Act
  exs post: List<&2, KL.Act>
  {xs == List.append(&2, KL.Act, pre, x <> post) : List<&2, KL.Act>} & {kl_is_fetch(x) == True{} : Bool}

def kl_has_run(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          kl_has_run(t)
        case KL.FetchPython{h}:
          kl_has_run(t)
        case KL.MakeEnv{}:
          kl_has_run(t)
        case KL.Run{}:
          True{}

law kernel_runs_means_a_run:
  for +xs: List<&2, KL.Act>
  for ends: {KL.acts.ends_started(xs) == True{} : Bool}
  exs pre: List<&2, KL.Act>
  {xs == List.append(&2, KL.Act, pre, [KL.Run{}]) : List<&2, KL.Act>} & {kl_has_run(pre) == False{} : Bool}

def kl_hashed(x: KL.Act) -> Bool:
  match x:
    case KL.FetchUv{h}:
      h
    case KL.FetchPython{h}:
      h
    case KL.MakeEnv{}:
      True{}
    case KL.Run{}:
      True{}

law kernel_verified_fetches_hashed:
  for pre: List<&2, KL.Act>
  for +x: KL.Act
  for post: List<&2, KL.Act>
  for ok: {KL.acts.verified(List.append(&2, KL.Act, pre, x <> post)) == True{} : Bool}
  {kl_hashed(x) == True{} : Bool}

def kl_has_fetch_python(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          kl_has_fetch_python(t)
        case KL.FetchPython{h}:
          True{}
        case KL.MakeEnv{}:
          kl_has_fetch_python(t)
        case KL.Run{}:
          kl_has_fetch_python(t)

def kl_has_make_env(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          kl_has_make_env(t)
        case KL.FetchPython{h}:
          kl_has_make_env(t)
        case KL.MakeEnv{}:
          True{}
        case KL.Run{}:
          kl_has_make_env(t)

law kernel_ready_starts_on_present:
  for a: List<&2, KL.Act>
  for +uv: Bool
  for +python: Bool
  for +env: Bool
  for b: List<&2, KL.Act>
  for ok: {KL.acts.ready(List.append(&2, KL.Act, a, KL.Run{} <> b), uv, python, env) == True{} : Bool}
  {Bool.or(python, kl_has_fetch_python(a)) == True{} : Bool} & {Bool.or(env, kl_has_make_env(a)) == True{} : Bool}

law kernel_lock_sweep_removes_dead:
  for ls: List<&2, KL.Left>
  {KL.lefts.dead(KL.sweep(ls)) == 0n : Nat}

law kernel_lock_sweep_keeps_live:
  for ls: List<&2, KL.Left>
  {KL.lefts.live(KL.sweep(ls)) == KL.lefts.live(ls) : Nat}

law kernel_sweep_one_verdict_per_file:
  for ls: List<&2, KL.Left>
  {List.length(&2, Bool, KL.keeps(ls)) == List.length(&2, KL.Left, ls) : Nat}

def kl_attempt_file(k: KL.FileKind) -> Bool:
  match k:
    case KL.Cand{}:
      True{}
    case KL.Aside{}:
      True{}
    case KL.Foreign{}:
      False{}

law kernel_sweep_removes_dead_leftovers:
  for ls: List<&2, KL.Left>
  for i: Nat
  for +k: KL.FileKind
  for at: {List.get(&2, KL.Left, ls, i) == Some{KL.Left{k, KL.Dead{}}} : Maybe<&2, KL.Left>}
  for mine: {kl_attempt_file(k) == True{} : Bool}
  {List.get(&2, Bool, KL.keeps(ls), i) == Some{False{}} : Maybe<&2, Bool>}

law kernel_sweep_keeps_live_owner:
  for ls: List<&2, KL.Left>
  for i: Nat
  for k: KL.FileKind
  for at: {List.get(&2, KL.Left, ls, i) == Some{KL.Left{k, KL.Alive{}}} : Maybe<&2, KL.Left>}
  {List.get(&2, Bool, KL.keeps(ls), i) == Some{True{}} : Maybe<&2, Bool>}

law kernel_sweep_keeps_other_files:
  for ls: List<&2, KL.Left>
  for i: Nat
  for o: KL.Owner
  for at: {List.get(&2, KL.Left, ls, i) == Some{KL.Left{KL.Foreign{}, o}} : Maybe<&2, KL.Left>}
  {List.get(&2, Bool, KL.keeps(ls), i) == Some{True{}} : Maybe<&2, Bool>}

def kl_got(e: KL.End) -> Bool:
  match e:
    case KL.Got{}:
      True{}
    case KL.Busy{}:
      False{}
    case KL.Freed{}:
      False{}
    case KL.Crash{}:
      False{}

def kl_linked(x: KL.Seen) -> Bool:
  match x:
    case KL.Linked{}:
      True{}
    case KL.Vanished{}:
      False{}
    case KL.Owner{alive}:
      False{}
    case KL.NoOwner{age}:
      False{}

law kernel_lock_got_iff_linked:
  for x: KL.Seen
  {kl_got(KL.attempt(KL.lock.of(x))) == kl_linked(x) : Bool}

law kernel_lock_busy_while_in_use:
  for a: Nat
  for young: {Nat.is_lt(30000n, a) == False{} : Bool}
  {KL.attempt(KL.lock.of(KL.Owner{True{}})) == KL.Busy{} : KL.End} & {KL.attempt(KL.lock.of(KL.NoOwner{None{}})) == KL.Busy{} : KL.End} & {KL.attempt(KL.lock.of(KL.NoOwner{Some{a}})) == KL.Busy{} : KL.End}

law kernel_lock_frees_stale:
  for a: Nat
  for old: {Nat.is_lt(30000n, a) == True{} : Bool}
  {KL.attempt(KL.lock.of(KL.Owner{False{}})) == KL.Freed{} : KL.End} & {KL.attempt(KL.lock.of(KL.Vanished{})) == KL.Freed{} : KL.End} & {KL.attempt(KL.lock.of(KL.NoOwner{Some{a}})) == KL.Freed{} : KL.End}

def spell_left.kind(k: KL.FileKind, rest: String) -> String:
  match k:
    case KL.Cand{}:
      Wr.put_nat(0n, rest)
    case KL.Aside{}:
      Wr.put_nat(1n, rest)
    case KL.Foreign{}:
      Wr.put_nat(2n, rest)

def spell_left.owner(o: KL.Owner, rest: String) -> String:
  match o:
    case KL.Alive{}:
      Wr.put_bool(True{}, rest)
    case KL.Dead{}:
      Wr.put_bool(False{}, rest)

def spell_left(l: KL.Left, rest: String) -> String:
  match l:
    case KL.Left{k, o}:
      spell_left.kind(k, spell_left.owner(o, rest))

def spell_lefts(ls: List<&2, KL.Left>, rest: String) -> String:
  match ls:
    case Nil{}:
      rest
    case l <> t:
      spell_left(l, spell_lefts(t, rest))

def spell_seen(x: KL.Seen, rest: String) -> String:
  match x:
    case KL.Linked{}:
      Wr.put_nat(0n, rest)
    case KL.Vanished{}:
      Wr.put_nat(1n, rest)
    case KL.Owner{alive}:
      Wr.put_nat(2n, Wr.put_bool(alive, rest))
    case KL.NoOwner{age}:
      match age:
        case None{}:
          Wr.put_nat(3n, Wr.put_nat(0n, rest))
        case Some{a}:
          Wr.put_nat(3n, Wr.put_nat(1n, Wr.put_nat(a, rest)))

def spell_ask(a: KL.Ask) -> String:
  match a:
    case KL.AskPlan{uv, python, env}:
      Wr.put_nat(0n, Wr.put_bool(uv, Wr.put_bool(python, Wr.put_bool(env, ""))))
    case KL.AskSweep{+ls}:
      Wr.put_nat(1n, Wr.put_nat(List.length(&2, KL.Left, ls), spell_lefts(ls, "")))
    case KL.AskLock{x}:
      Wr.put_nat(2n, spell_seen(x, ""))

def ask_fits(a: KL.Ask) -> Bool:
  match a:
    case KL.AskPlan{uv, python, env}:
      True{}
    case KL.AskSweep{ls}:
      LawsBase.wire_fits(List.length(&2, KL.Left, ls))
    case KL.AskLock{x}:
      match x:
        case KL.Linked{}:
          True{}
        case KL.Vanished{}:
          True{}
        case KL.Owner{alive}:
          True{}
        case KL.NoOwner{age}:
          match age:
            case None{}:
              True{}
            case Some{n}:
              LawsBase.wire_fits(n)

def spell_act(x: KL.Act, rest: String) -> String:
  match x:
    case KL.FetchUv{h}:
      Wr.put_nat(0n, Wr.put_bool(h, rest))
    case KL.FetchPython{h}:
      Wr.put_nat(1n, Wr.put_bool(h, rest))
    case KL.MakeEnv{}:
      Wr.put_nat(2n, rest)
    case KL.Run{}:
      Wr.put_nat(3n, rest)

def spell_acts(xs: List<&2, KL.Act>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case x <> t:
      spell_act(x, spell_acts(t, rest))

def spell_bools(xs: List<&2, Bool>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case b <> t:
      Wr.put_bool(b, spell_bools(t, rest))

def spell_end(e: KL.End, rest: String) -> String:
  match e:
    case KL.Got{}:
      Wr.put_nat(0n, rest)
    case KL.Busy{}:
      Wr.put_nat(1n, rest)
    case KL.Freed{}:
      Wr.put_nat(2n, rest)
    case KL.Crash{}:
      Wr.put_nat(3n, rest)

def spell_answer(a: KL.Ask) -> String:
  match a:
    case KL.AskPlan{uv, python, env}:
      +xs = KL.plan(uv, python, env)
      Wr.put_nat(List.length(&2, KL.Act, xs), spell_acts(xs, ""))
    case KL.AskSweep{ls}:
      +bs = KL.keeps(ls)
      Wr.put_nat(List.length(&2, Bool, bs), spell_bools(bs, ""))
    case KL.AskLock{x}:
      spell_end(KL.attempt(KL.lock.of(x)), "")

law kernel_ffi_answers:
  for +a: KL.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FKL.ffi(spell_ask(a)) == spell_answer(a) : String}

law kernel_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FKL.ffi(s)) == False{} : Bool}
  exs a: KL.Ask
  {s == spell_ask(a) : String} & {ask_fits(a) == True{} : Bool}

law kernel_ffi_refuses_one_error:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FKL.ffi(s)) == True{} : Bool}
  {FKL.ffi(s) == Wr.err("kernel_local: malformed request") : String}

law kernel_ffi_example:
  {FKL.ffi("0,FFF") == "4,0,T1,T2,3," : String} &
  {FKL.ffi("0,TTT") == "1,3," : String} &
  {FKL.ffi("1,3,0,T0,F2,F") == "3,TFT" : String} &
  {FKL.ffi("2,3,1,30001,") == "2," : String} &
  {FKL.ffi("2,2,T") == "1," : String} &
  {LawsBase.wire_opens_err(FKL.ffi("2,2,Tx")) == True{} : Bool}

law kernel_missing_spares_tools:
  for n: Nat
  for uv: Bool
  for python: Bool
  for env: Bool
  for ok: Bool
  {KL.answer(KL.Other{n}, KL.start(uv, python, env, ok)) == KL.Ran{} : KL.Answer}

law kernel_missing_names_failed_step:
  for uv: Bool
  for python: Bool
  for env: Bool
  for absent: {Bool.and(uv, Bool.and(python, env)) == False{} : Bool}
  {KL.answer(KL.Python{}, KL.start(uv, python, env, False{})) == KL.NamesFailed{} : KL.Answer}
def start_spec.ok(ok: Bool) -> KL.Kernel:
  match ok:
    case True{}:
      KL.Up{}
    case False{}:
      KL.Missing{}

def start_spec(uv: Bool, python: Bool, env: Bool, ok: Bool) -> KL.Kernel:
  match uv:
    case True{}:
      match python:
        case True{}:
          match env:
            case True{}:
              KL.Up{}
            case False{}:
              start_spec.ok(ok)
        case False{}:
          start_spec.ok(ok)
    case False{}:
      start_spec.ok(ok)

law kernel_start_exact:
  for uv: Bool
  for python: Bool
  for env: Bool
  for ok: Bool
  {KL.start(uv, python, env, ok) == start_spec(uv, python, env, ok) : KL.Kernel}

def answer_spec(t: KL.Call, k: KL.Kernel) -> KL.Answer:
  match t:
    case KL.Python{}:
      match k:
        case KL.Up{}:
          KL.Ran{}
        case KL.Missing{}:
          KL.NamesFailed{}
    case KL.Other{n}:
      KL.Ran{}

law kernel_answer_exact:
  for t: KL.Call
  for k: KL.Kernel
  {KL.answer(t, k) == answer_spec(t, k) : KL.Answer}

def fetching_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          True{}
        case KL.FetchPython{h}:
          True{}
        case KL.MakeEnv{}:
          fetching_spec(t)
        case KL.Run{}:
          fetching_spec(t)

def fetches_uv_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          True{}
        case KL.FetchPython{h}:
          fetches_uv_spec(t)
        case KL.MakeEnv{}:
          fetches_uv_spec(t)
        case KL.Run{}:
          fetches_uv_spec(t)

def fetches_python_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          fetches_python_spec(t)
        case KL.FetchPython{h}:
          True{}
        case KL.MakeEnv{}:
          fetches_python_spec(t)
        case KL.Run{}:
          fetches_python_spec(t)

def makes_env_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          makes_env_spec(t)
        case KL.FetchPython{h}:
          makes_env_spec(t)
        case KL.MakeEnv{}:
          True{}
        case KL.Run{}:
          makes_env_spec(t)

def verified_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          match h:
            case True{}:
              verified_spec(t)
            case False{}:
              False{}
        case KL.FetchPython{h}:
          match h:
            case True{}:
              verified_spec(t)
            case False{}:
              False{}
        case KL.MakeEnv{}:
          verified_spec(t)
        case KL.Run{}:
          verified_spec(t)

def ready_spec(xs: List<&2, KL.Act>, +uv: Bool, +python: Bool, +env: Bool) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          ready_spec(t, True{}, python, env)
        case KL.FetchPython{h}:
          match uv:
            case True{}:
              ready_spec(t, True{}, True{}, env)
            case False{}:
              False{}
        case KL.MakeEnv{}:
          match uv:
            case True{}:
              match python:
                case True{}:
                  ready_spec(t, True{}, True{}, True{})
                case False{}:
                  False{}
            case False{}:
              False{}
        case KL.Run{}:
          match python:
            case True{}:
              match env:
                case True{}:
                  ready_spec(t, uv, True{}, True{})
                case False{}:
                  False{}
            case False{}:
              False{}

def ends_started_spec(xs: List<&2, KL.Act>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case x <> t:
      match x:
        case KL.FetchUv{h}:
          ends_started_spec(t)
        case KL.FetchPython{h}:
          ends_started_spec(t)
        case KL.MakeEnv{}:
          ends_started_spec(t)
        case KL.Run{}:
          match t:
            case Nil{}:
              True{}
            case y <> u:
              False{}

def own_left_spec(e: KL.End) -> Nat:
  match e:
    case KL.Got{}:
      0n
    case KL.Busy{}:
      0n
    case KL.Freed{}:
      0n
    case KL.Crash{}:
      1n

law kernel_terms_exact:
  for xs: List<&2, KL.Act>
  for uv: Bool
  for python: Bool
  for env: Bool
  for e: KL.End
  {KL.acts.fetching(xs) == fetching_spec(xs) : Bool} & {KL.acts.fetches_uv(xs) == fetches_uv_spec(xs) : Bool} & {KL.acts.fetches_python(xs) == fetches_python_spec(xs) : Bool} & {KL.acts.makes_env(xs) == makes_env_spec(xs) : Bool} & {KL.acts.verified(xs) == verified_spec(xs) : Bool} & {KL.acts.ready(xs, uv, python, env) == ready_spec(xs, uv, python, env) : Bool} & {KL.acts.ends_started(xs) == ends_started_spec(xs) : Bool} & {KL.own_left(e) == own_left_spec(e) : Nat}

def dead_one(l: KL.Left) -> Nat:
  match l:
    case KL.Left{k, o}:
      match k:
        case KL.Cand{}:
          match o:
            case KL.Alive{}:
              0n
            case KL.Dead{}:
              1n
        case KL.Aside{}:
          match o:
            case KL.Alive{}:
              0n
            case KL.Dead{}:
              1n
        case KL.Foreign{}:
          0n

def dead_spec(ls: List<&2, KL.Left>) -> Nat:
  match ls:
    case Nil{}:
      0n
    case l <> t:
      Nat.add(dead_one(l), dead_spec(t))

def live_spec(ls: List<&2, KL.Left>) -> Nat:
  match ls:
    case Nil{}:
      0n
    case l <> t:
      Nat.add(Nat.sub(1n, dead_one(l)), live_spec(t))

def keep_spec.owner(o: KL.Owner) -> Bool:
  match o:
    case KL.Alive{}:
      True{}
    case KL.Dead{}:
      False{}

def keep_spec(l: KL.Left) -> Bool:
  match l:
    case KL.Left{k, o}:
      match k:
        case KL.Cand{}:
          keep_spec.owner(o)
        case KL.Aside{}:
          keep_spec.owner(o)
        case KL.Foreign{}:
          True{}

def sweep_spec.cons(b: Bool, l: KL.Left, t: List<&2, KL.Left>) -> List<&2, KL.Left>:
  match b:
    case True{}:
      l <> t
    case False{}:
      t

def sweep_spec(ls: List<&2, KL.Left>) -> List<&2, KL.Left>:
  match ls:
    case Nil{}:
      Nil{}
    case +l <> t:
      sweep_spec.cons(keep_spec(l), l, sweep_spec(t))

law kernel_sweep_terms_exact:
  for ls: List<&2, KL.Left>
  {KL.sweep(ls) == sweep_spec(ls) : List<&2, KL.Left>} & {KL.lefts.dead(ls) == dead_spec(ls) : Nat} & {KL.lefts.live(ls) == live_spec(ls) : Nat}
