import Base
import ../../bend/screen.bend as Sc

def tx_st_eq(a: Sc.St, b: Sc.St) -> Bool:
  match a b:
    case Sc.Active{} Sc.Active{}:
      True{}
    case Sc.Active{} Sc.Final{}:
      False{}
    case Sc.Active{} Sc.Comm{}:
      False{}
    case Sc.Final{} Sc.Active{}:
      False{}
    case Sc.Final{} Sc.Final{}:
      True{}
    case Sc.Final{} Sc.Comm{}:
      False{}
    case Sc.Comm{} Sc.Active{}:
      False{}
    case Sc.Comm{} Sc.Final{}:
      False{}
    case Sc.Comm{} Sc.Comm{}:
      True{}

def tx_active(s: Sc.St) -> Bool:
  match s:
    case Sc.Active{}:
      True{}
    case Sc.Final{}:
      False{}
    case Sc.Comm{}:
      False{}

def tx_final(s: Sc.St) -> Bool:
  match s:
    case Sc.Active{}:
      False{}
    case Sc.Final{}:
      True{}
    case Sc.Comm{}:
      False{}

def tx_comm(s: Sc.St) -> Bool:
  match s:
    case Sc.Active{}:
      False{}
    case Sc.Final{}:
      False{}
    case Sc.Comm{}:
      True{}

def tx_ids(bs: List<&2, Sc.Blk>) -> List<&2, Nat>:
  match bs:
    case Nil{}:
      Nil{}
    case b <> rest:
      match b:
        case Sc.Blk{i, s, l}:
          i <> tx_ids(rest)

def tx_from(c: Nat, +n: Nat) -> List<&2, Nat>:
  match c:
    case 0n:
      Nil{}
    case 1n+d:
      n <> tx_from(d, 1n+n)

def tx_opens(es: List<&2, Sc.Ev>) -> Nat:
  match es:
    case Nil{}:
      0n
    case e <> rest:
      match e:
        case Sc.Open{}:
          1n+tx_opens(rest)
        case Sc.Grow{x, k}:
          tx_opens(rest)
        case Sc.Fin{x}:
          tx_opens(rest)
        case Sc.Flush{}:
          tx_opens(rest)
        case Sc.Resize{v}:
          tx_opens(rest)

def tx_ids_next(t: Sc.Tx) -> List<&2, Nat> & Nat:
  match t:
    case Sc.Tx{bs, n, w}:
      (tx_ids(bs), n)

law tx_ids_count_opens:
  for es: List<&2, Sc.Ev>
  for +bs: List<&2, Sc.Blk>
  for +n: Nat
  for +w: Nat
  {tx_ids_next(Sc.run(es, Sc.Tx{bs, n, w})) == (List.append(&2, Nat, tx_ids(bs), tx_from(tx_opens(es), n)), Nat.add(tx_opens(es), n)) : List<&2, Nat> & Nat}

def tx_same(b: Sc.Blk, c: Sc.Blk) -> Bool:
  match b c:
    case Sc.Blk{i, s, l} Sc.Blk{j, t, m}:
      Bool.and(Nat.is_eq(i, j), Bool.and(tx_st_eq(s, t), Nat.is_eq(l, m)))

def tx_none(cs: List<&2, Sc.Blk>) -> Bool:
  match cs:
    case Nil{}:
      True{}
    case Con{c, cr}:
      False{}

def tx_fresh_after(bs: List<&2, Sc.Blk>, cs: List<&2, Sc.Blk>) -> Bool:
  match bs cs:
    case Nil{} Nil{}:
      False{}
    case Nil{} Con{c, cr}:
      match c:
        case Sc.Blk{i, s, l}:
          Bool.and(tx_active(s), Bool.and(Nat.is_eq(l, 0n), tx_none(cr)))
    case Con{b, br} Nil{}:
      False{}
    case Con{b, br} Con{c, cr}:
      Bool.and(tx_same(b, c), tx_fresh_after(br, cr))

law tx_open_appends_fresh:
  for +t: Sc.Tx
  {tx_fresh_after(Sc.Tx.blocks(t), Sc.Tx.blocks(Sc.step(t, Sc.Open{}))) == True{} : Bool}

def tx_cap() -> Nat:
  4294967295n

def tx_grown.of(fits: Bool, past: Bool, +l: Nat, k: Nat, c: Nat) -> Nat:
  match fits:
    case True{}:
      Nat.add(l, k)
    case False{}:
      match past:
        case True{}:
          l
        case False{}:
          c

