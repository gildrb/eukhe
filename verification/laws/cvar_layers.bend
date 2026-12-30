import Base
import ../bend/cvar.bend as Cv
import ../bend/ffi_cvar_layers.bend as FCL
import ../bend/wire.bend as Wr
import ./base.bend as LawsBase

def spell_val(v: Cv.Val, rest: String) -> String:
  match v:
    case Cv.VNat{n}:
      Wr.put_nat(0n, Wr.put_nat(n, rest))
    case Cv.VBool{b}:
      Wr.put_nat(1n, Wr.put_bool(b, rest))

def spell_mval(m: Maybe<&2, Cv.Val>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{v}:
      Wr.put_nat(1n, spell_val(v, rest))

def spell_ty(t: Cv.Ty, rest: String) -> String:
  match t:
    case Cv.TNat{}:
      Wr.put_nat(0n, rest)
    case Cv.TBool{}:
      Wr.put_nat(1n, rest)

def spell_scope(c: Cv.Scope, rest: String) -> String:
  match c:
    case Cv.Global{}:
      Wr.put_nat(0n, rest)
    case Cv.Local{}:
      Wr.put_nat(1n, rest)

def spell_decl(d: Cv.Decl, rest: String) -> String:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      Wr.put_nat(i, spell_ty(t, spell_scope(c, Wr.put_bool(p, Wr.put_bool(r, spell_val(v, rest))))))

def spell_decls.items(ds: List<&2, Cv.Decl>, rest: String) -> String:
  match ds:
    case Nil{}:
      rest
    case d <> t:
      spell_decl(d, spell_decls.items(t, rest))

def spell_decls(+ds: List<&2, Cv.Decl>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.Decl, ds), spell_decls.items(ds, rest))

def spell_bind(b: Cv.Bind, rest: String) -> String:
  match b:
    case Cv.Bind{i, v}:
      Wr.put_nat(i, spell_val(v, rest))

def spell_binds.items(bs: List<&2, Cv.Bind>, rest: String) -> String:
  match bs:
    case Nil{}:
      rest
    case b <> t:
      spell_bind(b, spell_binds.items(t, rest))

def spell_binds(+bs: List<&2, Cv.Bind>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.Bind, bs), spell_binds.items(bs, rest))

def spell_ag(a: Cv.Ag, rest: String) -> String:
  match a:
    case Cv.Ag{p, s}:
      spell_binds(p, spell_binds(s, rest))

def spell_ags.items(fs: List<&2, Cv.Ag>, rest: String) -> String:
  match fs:
    case Nil{}:
      rest
    case a <> t:
      spell_ag(a, spell_ags.items(t, rest))

def spell_ags(+fs: List<&2, Cv.Ag>, rest: String) -> String:
  Wr.put_nat(List.length(&2, Cv.Ag, fs), spell_ags.items(fs, rest))

def spell_layer(l: Cv.Layer, rest: String) -> String:
  match l:
    case Cv.Config{}:
      Wr.put_nat(0n, rest)
    case Cv.Agent{}:
      Wr.put_nat(1n, rest)

def spell_flag(f: Cv.Flag, rest: String) -> String:
  match f:
    case Cv.Persist{}:
      Wr.put_nat(0n, rest)
    case Cv.Replicate{}:
      Wr.put_nat(1n, rest)

def spell_ask(a: FCL.Ask) -> String:
  match a:
    case FCL.AskRegistry{ds}:
      Wr.put_nat(0n, spell_decls(ds, ""))
    case FCL.AskValues{ds, c, f}:
      Wr.put_nat(1n, spell_decls(ds, spell_binds(c, spell_ags(f, ""))))
    case FCL.AskToggle{ds, c, f, l, x}:
      Wr.put_nat(2n, spell_decls(ds, spell_binds(c, spell_ags(f, spell_layer(l, Wr.put_nat(x, ""))))))
    case FCL.AskCheck{ds, l, b}:
      Wr.put_nat(3n, spell_decls(ds, spell_layer(l, spell_bind(b, ""))))
    case FCL.AskWritten{ds, ss, g}:
      Wr.put_nat(4n, spell_decls(ds, spell_binds(ss, spell_flag(g, ""))))
    case FCL.AskDocument{ds, m, g}:
      Wr.put_nat(5n, spell_decls(ds, spell_binds(m, spell_binds(g, ""))))

