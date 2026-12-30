import Base
import ../../bend/package_source.bend as Ps
import ../../bend/ffi_package_source.bend as FPs
import ../../bend/wire.bend as Wr
import ../base.bend as LawsBase

def ps_w_ms(m: Maybe<&2, String>, rest: String) -> String:
  match m:
    case None{}:
      Wr.put_nat(0n, rest)
    case Some{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))

def ps_w_part(p: Ps.Part, rest: String) -> String:
  match p:
    case Ps.PHost{}:
      Wr.put_nat(0n, rest)
    case Ps.PPath{}:
      Wr.put_nat(1n, rest)
    case Ps.PRef{}:
      Wr.put_nat(2n, rest)
    case Ps.PClone{}:
      Wr.put_nat(3n, rest)
    case Ps.PSpec{}:
      Wr.put_nat(4n, rest)
    case Ps.PName{}:
      Wr.put_nat(5n, rest)

def ps_w_defect(d: Ps.Defect, rest: String) -> String:
  match d:
    case Ps.DEmpty{}:
      Wr.put_nat(0n, rest)
    case Ps.DEmptySeg{}:
      Wr.put_nat(1n, rest)
    case Ps.DDot{}:
      Wr.put_nat(2n, rest)
    case Ps.DDrive{}:
      Wr.put_nat(3n, rest)
    case Ps.DBackslash{}:
      Wr.put_nat(4n, rest)
    case Ps.DControl{}:
      Wr.put_nat(5n, rest)
    case Ps.DDash{}:
      Wr.put_nat(6n, rest)
    case Ps.DSlash{}:
      Wr.put_nat(7n, rest)

def ps_w_flaw(f: Ps.Flaw, rest: String) -> String:
  match f:
    case Ps.Flaw{p, d}:
      ps_w_part(p, ps_w_defect(d, rest))

def ps_w_git(g: Ps.GitSrc, rest: String) -> String:
  match g:
    case Ps.GitSrc{repo, h, p, r, n}:
      Wr.put_str(repo, Wr.put_str(h, Wr.put_str(p, ps_w_ms(r, Wr.put_bool(n, rest)))))

def ps_w_src(x: Ps.Src) -> String:
  match x:
    case Ps.SrcNpm{m}:
      match m:
        case Ps.NpmSrc{spec, name, n}:
          Wr.put_nat(0n, Wr.put_str(spec, Wr.put_str(name, Wr.put_bool(n, ""))))
    case Ps.SrcGit{g}:
      Wr.put_nat(1n, ps_w_git(g, ""))
    case Ps.SrcLocal{p}:
      Wr.put_nat(2n, Wr.put_str(p, ""))

def ps_w_parsed(a: Ps.Parsed) -> String:
  match a:
    case Ps.Parsed{x}:
      Wr.put_nat(0n, ps_w_src(x))
    case Ps.Refused{f}:
      Wr.put_nat(1n, ps_w_flaw(f, ""))

def ps_w_gitans(a: Ps.GitAns) -> String:
  match a:
    case Ps.NoGit{}:
      Wr.put_nat(0n, "")
    case Ps.IsGit{g}:
      Wr.put_nat(1n, ps_w_git(g, ""))
    case Ps.BadGit{f}:
      Wr.put_nat(2n, ps_w_flaw(f, ""))

def ps_w_spec(n: Ps.NpmSpec) -> String:
  match n:
    case Ps.NpmSpec{name, v}:
      Wr.put_str(name, ps_w_ms(v, ""))

def ps_w_req(q: FPs.Req, rest: String) -> String:
  match q:
    case FPs.QSource{x}:
      Wr.put_nat(0n, Wr.put_str(x, rest))
    case FPs.QGit{x}:
      Wr.put_nat(1n, Wr.put_str(x, rest))
    case FPs.QLocal{x}:
      Wr.put_nat(2n, Wr.put_str(x, rest))
    case FPs.QNpm{x}:
      Wr.put_nat(3n, Wr.put_str(x, rest))
    case FPs.QPart{p}:
      Wr.put_nat(4n, ps_w_part(p, rest))
    case FPs.QDefect{d}:
      Wr.put_nat(5n, ps_w_defect(d, rest))
    case FPs.QError{x, f}:
      Wr.put_nat(6n, Wr.put_str(x, ps_w_flaw(f, rest)))