def tx_grown(+l: Nat, +k: Nat) -> Nat:
  tx_grown.of(Nat.is_le(Nat.add(l, k), tx_cap()), Nat.is_lt(tx_cap(), l), l, k, tx_cap())

def tx_grew.len(hit: Bool, +l: Nat, k: Nat) -> Nat:
  match hit:
    case True{}:
      tx_grown(l, k)
    case False{}:
      l

def tx_grew.at(hit: Bool, +i: Nat, +s: Sc.St, l: Nat, j: Nat, t: Sc.St, m: Nat, k: Nat) -> Bool:
  Bool.and(Nat.is_eq(i, j), Bool.and(tx_st_eq(s, t), Nat.is_eq(m, tx_grew.len(Bool.and(hit, tx_active(s)), l, k))))

def tx_grew.blk(+x: Nat, k: Nat, b: Sc.Blk, c: Sc.Blk) -> Bool:
  match b c:
    case Sc.Blk{+i, s, l} Sc.Blk{j, t, m}:
      tx_grew.at(Nat.is_eq(i, x), i, s, l, j, t, m, k)

def tx_grew(+x: Nat, +k: Nat, bs: List<&2, Sc.Blk>, cs: List<&2, Sc.Blk>) -> Bool:
  match bs cs:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{c, cr}:
      False{}
    case Con{b, br} Nil{}:
      False{}
    case Con{b, br} Con{c, cr}:
      Bool.and(tx_grew.blk(x, k, b, c), tx_grew(x, k, br, cr))

law tx_grow_lengthens:
  for +t: Sc.Tx
  for +x: Nat
  for +k: Nat
  {tx_grew(x, k, Sc.Tx.blocks(t), Sc.Tx.blocks(Sc.step(t, Sc.Grow{x, k}))) == True{} : Bool}

def tx_finished.at(+hit: Bool, +i: Nat, +s: Sc.St, +l: Nat, j: Nat, +t: Sc.St, m: Nat) -> Bool:
  Bool.and(Nat.is_eq(i, j), Bool.and(Nat.is_eq(l, m), Bool.and(Bool.or(tx_st_eq(s, t), Bool.and(hit, Bool.and(tx_active(s), tx_final(t)))), Bool.or(Bool.not(hit), Bool.not(tx_active(t))))))

def tx_finished.blk(+x: Nat, b: Sc.Blk, c: Sc.Blk) -> Bool:
  match b c:
    case Sc.Blk{+i, s, l} Sc.Blk{j, t, m}:
      tx_finished.at(Nat.is_eq(i, x), i, s, l, j, t, m)

def tx_finished(+x: Nat, bs: List<&2, Sc.Blk>, cs: List<&2, Sc.Blk>) -> Bool:
  match bs cs:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{c, cr}:
      False{}
    case Con{b, br} Nil{}:
      False{}
    case Con{b, br} Con{c, cr}:
      Bool.and(tx_finished.blk(x, b, c), tx_finished(x, br, cr))

law tx_fin_finishes:
  for +t: Sc.Tx
  for +x: Nat
  {tx_finished(x, Sc.Tx.blocks(t), Sc.Tx.blocks(Sc.step(t, Sc.Fin{x}))) == True{} : Bool}

def tx_committed.blk(b: Sc.Blk, c: Sc.Blk) -> Bool:
  match b c:
    case Sc.Blk{i, +s, l} Sc.Blk{j, +t, m}:
      Bool.and(Nat.is_eq(i, j), Bool.and(Nat.is_eq(l, m), Bool.or(tx_st_eq(s, t), Bool.and(tx_final(s), tx_comm(t)))))

def tx_committed(bs: List<&2, Sc.Blk>, cs: List<&2, Sc.Blk>) -> Bool:
  match bs cs:
    case Nil{} Nil{}:
      True{}
    case Nil{} Con{c, cr}:
      False{}
    case Con{b, br} Nil{}:
      False{}
    case Con{b, br} Con{c, cr}:
      Bool.and(tx_committed.blk(b, c), tx_committed(br, cr))

law tx_flush_only_commits:
  for +t: Sc.Tx
  {tx_committed(Sc.Tx.blocks(t), Sc.Tx.blocks(Sc.step(t, Sc.Flush{}))) == True{} : Bool}
