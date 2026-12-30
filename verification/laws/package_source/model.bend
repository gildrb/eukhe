import Base
import ../../bend/package_source.bend as Ps

def ps_in(+x: U32, xs: List<&2, U32>) -> Bool:
  match xs:
    case Nil{}:
      False{}
    case y <> rest:
      Bool.or(U32.is_eq(x, y), ps_in(x, rest))

def ps_ws() -> List<&2, U32>:
  [9, 10, 11, 12, 13, 32, 133, 160, 5760, 8192, 8193, 8194, 8195, 8196, 8197, 8198, 8199, 8200, 8201, 8202, 8232, 8233, 8239, 8287, 12288]

def ps_white(c: Char) -> Bool:
  ps_in(Char.to_u32(c), ps_ws())

def ps_blank(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(ps_white(c), ps_blank(t))

def ps_has(s: String, +x: Char) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(Char.is_eq(c, x), ps_has(t, x))

def ps_control(c: Char) -> Bool:
  match c:
    case Chr{+x}:
      Bool.or(U32.is_le(x, 31), Bool.and(U32.is_ge(x, 127), U32.is_le(x, 159)))

def ps_clean(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+c, t}:
      Bool.and(Bool.not(Bool.or(ps_control(c), Char.is_eq(c, Chr{92}))), ps_clean(t))

def ps_arg_ok(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, +t}:
      Bool.and(Bool.not(Char.is_eq(c, '-')), ps_clean(SCon{c, t}))

def ps_seg_ok(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{+c, +t}:
      Bool.and(Bool.not(Bool.or(String.eq(SCon{c, t}, "."), String.eq(SCon{c, t}, ".."))), Bool.not(Bool.and(Char.is_alpha(c), String.starts_with(t, ":"))))

def ps_segs_ok(xs: List<&2, String>) -> Bool:
  match xs:
    case Nil{}:
      True{}
    case x <> t:
      Bool.and(ps_seg_ok(x), ps_segs_ok(t))

def ps_rel_ok(+s: String) -> Bool:
  Bool.and(ps_arg_ok(s), ps_segs_ok(String.split(s, '/')))

def ps_auth_ok.at(b: Bool, t: String, r: Bool) -> Bool:
  match b:
    case True{}:
      Bool.not(String.starts_with(String.drop(t, 2n), "-"))
    case False{}:
      r

def ps_auth_ok(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{+c, +t}:
      ps_auth_ok.at(String.starts_with(SCon{c, t}, "://"), t, ps_auth_ok(t))

def ps_ref_ok(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      True{}
    case Some{r}:
      ps_arg_ok(r)

def ps_git_ok(g: Ps.GitSrc) -> Bool:
  match g:
    case Ps.GitSrc{+repo, +h, p, r, n}:
      Bool.and(Bool.not(ps_has(h, '/')), Bool.and(ps_rel_ok(h), Bool.and(ps_rel_ok(p), Bool.and(ps_ref_ok(r), Bool.and(ps_arg_ok(repo), ps_auth_ok(repo))))))

def ps_src_ok(x: Ps.Src) -> Bool:
  match x:
    case Ps.SrcNpm{m}:
      match m:
        case Ps.NpmSrc{spec, name, n}:
          Bool.and(ps_arg_ok(spec), ps_rel_ok(name))
    case Ps.SrcGit{g}:
      ps_git_ok(g)
    case Ps.SrcLocal{p}:
      True{}

def ps_no_at(s: String) -> Bool:
  match s:
    case SNil{}:
      True{}
    case SCon{c, t}:
      Bool.and(Bool.not(Char.is_eq(c, '@')), ps_no_at(t))

law package_source_git_safe:
  for +s: String
  for +g: Ps.GitSrc
  for got: {Ps.git(s) == Ps.IsGit{g} : Ps.GitAns}
  {ps_git_ok(g) == True{} : Bool}

law package_source_source_safe:
  for +s: String
  for +x: Ps.Src
  for got: {Ps.source(s) == Ps.Parsed{x} : Ps.Parsed}
  {ps_src_ok(x) == True{} : Bool}

law package_source_git_trims:
  for +w1: String
  for b1: {ps_blank(w1) == True{} : Bool}
  for +s: String
  for +w2: String
  for b2: {ps_blank(w2) == True{} : Bool}
  {Ps.git(String.append(w1, String.append(s, w2))) == Ps.git(s) : Ps.GitAns}

law package_source_local_prefixed:
  for +w: String
  for +b: {ps_blank(w) == True{} : Bool}
  for +x: String
  {Ps.local(String.append(w, String.append("npm:", x))) == False{} : Bool} &
  {Ps.local(String.append(w, String.append("git:", x))) == False{} : Bool} &
  {Ps.local(String.append(w, String.append("github:", x))) == False{} : Bool} &
  {Ps.local(String.append(w, String.append("http:", x))) == False{} : Bool} &
  {Ps.local(String.append(w, String.append("https:", x))) == False{} : Bool} &
  {Ps.local(String.append(w, String.append("ssh:", x))) == False{} : Bool}

law package_source_local_plain:
  for +w: String
  for b: {ps_blank(w) == True{} : Bool}
  for +c: Char
  for cw: {ps_white(c) == False{} : Bool}
  for cn: {Bool.or(Char.is_eq(c, 'n'), Bool.or(Char.is_eq(c, 'g'), Bool.or(Char.is_eq(c, 'h'), Char.is_eq(c, 's')))) == False{} : Bool}
  for +x: String
  {Ps.local(String.append(w, SCon{c, x})) == True{} : Bool}

law package_source_npm_spec_first_at:
  for +c: Char
  for +t: String
  for na: {ps_no_at(t) == True{} : Bool}
  for +x: Char
  for +v: String
  {Ps.npm_spec(String.append(SCon{c, t}, SCon{'@', SCon{x, v}})) == Ps.NpmSpec{SCon{c, t}, Some{SCon{x, v}}} : Ps.NpmSpec}

law package_source_npm_spec_whole:
  for +c: Char
  for +t: String
  for +na: {ps_no_at(t) == True{} : Bool}
  {Ps.npm_spec("") == Ps.NpmSpec{"", None{}} : Ps.NpmSpec} &
  {Ps.npm_spec(SCon{c, t}) == Ps.NpmSpec{SCon{c, t}, None{}} : Ps.NpmSpec} &
  {Ps.npm_spec(String.append(SCon{c, t}, "@")) == Ps.NpmSpec{String.append(SCon{c, t}, "@"), None{}} : Ps.NpmSpec}

law package_source_texts_table:
  {[Ps.part_text(Ps.PHost{}), Ps.part_text(Ps.PPath{}), Ps.part_text(Ps.PRef{}), Ps.part_text(Ps.PClone{}), Ps.part_text(Ps.PSpec{}), Ps.part_text(Ps.PName{})] == ["git host", "git path", "git ref", "git clone URL", "npm spec", "npm package name"] : List<&2, String>} &
  {[Ps.defect_text(Ps.DEmpty{}), Ps.defect_text(Ps.DEmptySeg{}), Ps.defect_text(Ps.DDot{}), Ps.defect_text(Ps.DDrive{}), Ps.defect_text(Ps.DBackslash{}), Ps.defect_text(Ps.DControl{}), Ps.defect_text(Ps.DDash{}), Ps.defect_text(Ps.DSlash{})] == ["is empty", "has an empty path segment", "has a '.' or '..' segment", "has a drive-prefixed segment", "contains a backslash", "contains a control character", "starts with '-'", "contains '/'"] : List<&2, String>}

law package_source_kind_example:
  {[Ps.source("npm:@scope/pkg@1.2.3"), Ps.source("npm: pkg "), Ps.source("/absolute/path/to/package"), Ps.source("../packages/agent-timers"), Ps.source("github.com/user/repo"), Ps.source("git://localhost/fixtures/repo.git")] == [Ps.Parsed{Ps.SrcNpm{Ps.NpmSrc{"@scope/pkg@1.2.3", "@scope/pkg", True{}}}}, Ps.Parsed{Ps.SrcNpm{Ps.NpmSrc{"pkg", "pkg", False{}}}}, Ps.Parsed{Ps.SrcLocal{"/absolute/path/to/package"}}, Ps.Parsed{Ps.SrcLocal{"../packages/agent-timers"}}, Ps.Parsed{Ps.SrcLocal{"github.com/user/repo"}}, Ps.Parsed{Ps.SrcLocal{"git://localhost/fixtures/repo.git"}}] : List<&2, Ps.Parsed>}

law package_source_git_example:
  {[Ps.source("https://github.com/user/repo"), Ps.source("git:https://github.com/user/repo"), Ps.source("https://github.com/user/repo@v1.2.3"), Ps.source("https://github.com/user/repo@feature/branch"), Ps.source("git:github.com/user/repo@v1"), Ps.source("https://github.com/user/repo.git"), Ps.source("https://codeberg.org/user/repo"), Ps.source("git:git@github.com:user/repo"), Ps.source("git:ssh://git@github.com/user/repo"), Ps.source("git:gist:u/p@v"), Ps.source("git:github:u/r.git#x")] == [Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo", "github.com", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo", "github.com", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo", "github.com", "user/repo", Some{"v1.2.3"}, True{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo", "github.com", "user/repo", Some{"feature/branch"}, True{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo", "github.com", "user/repo", Some{"v1"}, True{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github.com/user/repo.git", "github.com", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://codeberg.org/user/repo", "codeberg.org", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"git@github.com:user/repo", "github.com", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"ssh://git@github.com/user/repo", "github.com", "user/repo", None{}, False{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://gist:u/p", "gist.github.com", "u/p", Some{"v"}, True{}}}}, Ps.Parsed{Ps.SrcGit{Ps.GitSrc{"https://github:u/r.git#x", "github.com", "u/r", Some{"x"}, True{}}}}] : List<&2, Ps.Parsed>}

law package_source_refuse_example:
  {[Ps.source("git:git@h.io:../../../../tmp/a/b"), Ps.source("git:git@/home/u:x/y"), Ps.source("git:github:../x"), Ps.source("git:../../x/y"), Ps.source("git:github.com/user//repo"), Ps.source("git:git@h.io:user\\..\\x/y"), Ps.source("git:git@h.io:C:/x")] == [Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DDot{}}}, Ps.Refused{Ps.Flaw{Ps.PHost{}, Ps.DSlash{}}}, Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DDot{}}}, Ps.Refused{Ps.Flaw{Ps.PHost{}, Ps.DDot{}}}, Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DEmptySeg{}}}, Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DBackslash{}}}, Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DDrive{}}}] : List<&2, Ps.Parsed>}