def ps_w_reply(q: FPs.Req) -> String:
  match q:
    case FPs.QSource{x}:
      ps_w_parsed(Ps.source(x))
    case FPs.QGit{x}:
      ps_w_gitans(Ps.git(x))
    case FPs.QLocal{x}:
      Wr.put_bool(Ps.local(x), "")
    case FPs.QNpm{x}:
      ps_w_spec(Ps.npm_spec(x))
    case FPs.QPart{p}:
      Wr.put_str(Ps.part_text(p), "")
    case FPs.QDefect{d}:
      Wr.put_str(Ps.defect_text(d), "")
    case FPs.QError{x, f}:
      Wr.put_str(Ps.error_text(x, f), "")

def ps_fit_str(s: String) -> Bool:
  LawsBase.wire_fits(String.length(s))

def ps_fit_req(q: FPs.Req) -> Bool:
  match q:
    case FPs.QSource{x}:
      ps_fit_str(x)
    case FPs.QGit{x}:
      ps_fit_str(x)
    case FPs.QLocal{x}:
      ps_fit_str(x)
    case FPs.QNpm{x}:
      ps_fit_str(x)
    case FPs.QPart{p}:
      True{}
    case FPs.QDefect{d}:
      True{}
    case FPs.QError{x, f}:
      ps_fit_str(x)

law package_source_entry_answers:
  for +q: FPs.Req
  for fit: {ps_fit_req(q) == True{} : Bool}
  {FPs.ffi(ps_w_req(q, "")) == ps_w_reply(q) : String}

law package_source_entry_left_over:
  for +q: FPs.Req
  for +c: Char
  for +t: String
  for fit: {ps_fit_req(q) == True{} : Bool}
  {FPs.ffi(ps_w_req(q, SCon{c, t})) == Wr.err("package_source: malformed request") : String}

law package_source_entry_exact:
  for +s: String
  for ok: {LawsBase.wire_opens_err(FPs.ffi(s)) == False{} : Bool}
  exs q: FPs.Req
  {s == ps_w_req(q, "") : String} & {ps_fit_req(q) == True{} : Bool}

law package_source_entry_refuses:
  for +s: String
  for bad: {LawsBase.wire_opens_err(FPs.ffi(s)) == True{} : Bool}
  {FPs.ffi(s) == Wr.err("package_source: malformed request") : String}

law package_source_entry_example:
  {[FPs.ffi("0,7,npm:a@1"), FPs.ffi("0,1,x"), FPs.ffi("0,5,npm:-"), FPs.ffi("1,18,git:git@h.io:u/r@v"), FPs.ffi("1,1,x"), FPs.ffi("1,13,git:h.io/a/.."), FPs.ffi("2,4,ssh:"), FPs.ffi("3,3,a@1"), FPs.ffi("4,3,"), FPs.ffi("5,7,"), FPs.ffi("6,1,x5,1,"), FPs.ffi("4,6,"), FPs.ffi("5,8,"), FPs.ffi("7,"), FPs.ffi("2,1,xy")] == ["0,0,3,a@11,aT", "0,2,1,x", "1,4,6,", "1,12,git@h.io:u/r4,h.io3,u/r1,1,vT", "0,", "2,1,2,", "F", "1,a1,1,1", "13,git clone URL", "12,contains '/'", "68,Invalid package source x: npm package name has an empty path segment", Wr.err("package_source: malformed request"), Wr.err("package_source: malformed request"), Wr.err("package_source: malformed request"), Wr.err("package_source: malformed request")] : List<&2, String>}
