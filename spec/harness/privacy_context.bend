import Base

type VKind is Data:
  VBlank{}
  VSign{c: Char}
  VMark{}
  VWord{c: Char}
  VBreak{}
  VOther{}

def vwhen(hit: Bool, y: VKind, miss: VKind) -> VKind:
  match hit:
    case True{}:
      y
    case False{}:
      miss

def vin(+x: U32, lo: U32, hi: U32) -> Bool:
  Bool.and(U32.is_ge(x, lo), U32.is_le(x, hi))

def vkind(c: Char) -> VKind:
  match c:
    case Chr{+x}:
      vwhen(U32.is_eq(x, 32), VBlank{}, vwhen(U32.is_eq(x, 9), VBlank{}, vwhen(U32.is_eq(x, 61), VSign{'='}, vwhen(U32.is_eq(x, 62), VSign{'>'}, vwhen(U32.is_eq(x, 60), VSign{'<'}, vwhen(U32.is_eq(x, 126), VSign{'~'}, vwhen(U32.is_eq(x, 33), VSign{'!'}, vwhen(U32.is_eq(x, 94), VSign{'^'}, vwhen(U32.is_eq(x, 34), VMark{}, vwhen(U32.is_eq(x, 39), VMark{}, vwhen(U32.is_eq(x, 58), VMark{}, vwhen(U32.is_eq(x, 40), VMark{}, vwhen(U32.is_eq(x, 91), VMark{}, vwhen(U32.is_eq(x, 44), VMark{}, vwhen(U32.is_eq(x, 10), VBreak{}, vwhen(vin(x, 48, 57), VWord{Chr{x}}, vwhen(vin(x, 97, 122), VWord{Chr{x}}, vwhen(vin(x, 65, 90), VWord{Chr{(x + 32 : U32)}}, vwhen(U32.is_eq(x, 95), VWord{Chr{x}}, VOther{})))))))))))))))))))

def vkinds(r: String) -> List<&2, VKind>:
  match r:
    case SNil{}:
      Nil{}
    case SCon{c, t}:
      vkind(c) <> vkinds(t)

def vcut(ks: List<&2, VKind>) -> List<&2, VKind>:
  match ks:
    case Nil{}:
      Nil{}
    case k <> t:
      match k:
        case VBreak{}:
          Nil{}
        case VBlank{}:
          VBlank{} <> vcut(t)
        case VSign{c}:
          VSign{c} <> vcut(t)
        case VMark{}:
          VMark{} <> vcut(t)
        case VWord{c}:
          VWord{c} <> vcut(t)
        case VOther{}:
          VOther{} <> vcut(t)

def vtrim(ks: List<&2, VKind>) -> List<&2, VKind>:
  match ks:
    case Nil{}:
      Nil{}
    case k <> t:
      match k:
        case VBlank{}:
          vtrim(t)
        case VSign{c}:
          VSign{c} <> t
        case VMark{}:
          VMark{} <> t
        case VWord{c}:
          VWord{c} <> t
        case VBreak{}:
          VBreak{} <> t
        case VOther{}:
          VOther{} <> t

def vpick(b: Bool, y: List<&2, VKind>, n: List<&2, VKind>) -> List<&2, VKind>:
  match b:
    case True{}:
      y
    case False{}:
      n

def vdrop_sign(+c: Char) -> Bool:
  Bool.or(Char.is_eq(c, '='), Bool.or(Char.is_eq(c, '<'), Char.is_eq(c, '>')))

def vstrip(ks: List<&2, VKind>) -> List<&2, VKind>:
  match ks:
    case Nil{}:
      Nil{}
    case k <> t:
      match k:
        case VBlank{}:
          vstrip(t)
        case VMark{}:
          vstrip(t)
        case VSign{+c}:
          +t2 = t
          vpick(vdrop_sign(c), vstrip(t2), VSign{c} <> t2)
        case VWord{c}:
          VWord{c} <> t
        case VBreak{}:
          VBreak{} <> t
        case VOther{}:
          VOther{} <> t

def vsigns(p: String, ks: List<&2, VKind>) -> Bool:
  match p:
    case SNil{}:
      True{}
    case SCon{+a, pt}:
      match ks:
        case Nil{}:
          False{}
        case k <> kt:
          match k:
            case VSign{c}:
              Bool.and(Char.is_eq(a, c), vsigns(pt, kt))
            case VBlank{}:
              False{}
            case VMark{}:
              False{}
            case VWord{c}:
              False{}
            case VBreak{}:
              False{}
            case VOther{}:
              False{}

def vops() -> List<&2, String>:
  ["==", ">=", "<=", "~=", "!=", "^", "~"]

def vop.any(ops: List<&2, String>, +ks: List<&2, VKind>) -> Bool:
  match ops:
    case Nil{}:
      False{}
    case p <> rest:
      Bool.or(vsigns(String.reverse(p), ks), vop.any(rest, ks))

def vop(+ks: List<&2, VKind>) -> Bool:
  vop.any(vops(), ks)

def vword(ks: List<&2, VKind>) -> String:
  match ks:
    case Nil{}:
      SNil{}
    case k <> t:
      match k:
        case VWord{c}:
          SCon{c, vword(t)}
        case VBlank{}:
          SNil{}
        case VSign{c}:
          SNil{}
        case VMark{}:
          SNil{}
        case VBreak{}:
          SNil{}
        case VOther{}:
          SNil{}

def vpre(k: String, w: String) -> Bool:
  match k:
    case SNil{}:
      True{}
    case SCon{+a, kt}:
      match w:
        case SNil{}:
          False{}
        case SCon{b, wt}:
          Bool.and(Char.is_eq(a, b), vpre(kt, wt))

def vhas(w: String, +k: String) -> Bool:
  match w:
    case SNil{}:
      String.is_empty(k)
    case SCon{+c, +t}:
      Bool.or(vpre(k, SCon{c, t}), vhas(t, k))

def vname(+w: String) -> Bool:
  Bool.or(vhas(w, String.reverse("version")), Bool.or(String.eq(w, String.reverse("ver")), Bool.or(String.eq(w, "v"), Bool.or(String.eq(w, String.reverse("release")), String.eq(w, String.reverse("tag"))))))

def vctx.of(+ks: List<&2, VKind>) -> Bool:
  Bool.or(vop(vtrim(ks)), vname(vword(vstrip(ks))))

def vctx(before: String) -> Bool:
  vctx.of(vcut(vkinds(String.reverse(before))))