def spell_refusal(f: Cv.Refusal, rest: String) -> String:
  match f:
    case Cv.Accept{}:
      Wr.put_nat(0n, rest)
    case Cv.Twice{i}:
      Wr.put_nat(1n, Wr.put_nat(i, rest))
    case Cv.BadInit{i}:
      Wr.put_nat(2n, Wr.put_nat(i, rest))

def spell_tog(t: Cv.Tog, rest: String) -> String:
  match t:
    case Cv.TgUndeclared{}:
      Wr.put_nat(0n, rest)
    case Cv.TgGlobal{}:
      Wr.put_nat(1n, rest)
    case Cv.TgNotBool{}:
      Wr.put_nat(2n, rest)
    case Cv.TgFlip{b}:
      Wr.put_nat(3n, spell_bind(b, rest))

def spell_check(c: Cv.Check, rest: String) -> String:
  match c:
    case Cv.CkUndeclared{}:
      Wr.put_nat(0n, rest)
    case Cv.CkGlobal{}:
      Wr.put_nat(1n, rest)
    case Cv.CkType{}:
      Wr.put_nat(2n, rest)
    case Cv.CkFine{}:
      Wr.put_nat(3n, rest)

def spell_values.items(xs: List<&2, Cv.Decl>, +ds: List<&2, Cv.Decl>, +cfg: List<&2, Cv.Bind>, +fam: List<&2, Cv.Ag>, rest: String) -> String:
  match xs:
    case Nil{}:
      rest
    case Cv.Decl{+i, t, c, p, r, v} <> u:
      spell_mval(Cv.value(ds, cfg, fam, i), spell_mval(Cv.layered(ds, cfg, fam, i), spell_values.items(u, ds, cfg, fam, rest)))

def spell_answer(a: FCL.Ask) -> String:
  match a:
    case FCL.AskRegistry{ds}:
      spell_refusal(Cv.refusal(ds), "")
    case FCL.AskValues{+ds, c, f}:
      Wr.put_nat(List.length(&2, Cv.Decl, ds), spell_values.items(ds, ds, c, f, ""))
    case FCL.AskToggle{ds, c, f, l, x}:
      spell_tog(Cv.tog(ds, c, f, l, x), "")
    case FCL.AskCheck{ds, l, b}:
      spell_check(Cv.check(ds, l, b), "")
    case FCL.AskWritten{ds, ss, g}:
      spell_binds(Cv.written(ss, ds, g), "")
    case FCL.AskDocument{ds, m, g}:
      spell_binds(Cv.document(ds, m, g), "")

def val_fits(v: Cv.Val) -> Bool:
  match v:
    case Cv.VNat{n}:
      LawsBase.wire_fits(n)
    case Cv.VBool{b}:
      True{}

def decl_fits(d: Cv.Decl) -> Bool:
  match d:
    case Cv.Decl{i, t, c, p, r, v}:
      Bool.and(LawsBase.wire_fits(i), val_fits(v))

def decls_all(ds: List<&2, Cv.Decl>) -> Bool:
  match ds:
    case Nil{}:
      True{}
    case d <> t:
      Bool.and(decl_fits(d), decls_all(t))

def decls_fit(+ds: List<&2, Cv.Decl>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.Decl, ds)), decls_all(ds))

def bind_fits(b: Cv.Bind) -> Bool:
  match b:
    case Cv.Bind{i, v}:
      Bool.and(LawsBase.wire_fits(i), val_fits(v))

def binds_all(bs: List<&2, Cv.Bind>) -> Bool:
  match bs:
    case Nil{}:
      True{}
    case b <> t:
      Bool.and(bind_fits(b), binds_all(t))

def binds_fit(+bs: List<&2, Cv.Bind>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.Bind, bs)), binds_all(bs))

def ag_fits(a: Cv.Ag) -> Bool:
  match a:
    case Cv.Ag{p, s}:
      Bool.and(binds_fit(p), binds_fit(s))