law package_source_option_example:
  {[Ps.source("git:git@h.io:user/repo\u{0}"), Ps.source("git:git@-oProxyCommand=x.io:user/repo"), Ps.source("git:github.com/user/repo@--orphan=x"), Ps.source("https://github.com/user/repo@-x"), Ps.source("ssh://-oProxyCommand=x@h.io/user/repo"), Ps.source("npm:--registry=http://evil.test"), Ps.source("npm:../../x")] == [Ps.Refused{Ps.Flaw{Ps.PPath{}, Ps.DControl{}}}, Ps.Refused{Ps.Flaw{Ps.PHost{}, Ps.DDash{}}}, Ps.Refused{Ps.Flaw{Ps.PRef{}, Ps.DDash{}}}, Ps.Refused{Ps.Flaw{Ps.PRef{}, Ps.DDash{}}}, Ps.Refused{Ps.Flaw{Ps.PClone{}, Ps.DDash{}}}, Ps.Refused{Ps.Flaw{Ps.PSpec{}, Ps.DDash{}}}, Ps.Refused{Ps.Flaw{Ps.PName{}, Ps.DDot{}}}] : List<&2, Ps.Parsed>}

law package_source_npm_spec_example:
  {[Ps.npm_spec("@scope/pkg@1.2.3"), Ps.npm_spec("pkg"), Ps.npm_spec("@scope/pkg"), Ps.npm_spec("pkg@"), Ps.npm_spec("@"), Ps.npm_spec("")] == [Ps.NpmSpec{"@scope/pkg", Some{"1.2.3"}}, Ps.NpmSpec{"pkg", None{}}, Ps.NpmSpec{"@scope/pkg", None{}}, Ps.NpmSpec{"pkg@", None{}}, Ps.NpmSpec{"@", None{}}, Ps.NpmSpec{"", None{}}] : List<&2, Ps.NpmSpec>} & {[Ps.local(" npm:x"), Ps.local("github:u/r"), Ps.local("https:x"), Ps.local("ssh:x"), Ps.local("gitlab:u/r"), Ps.local("./x"), Ps.local("HTTP://x")] == [False{}, False{}, False{}, False{}, True{}, True{}, True{}] : List<&2, Bool>}