def ags_all(fs: List<&2, Cv.Ag>) -> Bool:
  match fs:
    case Nil{}:
      True{}
    case a <> t:
      Bool.and(ag_fits(a), ags_all(t))

def ags_fit(+fs: List<&2, Cv.Ag>) -> Bool:
  Bool.and(LawsBase.wire_fits(List.length(&2, Cv.Ag, fs)), ags_all(fs))

def ask_fits(a: FCL.Ask) -> Bool:
  match a:
    case FCL.AskRegistry{ds}:
      decls_fit(ds)
    case FCL.AskValues{ds, c, f}:
      Bool.and(decls_fit(ds), Bool.and(binds_fit(c), ags_fit(f)))
    case FCL.AskToggle{ds, c, f, l, x}:
      Bool.and(decls_fit(ds), Bool.and(binds_fit(c), Bool.and(ags_fit(f), LawsBase.wire_fits(x))))
    case FCL.AskCheck{ds, l, b}:
      Bool.and(decls_fit(ds), bind_fits(b))
    case FCL.AskWritten{ds, ss, g}:
      Bool.and(decls_fit(ds), binds_fit(ss))
    case FCL.AskDocument{ds, m, g}:
      Bool.and(decls_fit(ds), Bool.and(binds_fit(m), binds_fit(g)))

law cvar_layers_ffi_answers:
  for +a: FCL.Ask
  for fits: {ask_fits(a) == True{} : Bool}
  {FCL.ffi(spell_ask(a)) == spell_answer(a) : String}

law cvar_layers_ffi_reads_only_requests:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FCL.ffi(s)) == False{} : Bool}
  exs a: FCL.Ask
  {(s, (ask_fits(a), FCL.ffi(s))) == (spell_ask(a), (True{}, spell_answer(a))) : String & (Bool & String)}

law cvar_layers_ffi_error_text:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FCL.ffi(s)) == True{} : Bool}
  {FCL.ffi(s) == SCon{'E', SCon{' ', "cvar_layers: malformed request"}} : String}

law cvar_layers_ffi_example:
  {FCL.ffi("0,2,0,1,1,TF1,F0,0,1,FF0,0,") == "1,0," : String} &
  {FCL.ffi("1,1,0,1,1,TF1,F0,1,0,1,0,1,T") == "1,1,1,T1,1,T" : String} &
  {FCL.ffi("2,1,0,1,1,TF1,F0,1,0,1,0,1,T1,0,") == "3,0,1,F" : String} &
  {FCL.ffi("3,1,0,1,1,TF1,F1,0,0,7,") == "2," : String} &
  {FCL.ffi("0,0,0,") == SCon{'E', SCon{' ', "cvar_layers: malformed request"}} : String}

law cvar_layers_fits_example:
  {ask_fits(FCL.AskRegistry{[Cv.Decl{0n, Cv.TBool{}, Cv.Local{}, True{}, False{}, Cv.VBool{False{}}}]}) == True{} : Bool} &
  {ask_fits(FCL.AskValues{[Cv.Decl{0n, Cv.TNat{}, Cv.Global{}, False{}, True{}, Cv.VNat{0n}}], [Cv.Bind{0n, Cv.VNat{1n}}], [Cv.Ag{[Cv.Bind{0n, Cv.VNat{2n}}], Nil{}}]}) == True{} : Bool} &
  {ask_fits(FCL.AskToggle{Nil{}, Nil{}, Nil{}, Cv.Agent{}, 3n}) == True{} : Bool} &
  {ask_fits(FCL.AskCheck{Nil{}, Cv.Config{}, Cv.Bind{1n, Cv.VBool{True{}}}}) == True{} : Bool} &
  {ask_fits(FCL.AskWritten{Nil{}, [Cv.Bind{1n, Cv.VNat{4n}}], Cv.Persist{}}) == True{} : Bool} &
  {ask_fits(FCL.AskDocument{Nil{}, [Cv.Bind{1n, Cv.VNat{4n}}], [Cv.Bind{2n, Cv.VBool{False{}}}]}) == True{} : Bool}