law package_source_text_example:
  {[Ps.error_text("npm:../../x", Ps.Flaw{Ps.PName{}, Ps.DDot{}}), Ps.error_text("x", Ps.Flaw{Ps.PClone{}, Ps.DDash{}}), Ps.part_text(Ps.PRef{}), Ps.defect_text(Ps.DSlash{})] == ["Invalid package source npm:../../x: npm package name has a '.' or '..' segment", "Invalid package source x: git clone URL starts with '-'", "git ref", "contains '/'"] : List<&2, String>}

def ps_lspace.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ps_space(c: Char) -> Bool:
  ps_in(Char.to_u32(c), ps_ws())

def ps_lspace(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ps_lspace.at(ps_space(c), c, t, ps_lspace(t))

def ps_trim(s: String) -> String:
  String.reverse(ps_lspace(String.reverse(ps_lspace(s))))

def ps_local(s: String) -> Bool:
  +t = ps_trim(s)
  Bool.not(Bool.or(String.starts_with(t, "npm:"), Bool.or(String.starts_with(t, "git:"), Bool.or(String.starts_with(t, "github:"), Bool.or(String.starts_with(t, "http:"), Bool.or(String.starts_with(t, "https:"), String.starts_with(t, "ssh:")))))))

def ps_any_control(s: String) -> Bool:
  match s:
    case SNil{}:
      False{}
    case SCon{c, t}:
      Bool.or(ps_control(c), ps_any_control(t))

def ps_arg.at(dash: Bool, ctl: Bool, bs: Bool) -> Maybe<&2, Ps.Defect>:
  match dash:
    case True{}:
      Some{Ps.DDash{}}
    case False{}:
      match ctl:
        case True{}:
          Some{Ps.DControl{}}
        case False{}:
          match bs:
            case True{}:
              Some{Ps.DBackslash{}}
            case False{}:
              None{}

def ps_arg(s: String) -> Maybe<&2, Ps.Defect>:
  match s:
    case SNil{}:
      Some{Ps.DEmpty{}}
    case SCon{+c, +t}:
      ps_arg.at(Char.is_eq(c, '-'), ps_any_control(SCon{c, t}), ps_has(SCon{c, t}, Chr{92}))

def ps_is_some(m: Maybe<&2, String>) -> Bool:
  match m:
    case None{}:
      False{}
    case Some{x}:
      True{}

def ps_npm.ok(m: Maybe<&2, Ps.Defect>, name: String, pinned: Bool, spec: String) -> Ps.Parsed:
  match m:
    case None{}:
      Ps.Parsed{Ps.SrcNpm{Ps.NpmSrc{spec, name, pinned}}}
    case Some{d}:
      Ps.Refused{Ps.Flaw{Ps.PName{}, d}}

def ps_first.at(m: Maybe<&2, Ps.Defect>, r: Maybe<&2, Ps.Defect>) -> Maybe<&2, Ps.Defect>:
  match m:
    case None{}:
      r
    case Some{d}:
      Some{d}

def ps_seg.at(dot: Bool, drive: Bool) -> Maybe<&2, Ps.Defect>:
  match dot:
    case True{}:
      Some{Ps.DDot{}}
    case False{}:
      match drive:
        case True{}:
          Some{Ps.DDrive{}}
        case False{}:
          None{}

def ps_seg(s: String) -> Maybe<&2, Ps.Defect>:
  match s:
    case SNil{}:
      Some{Ps.DEmptySeg{}}
    case SCon{+c, +t}:
      ps_seg.at(Bool.or(String.eq(SCon{c, t}, "."), String.eq(SCon{c, t}, "..")), Bool.and(Char.is_alpha(c), String.starts_with(t, ":")))

def ps_segs(xs: List<&2, String>) -> Maybe<&2, Ps.Defect>:
  match xs:
    case Nil{}:
      None{}
    case h <> t:
      ps_first.at(ps_seg(h), ps_segs(t))

def ps_rel(+s: String) -> Maybe<&2, Ps.Defect>:
  ps_first.at(ps_arg(s), ps_segs(String.split(s, '/')))

def ps_npm.name(ns: Ps.NpmSpec, spec: String) -> Ps.Parsed:
  match ns:
    case Ps.NpmSpec{+name, v}:
      ps_npm.ok(ps_rel(name), name, ps_is_some(v), spec)

def ps_cut.at(b: Bool, c: Char, t: String, r: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Cut>:
  match b:
    case True{}:
      Some{Ps.Cut{SNil{}, t}}
    case False{}:
      match r:
        case None{}:
          None{}
        case Some{x}:
          match x:
            case Ps.Cut{h, u}:
              Some{Ps.Cut{SCon{c, h}, u}}

def ps_cut(s: String, +sep: Char) -> Maybe<&2, Ps.Cut>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      ps_cut.at(Char.is_eq(c, sep), c, t, ps_cut(t, sep))

def ps_npm_spec.ok(e: Bool, c: Char, h: String, v: String, t: String) -> Ps.NpmSpec:
  match e:
    case True{}:
      Ps.NpmSpec{SCon{c, t}, None{}}
    case False{}:
      Ps.NpmSpec{SCon{c, h}, Some{v}}

def ps_npm_spec.at(m: Maybe<&2, Ps.Cut>, c: Char, t: String) -> Ps.NpmSpec:
  match m:
    case None{}:
      Ps.NpmSpec{SCon{c, t}, None{}}
    case Some{x}:
      match x:
        case Ps.Cut{h, +v}:
          ps_npm_spec.ok(String.is_empty(v), c, h, v, t)

def ps_npm_spec(s: String) -> Ps.NpmSpec:
  match s:
    case SNil{}:
      Ps.NpmSpec{SNil{}, None{}}
    case SCon{+c, +t}:
      ps_npm_spec.at(ps_cut(t, '@'), c, t)

def ps_npm.at(m: Maybe<&2, Ps.Defect>, +spec: String) -> Ps.Parsed:
  match m:
    case None{}:
      ps_npm.name(ps_npm_spec(spec), spec)
    case Some{d}:
      Ps.Refused{Ps.Flaw{Ps.PSpec{}, d}}

def ps_npm(+spec: String) -> Ps.Parsed:
  ps_npm.at(ps_arg(spec), spec)

def ps_checked.at(m: Maybe<&2, Ps.Flaw>, g: Ps.GitSrc) -> Ps.GitAns:
  match m:
    case None{}:
      Ps.IsGit{g}
    case Some{f}:
      Ps.BadGit{f}

def ps_dash.ok(b: Bool) -> Maybe<&2, Ps.Flaw>:
  match b:
    case True{}:
      Some{Ps.Flaw{Ps.PClone{}, Ps.DDash{}}}
    case False{}:
      None{}

def ps_dash.at(m: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Flaw>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{s, a}:
          ps_dash.ok(String.starts_with(a, "-"))

def ps_flaw.or(m: Maybe<&2, Ps.Flaw>, r: Maybe<&2, Ps.Flaw>) -> Maybe<&2, Ps.Flaw>:
  match m:
    case None{}:
      r
    case Some{f}:
      Some{f}

def ps_on(p: Ps.Part, m: Maybe<&2, Ps.Defect>) -> Maybe<&2, Ps.Flaw>:
  match m:
    case None{}:
      None{}
    case Some{d}:
      Some{Ps.Flaw{p, d}}

def ps_gref(m: Maybe<&2, String>) -> Maybe<&2, Ps.Flaw>:
  match m:
    case None{}:
      None{}
    case Some{r}:
      ps_on(Ps.PRef{}, ps_arg(r))

def ps_host.at(b: Bool, +h: String) -> Maybe<&2, Ps.Defect>:
  match b:
    case True{}:
      Some{Ps.DSlash{}}
    case False{}:
      ps_rel(h)

def ps_proto.at(b: Bool, c: Char, t: String, r: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Cut>:
  match b:
    case True{}:
      Some{Ps.Cut{SNil{}, String.drop(t, 2n)}}
    case False{}:
      match r:
        case None{}:
          None{}
        case Some{x}:
          match x:
            case Ps.Cut{h, u}:
              Some{Ps.Cut{SCon{c, h}, u}}

def ps_proto(s: String) -> Maybe<&2, Ps.Cut>:
  match s:
    case SNil{}:
      None{}
    case SCon{+c, +t}:
      ps_proto.at(String.starts_with(SCon{c, t}, "://"), c, t, ps_proto(t))

def ps_flaws(g: Ps.GitSrc) -> Maybe<&2, Ps.Flaw>:
  match g:
    case Ps.GitSrc{+repo, +h, p, r, n}:
      ps_flaw.or(ps_on(Ps.PHost{}, ps_host.at(ps_has(h, '/'), h)), ps_flaw.or(ps_on(Ps.PPath{}, ps_rel(p)), ps_flaw.or(ps_gref(r), ps_flaw.or(ps_on(Ps.PClone{}, ps_arg(repo)), ps_dash.at(ps_proto(repo))))))

def ps_checked(m: Maybe<&2, Ps.GitSrc>) -> Ps.GitAns:
  match m:
    case None{}:
      Ps.NoGit{}
    case Some{+g}:
      ps_checked.at(ps_flaws(g), g)

def ps_nogit.at(b: Bool, r: String, k: String) -> String:
  match b:
    case True{}:
      k
    case False{}:
      r

def ps_nogit(n: Nat, +r: String) -> String:
  match n:
    case 0n:
      r
    case 1n+p:
      ps_nogit.at(String.starts_with(r, "tig."), r, ps_nogit(p, String.drop(r, 4n)))

def ps_unsuffix(+s: String) -> String:
  String.reverse(ps_nogit(String.length(s), String.reverse(s)))

def ps_hosted.ok(e: Bool, d: String, u: String, p: String, k: Maybe<&2, String>) -> Maybe<&2, Ps.Hosted>:
  match e:
    case True{}:
      None{}
    case False{}:
      Some{Ps.Hosted{d, u, ps_unsuffix(p), k}}

def ps_hosted.parts(d: String, m: Maybe<&2, Ps.Cut>, k: Maybe<&2, String>) -> Maybe<&2, Ps.Hosted>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{+u, +p}:
          ps_hosted.ok(Bool.or(String.is_empty(u), String.is_empty(p)), d, u, p, k)

def ps_hosted.short(m: Maybe<&2, Ps.Cut>, k: Maybe<&2, String>) -> Maybe<&2, Ps.Hosted>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{d, rest}:
          ps_hosted.parts(d, ps_cut(rest, '/'), k)

def ps_short.at(a: Bool, b: Bool, c: Bool, d: Bool, +u: String) -> Maybe<&2, Ps.Cut>:
  match a:
    case True{}:
      Some{Ps.Cut{"github.com", String.drop(u, 7n)}}
    case False{}:
      match b:
        case True{}:
          Some{Ps.Cut{"gitlab.com", String.drop(u, 7n)}}
        case False{}:
          match c:
            case True{}:
              Some{Ps.Cut{"bitbucket.org", String.drop(u, 10n)}}
            case False{}:
              match d:
                case True{}:
                  Some{Ps.Cut{"gist.github.com", String.drop(u, 5n)}}
                case False{}:
                  None{}

def ps_short(+u: String) -> Maybe<&2, Ps.Cut>:
  ps_short.at(String.starts_with(u, "github:"), String.starts_with(u, "gitlab:"), String.starts_with(u, "bitbucket:"), String.starts_with(u, "gist:"), u)

def ps_hosted.at(m: Maybe<&2, Ps.Cut>, c: String) -> Maybe<&2, Ps.Hosted>:
  match m:
    case None{}:
      ps_hosted.short(ps_short(c), None{})
    case Some{x}:
      match x:
        case Ps.Cut{u, k}:
          ps_hosted.short(ps_short(u), Some{k})

def ps_hosted(+c: String) -> Maybe<&2, Ps.Hosted>:
  ps_hosted.at(ps_cut(c, '#'), c)

def ps_keep.at(drop: Bool, h: Ps.Hosted) -> Maybe<&2, Ps.Hosted>:
  match drop:
    case True{}:
      None{}
    case False{}:
      Some{h}

def ps_keep.of(h: Ps.Hosted, +r: Bool) -> Maybe<&2, Ps.Hosted>:
  match h:
    case Ps.Hosted{d, u, +p, k}:
      ps_keep.at(Bool.and(r, ps_has(p, '@')), Ps.Hosted{d, u, p, k})

def ps_keep(m: Maybe<&2, Ps.Hosted>, +r: Bool) -> Maybe<&2, Ps.Hosted>:
  match m:
    case None{}:
      None{}
    case Some{h}:
      ps_keep.of(h, r)

def ps_cand.at(repo: String, m: Maybe<&2, String>) -> Maybe<&2, Ps.Hosted>:
  match m:
    case None{}:
      None{}
    case Some{r}:
      ps_keep(ps_hosted(String.concat([repo, "#", r])), True{})

def ps_cand(rd: Ps.Refd) -> Maybe<&2, Ps.Hosted>:
  match rd:
    case Ps.Refd{repo, m}:
      ps_cand.at(repo, m)

def ps_https.at(b: Bool, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      String.append("https://", r)

def ps_https(+r: String) -> String:
  ps_https.at(Bool.or(String.starts_with(r, "http://"), Bool.or(String.starts_with(r, "https://"), Bool.or(String.starts_with(r, "ssh://"), Bool.or(String.starts_with(r, "git://"), String.starts_with(r, "git@"))))), r)

def ps_or_ref(a: Maybe<&2, String>, b: Maybe<&2, String>) -> Maybe<&2, String>:
  match a:
    case None{}:
      b
    case Some{x}:
      Some{x}

def ps_from_hosted.at(h: Ps.Hosted, repo: String, +r: Maybe<&2, String>) -> Ps.GitSrc:
  match h:
    case Ps.Hosted{d, u, p, +k}:
      Ps.GitSrc{ps_https(repo), d, String.concat([u, "/", p]), ps_or_ref(k, r), Bool.or(ps_is_some(k), ps_is_some(r))}

def ps_from_hosted(h: Ps.Hosted, rd: Ps.Refd) -> Ps.GitSrc:
  match rd:
    case Ps.Refd{repo, r}:
      ps_from_hosted.at(h, repo, r)

def ps_lslash.at(b: Bool, c: Char, t: String, r: String) -> String:
  match b:
    case True{}:
      r
    case False{}:
      SCon{c, t}

def ps_lslash(s: String) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, +t}:
      ps_lslash.at(Char.is_eq(c, '/'), c, t, ps_lslash(t))

def ps_shape.at(bad: Bool, h: String, q: String, clone: String, +r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match bad:
    case True{}:
      None{}
    case False{}:
      Some{Ps.GitSrc{clone, h, q, r, ps_is_some(r)}}

def ps_shape(+h: String, p: String, clone: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  +q = ps_lslash(ps_unsuffix(p))
  ps_shape.at(Bool.or(String.is_empty(h), Bool.or(String.is_empty(q), Bool.not(ps_has(q, '/')))), h, q, clone, r)

def ps_generic.scp(m: Maybe<&2, Ps.Cut>, repo: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{h, p}:
          ps_shape(h, p, repo, r)

def ps_generic.dot(ok: Bool, h: String, p: String, repo: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match ok:
    case True{}:
      ps_shape(h, p, String.append("https://", repo), r)
    case False{}:
      None{}

def ps_generic.short(m: Maybe<&2, Ps.Cut>, repo: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{+h, p}:
          ps_generic.dot(Bool.or(ps_has(h, '.'), String.eq(h, "localhost")), h, p, repo, r)

def ps_before.at(b: Bool, c: Char, r: String) -> String:
  match b:
    case True{}:
      SNil{}
    case False{}:
      SCon{c, r}

def ps_before(s: String, +sep: Char) -> String:
  match s:
    case SNil{}:
      SNil{}
    case SCon{+c, t}:
      ps_before.at(Char.is_eq(c, sep), c, ps_before(t, sep))

def ps_host_of(a: String) -> String:
  ps_before(String.reverse(ps_before(String.reverse(a), '@')), ':')

def ps_generic.url(m: Maybe<&2, Ps.Url>, repo: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Url{sc, a, p}:
          ps_shape(ps_host_of(a), ps_lslash(p), repo, r)

def ps_url.at(sc: String, m: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Url>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{a, p}:
          Some{Ps.Url{sc, a, p}}

def ps_url.of(m: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Url>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{sc, rest}:
          ps_url.at(sc, ps_cut(rest, '/'))

def ps_url(s: String) -> Maybe<&2, Ps.Url>:
  ps_url.of(ps_proto(s))

def ps_generic.at(scp: Bool, pu: Bool, +repo: String, r: Maybe<&2, String>) -> Maybe<&2, Ps.GitSrc>:
  match scp:
    case True{}:
      ps_generic.scp(ps_cut(String.drop(repo, 4n), ':'), repo, r)
    case False{}:
      match pu:
        case True{}:
          ps_generic.url(ps_url(repo), repo, r)
        case False{}:
          ps_generic.short(ps_cut(repo, '/'), repo, r)

def ps_proto_url(s: String) -> Bool:
  +l = String.to_lower(s)
  Bool.or(String.starts_with(l, "https://"), Bool.or(String.starts_with(l, "http://"), Bool.or(String.starts_with(l, "ssh://"), String.starts_with(l, "git://"))))

def ps_generic(rd: Ps.Refd) -> Maybe<&2, Ps.GitSrc>:
  match rd:
    case Ps.Refd{+repo, r}:
      ps_generic.at(String.starts_with(repo, "git@"), ps_proto_url(repo), repo, r)

def ps_found.at(m: Maybe<&2, Ps.Hosted>, +rd: Ps.Refd) -> Maybe<&2, Ps.GitSrc>:
  match m:
    case None{}:
      ps_generic(rd)
    case Some{h}:
      Some{ps_from_hosted(h, rd)}

def ps_pick(a: Maybe<&2, Ps.Hosted>, b: Maybe<&2, Ps.Hosted>) -> Maybe<&2, Ps.Hosted>:
  match a:
    case None{}:
      b
    case Some{h}:
      Some{h}

def ps_ref_some(rd: Ps.Refd) -> Bool:
  match rd:
    case Ps.Refd{repo, m}:
      ps_is_some(m)

def ps_found(u: String, +rd: Ps.Refd) -> Maybe<&2, Ps.GitSrc>:
  ps_found.at(ps_pick(ps_cand(rd), ps_keep(ps_hosted(u), ps_ref_some(rd))), rd)

def ps_refcut.ok(e: Bool, a: String, b: String) -> Maybe<&2, Ps.Cut>:
  match e:
    case True{}:
      None{}
    case False{}:
      Some{Ps.Cut{a, b}}

def ps_refcut.at(m: Maybe<&2, Ps.Cut>) -> Maybe<&2, Ps.Cut>:
  match m:
    case None{}:
      None{}
    case Some{x}:
      match x:
        case Ps.Cut{+a, +b}:
          ps_refcut.ok(Bool.or(String.is_empty(a), String.is_empty(b)), a, b)

def ps_refcut(s: String) -> Maybe<&2, Ps.Cut>:
  ps_refcut.at(ps_cut(s, '@'))

def ps_sref.scp.at(h: String, m: Maybe<&2, Ps.Cut>, u: String) -> Ps.Refd:
  match m:
    case None{}:
      Ps.Refd{u, None{}}
    case Some{x}:
      match x:
        case Ps.Cut{p, r}:
          Ps.Refd{String.concat(["git@", h, ":", p]), Some{r}}

def ps_sref.short.at(h: String, m: Maybe<&2, Ps.Cut>, u: String) -> Ps.Refd:
  match m:
    case None{}:
      Ps.Refd{u, None{}}
    case Some{x}:
      match x:
        case Ps.Cut{p, r}:
          Ps.Refd{String.concat([h, "/", p]), Some{r}}

def ps_sref.short(m: Maybe<&2, Ps.Cut>, u: String) -> Ps.Refd:
  match m:
    case None{}:
      Ps.Refd{u, None{}}
    case Some{x}:
      match x:
        case Ps.Cut{h, p}:
          ps_sref.short.at(h, ps_refcut(p), u)

def ps_sref.url.at(sc: String, a: String, m: Maybe<&2, Ps.Cut>, u: String) -> Ps.Refd:
  match m:
    case None{}:
      Ps.Refd{u, None{}}
    case Some{x}:
      match x:
        case Ps.Cut{p, r}:
          Ps.Refd{String.concat([sc, "://", a, "/", p]), Some{r}}

def ps_sref.url(m: Maybe<&2, Ps.Url>, +u: String) -> Ps.Refd:
  match m:
    case None{}:
      ps_sref.short(ps_cut(u, '/'), u)
    case Some{x}:
      match x:
        case Ps.Url{sc, a, p}:
          ps_sref.url.at(sc, a, ps_refcut(ps_lslash(p)), u)

def ps_sref.scp(m: Maybe<&2, Ps.Cut>, +u: String) -> Ps.Refd:
  match m:
    case None{}:
      ps_sref.url(ps_url(u), u)
    case Some{x}:
      match x:
        case Ps.Cut{h, p}:
          ps_sref.scp.at(h, ps_refcut(p), u)

def ps_sref.at(b: Bool, +u: String) -> Ps.Refd:
  match b:
    case True{}:
      ps_sref.scp(ps_cut(String.drop(u, 4n), ':'), u)
    case False{}:
      ps_sref.url(ps_url(u), u)

def ps_sref(+u: String) -> Ps.Refd:
  ps_sref.at(String.starts_with(u, "git@"), u)

def ps_git.gate(go: Bool, +u: String) -> Ps.GitAns:
  match go:
    case True{}:
      ps_checked(ps_found(u, ps_sref(u)))
    case False{}:
      Ps.NoGit{}

def ps_git.at(b: Bool, +t: String) -> Ps.GitAns:
  match b:
    case True{}:
      ps_git.gate(True{}, ps_trim(String.drop(t, 4n)))
    case False{}:
      ps_git.gate(ps_proto_url(t), t)

def ps_git(s: String) -> Ps.GitAns:
  +t = ps_trim(s)
  ps_git.at(String.starts_with(t, "git:"), t)

def ps_source.git(a: Ps.GitAns, s: String) -> Ps.Parsed:
  match a:
    case Ps.NoGit{}:
      Ps.Parsed{Ps.SrcLocal{s}}
    case Ps.IsGit{g}:
      Ps.Parsed{Ps.SrcGit{g}}
    case Ps.BadGit{f}:
      Ps.Refused{f}

def ps_source.local(b: Bool, +s: String) -> Ps.Parsed:
  match b:
    case True{}:
      Ps.Parsed{Ps.SrcLocal{s}}
    case False{}:
      ps_source.git(ps_git(s), s)

def ps_source.at(b: Bool, +s: String) -> Ps.Parsed:
  match b:
    case True{}:
      ps_npm(ps_trim(String.drop(s, 4n)))
    case False{}:
      ps_source.local(ps_local(s), s)

def ps_source(+s: String) -> Ps.Parsed:
  ps_source.at(String.starts_with(s, "npm:"), s)

law package_source_source_spec:
  for +s: String
  {Ps.source(s) == ps_source(s) : Ps.Parsed}

law package_source_git_spec:
  for +s: String
  {Ps.git(s) == ps_git(s) : Ps.GitAns}

law package_source_local_spec:
  for +s: String
  {Ps.local(s) == ps_local(s) : Bool}
