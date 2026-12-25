import Base
import ../base/logic/logic.bend as Logic
import ../../bend/tool_call.bend as Tc
import ../../bend/ffi_tool_call.bend as FTc
import ../../bend/wire.bend as Wr
import ../../laws/tool_call.bend as ToolCall
import ../../spec/harness/effect.bend as Sp

def tp.step(-F: String -> String, -s: String, -a: String, -b: String, pre: {s == F(a) : String}, e: {a == b : String}) -> {s == F(b) : String}:
  Equal.trans(String, s, F(a), F(b), pre, Equal.cong(String, String, F, a, b, e))

def tp.spec(es: List<&2, Tc.Ev>, ended: Bool) -> List<&2, String>:
  match es:
    case Nil{}:
      Nil{}
    case e <> rest:
      match e:
        case Tc.Report{}:
          match ended:
            case False{}:
              "0," <> tp.spec(rest, False{})
            case True{}:
              "1," <> tp.spec(rest, True{})
        case Tc.End{t, a}:
          match ended:
            case False{}:
              SCon{'2', SCon{',', ToolCall.tc_how_spec(t, a)}} <> tp.spec(rest, True{})
            case True{}:
              "3," <> tp.spec(rest, True{})

def tp.over(es: List<&2, Tc.Ev>) -> {ToolCall.tc_replies(es, FTc.Call{Tc.Ended{}}) == tp.spec(es, True{}) : List<&2, String>}:
  match es:
    case Nil{}:
      {==}
    case e <> +rest:
      match e:
        case Tc.Report{}:
          %tp.over(rest) : {"1," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "1," <> _ : List<&2, String>}
          {==}
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              %tp.over(rest) : {"3," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "3," <> _ : List<&2, String>}
              {==}
            case True{} False{}:
              %tp.over(rest) : {"3," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "3," <> _ : List<&2, String>}
              {==}
            case False{} True{}:
              %tp.over(rest) : {"3," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "3," <> _ : List<&2, String>}
              {==}
            case False{} False{}:
              %tp.over(rest) : {"3," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "3," <> _ : List<&2, String>}
              {==}

def tp.taking(es: List<&2, Tc.Ev>) -> {ToolCall.tc_replies(es, FTc.Call{Tc.Taking{}}) == tp.spec(es, False{}) : List<&2, String>}:
  match es:
    case Nil{}:
      {==}
    case e <> +rest:
      match e:
        case Tc.Report{}:
          %tp.taking(rest) : {"0," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Taking{}}) == "0," <> _ : List<&2, String>}
          {==}
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              %tp.over(rest) : {"2,2," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "2,2," <> _ : List<&2, String>}
              {==}
            case True{} False{}:
              %tp.over(rest) : {"2,1," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "2,1," <> _ : List<&2, String>}
              {==}
            case False{} True{}:
              %tp.over(rest) : {"2,0," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "2,0," <> _ : List<&2, String>}
              {==}
            case False{} False{}:
              %tp.over(rest) : {"2,0," <> ToolCall.tc_replies(rest, FTc.Call{Tc.Ended{}}) == "2,0," <> _ : List<&2, String>}
              {==}

def tp.opened(first: Bool) -> {FTc.Call{Tc.Taking{}} == ToolCall.tc_opened(first) : FTc.St}:
  match first:
    case True{}:
      {==}
    case False{}:
      {==}

def tp.model(+first: Bool, +es: List<&2, Tc.Ev>) -> {tp.spec(es, False{}) == ToolCall.tc_replies(es, ToolCall.tc_opened(first)) : List<&2, String>}:
  %tp.opened(first) : {tp.spec(es, False{}) == ToolCall.tc_replies(es, _) : List<&2, String>}
  Equal.sym(List<&2, String>, ToolCall.tc_replies(es, FTc.Call{Tc.Taking{}}), tp.spec(es, False{}), tp.taking(es))

def tp.j_over(es: List<&2, Tc.Ev>) -> {0n == List.length(&2, String, ToolCall.tc_journaled(tp.spec(es, True{}))) : Nat}:
  match es:
    case Nil{}:
      {==}
    case e <> rest:
      match e:
        case Tc.Report{}:
          tp.j_over(rest)
        case Tc.End{t, a}:
          tp.j_over(rest)

def tp.s_open(es: List<&2, Tc.Ev>) -> {ToolCall.tc_once(ToolCall.tc_ends(es)) == List.length(&2, String, ToolCall.tc_journaled(tp.spec(es, False{}))) : Nat}:
  match es:
    case Nil{}:
      {==}
    case e <> +rest:
      match e:
        case Tc.Report{}:
          tp.s_open(rest)
        case Tc.End{t, a}:
          %tp.j_over(rest) : {1n == 1n+_ : Nat}
          {==}

def tp.le_once(b: Bool) -> {Nat.is_le(1n+ToolCall.tc_once(b), 2n) == True{} : Bool}:
  match b:
    case True{}:
      {==}
    case False{}:
      {==}

def tp.k_over(es: List<&2, Tc.Ev>) -> {ToolCall.tc_kept(es, tp.spec(es, True{})) == ToolCall.tc_before_end(es, True{}) : List<&2, Bool>}:
  match es:
    case Nil{}:
      {==}
    case e <> +rest:
      match e:
        case Tc.Report{}:
          %tp.k_over(rest) : {False{} <> ToolCall.tc_kept(rest, tp.spec(rest, True{})) == False{} <> _ : List<&2, Bool>}
          {==}
        case Tc.End{t, a}:
          tp.k_over(rest)

def tp.k_open(es: List<&2, Tc.Ev>) -> {ToolCall.tc_kept(es, tp.spec(es, False{})) == ToolCall.tc_before_end(es, False{}) : List<&2, Bool>}:
  match es:
    case Nil{}:
      {==}
    case e <> +rest:
      match e:
        case Tc.Report{}:
          %tp.k_open(rest) : {True{} <> ToolCall.tc_kept(rest, tp.spec(rest, False{})) == True{} <> _ : List<&2, Bool>}
          {==}
        case Tc.End{t, a}:
          tp.k_over(rest)

def tp.cof(b: Bool) -> Tc.C:
  match b:
    case True{}:
      Tc.Ended{}
    case False{}:
      Tc.Taking{}

def tp.fed_over(pre: List<&2, Tc.Ev>) -> {ToolCall.tc_fed(pre, FTc.Call{Tc.Ended{}}) == FTc.Call{Tc.Ended{}} : FTc.St}:
  match pre:
    case Nil{}:
      {==}
    case e <> rest:
      match e:
        case Tc.Report{}:
          tp.fed_over(rest)
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              tp.fed_over(rest)
            case True{} False{}:
              tp.fed_over(rest)
            case False{} True{}:
              tp.fed_over(rest)
            case False{} False{}:
              tp.fed_over(rest)

def tp.fed_taking(pre: List<&2, Tc.Ev>) -> {ToolCall.tc_fed(pre, FTc.Call{Tc.Taking{}}) == FTc.Call{tp.cof(ToolCall.tc_ends(pre))} : FTc.St}:
  match pre:
    case Nil{}:
      {==}
    case e <> rest:
      match e:
        case Tc.Report{}:
          tp.fed_taking(rest)
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              tp.fed_over(rest)
            case True{} False{}:
              tp.fed_over(rest)
            case False{} True{}:
              tp.fed_over(rest)
            case False{} False{}:
              tp.fed_over(rest)

def tp.answer(b: Bool, e: Tc.Ev) -> {ToolCall.tc_reply(FTc.step(FTc.Call{tp.cof(b)}, ToolCall.tc_spell(e))) == ToolCall.tc_answer(b, e) : String}:
  match b:
    case True{}:
      match e:
        case Tc.Report{}:
          {==}
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              {==}
            case True{} False{}:
              {==}
            case False{} True{}:
              {==}
            case False{} False{}:
              {==}
    case False{}:
      match e:
        case Tc.Report{}:
          {==}
        case Tc.End{t, a}:
          match t a:
            case True{} True{}:
              {==}
            case True{} False{}:
              {==}
            case False{} True{}:
              {==}
            case False{} False{}:
              {==}

type Shape is Data:
  ShA{}
  ShB{}
  ShCU{r: Bool}
  ShCS{r: Bool, n: Nat}
  ShD0{}
  ShDU{}
  ShDS{n: Nat}

def embed(s: Shape) -> Sp.World:
  match s:
    case ShA{}:
      Sp.Wd{False{}, Sp.NoTask{}, False{}, 0n, 0n, 0n}
    case ShB{}:
      Sp.Wd{True{}, Sp.AtCall{}, False{}, 0n, 0n, 0n}
    case ShCU{r}:
      Sp.Wd{True{}, Sp.AtExecute{Tc.Unsafe{}}, r, 1n, 0n, 0n}
    case ShCS{r, n}:
      Sp.Wd{True{}, Sp.AtExecute{Tc.Safe{}}, r, 1n+n, 0n, 0n}
    case ShD0{}:
      Sp.Wd{True{}, Sp.Settled{None{}}, False{}, 0n, 1n, 0n}
    case ShDU{}:
      Sp.Wd{True{}, Sp.Settled{Some{Tc.Unsafe{}}}, False{}, 1n, 1n, 0n}
    case ShDS{n}:
      Sp.Wd{True{}, Sp.Settled{Some{Tc.Safe{}}}, False{}, 1n+n, 1n, 0n}

def shstep.b(t: Tc.Now) -> Shape:
  match t:
    case Tc.Gone{}:
      ShD0{}
    case Tc.Offered{p}:
      match p:
        case Tc.Safe{}:
          ShCS{True{}, 0n}
        case Tc.Unsafe{}:
          ShCU{True{}}

def shstep.cs_t(t: Tc.Now, n: Nat) -> Shape:
  match t:
    case Tc.Gone{}:
      ShDS{n}
    case Tc.Offered{p}:
      match p:
        case Tc.Safe{}:
          ShCS{True{}, 1n+n}
        case Tc.Unsafe{}:
          ShDS{n}

def shstep.cu(r: Bool, e: Sp.Ev) -> Shape:
  match r:
    case True{}:
      match e:
        case Sp.Delta{}:
          ShCU{True{}}
        case Sp.Commit{}:
          ShCU{True{}}
        case Sp.Start{t}:
          ShCU{True{}}
        case Sp.Finish{}:
          ShDU{}
        case Sp.Crash{}:
          ShCU{False{}}
        case Sp.Abort{k}:
          ShDU{}
    case False{}:
      match e:
        case Sp.Delta{}:
          ShCU{False{}}
        case Sp.Commit{}:
          ShCU{False{}}
        case Sp.Start{t}:
          ShDU{}
        case Sp.Finish{}:
          ShCU{False{}}
        case Sp.Crash{}:
          ShCU{False{}}
        case Sp.Abort{k}:
          ShDU{}

def shstep.cs(r: Bool, n: Nat, e: Sp.Ev) -> Shape:
  match r:
    case True{}:
      match e:
        case Sp.Delta{}:
          ShCS{True{}, n}
        case Sp.Commit{}:
          ShCS{True{}, n}
        case Sp.Start{t}:
          ShCS{True{}, n}
        case Sp.Finish{}:
          ShDS{n}
        case Sp.Crash{}:
          ShCS{False{}, n}
        case Sp.Abort{k}:
          ShDS{n}
    case False{}:
      match e:
        case Sp.Delta{}:
          ShCS{False{}, n}
        case Sp.Commit{}:
          ShCS{False{}, n}
        case Sp.Start{t}:
          shstep.cs_t(t, n)
        case Sp.Finish{}:
          ShCS{False{}, n}
        case Sp.Crash{}:
          ShCS{False{}, n}
        case Sp.Abort{k}:
          ShDS{n}

def shstep(s: Shape, e: Sp.Ev) -> Shape:
  match s:
    case ShA{}:
      match e:
        case Sp.Delta{}:
          ShA{}
        case Sp.Commit{}:
          ShB{}
        case Sp.Start{t}:
          ShA{}
        case Sp.Finish{}:
          ShA{}
        case Sp.Crash{}:
          ShA{}
        case Sp.Abort{k}:
          ShA{}
    case ShB{}:
      match e:
        case Sp.Delta{}:
          ShB{}
        case Sp.Commit{}:
          ShB{}
        case Sp.Start{t}:
          shstep.b(t)
        case Sp.Finish{}:
          ShB{}
        case Sp.Crash{}:
          ShB{}
        case Sp.Abort{k}:
          ShD0{}
    case ShCU{r}:
      shstep.cu(r, e)
    case ShCS{r, n}:
      shstep.cs(r, n, e)
    case ShD0{}:
      ShD0{}
    case ShDU{}:
      ShDU{}
    case ShDS{n}:
      ShDS{n}

def shrun(es: List<&2, Sp.Ev>, s: Shape) -> Shape:
  match es:
    case Nil{}:
      s
    case e <> rest:
      shrun(rest, shstep(s, e))

def ep.step_cu(+r: Bool, +e: Sp.Ev) -> {embed(shstep.cu(r, e)) == ToolCall.ef_step(embed(ShCU{r}), e) : Sp.World}:
  match r:
    case True{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          match k:
            case True{}:
              {==}
            case False{}:
              {==}
    case False{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          match k:
            case True{}:
              {==}
            case False{}:
              {==}

def ep.step_cs(+r: Bool, +n: Nat, +e: Sp.Ev) -> {embed(shstep.cs(r, n, e)) == ToolCall.ef_step(embed(ShCS{r, n}), e) : Sp.World}:
  match r:
    case True{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          match k:
            case True{}:
              {==}
            case False{}:
              {==}
    case False{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          match t:
            case Tc.Gone{}:
              {==}
            case Tc.Offered{tr}:
              match tr:
                case Tc.Safe{}:
                  {==}
                case Tc.Unsafe{}:
                  {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          match k:
            case True{}:
              {==}
            case False{}:
              {==}

def ep.step(+s: Shape, +e: Sp.Ev) -> {embed(shstep(s, e)) == ToolCall.ef_step(embed(s), e) : Sp.World}:
  match s:
    case ShA{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          {==}
    case ShB{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          match t:
            case Tc.Gone{}:
              {==}
            case Tc.Offered{tr}:
              match tr:
                case Tc.Safe{}:
                  {==}
                case Tc.Unsafe{}:
                  {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          match k:
            case True{}:
              {==}
            case False{}:
              {==}
    case ShCU{r}:
      ep.step_cu(r, e)
    case ShCS{r, n}:
      ep.step_cs(r, n, e)
    case ShD0{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          {==}
    case ShDU{}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          {==}
    case ShDS{n}:
      match e:
        case Sp.Delta{}:
          {==}
        case Sp.Commit{}:
          {==}
        case Sp.Start{t}:
          {==}
        case Sp.Finish{}:
          {==}
        case Sp.Crash{}:
          {==}
        case Sp.Abort{k}:
          {==}

def ep.run(es: List<&2, Sp.Ev>, +s: Shape) -> {ToolCall.ef_run(es, embed(s)) == embed(shrun(es, s)) : Sp.World}:
  match es:
    case Nil{}:
      {==}
    case +e <> rest:
      %ep.step(s, e) : {ToolCall.ef_run(rest, _) == embed(shrun(rest, shstep(s, e))) : Sp.World}
      ep.run(rest, shstep(s, e))

def ep.from_w0(+es: List<&2, Sp.Ev>) -> {ToolCall.ef_run(es, Sp.w0()) == embed(shrun(es, ShA{})) : Sp.World}:
  ep.run(es, ShA{})

def ep.early(s: Shape) -> {Sp.early(embed(s)) == 0n : Nat}:
  match s:
    case ShA{}:
      {==}
    case ShB{}:
      {==}
    case ShCU{r}:
      {==}
    case ShCS{r, n}:
      {==}
    case ShD0{}:
      {==}
    case ShDU{}:
      {==}
    case ShDS{n}:
      {==}

def ep.once(s: Shape) -> {Bool.or(Sp.safe_intent(embed(s)), Nat.is_le(Sp.effects(embed(s)), 1n)) == True{} : Bool}:
  match s:
    case ShA{}:
      {==}
    case ShB{}:
      {==}
    case ShCU{r}:
      {==}
    case ShCS{r, n}:
      {==}
    case ShD0{}:
      {==}
    case ShDU{}:
      {==}
    case ShDS{n}:
      {==}

def ep.inert(es: List<&2, Sp.Ev>, no: {Sp.commits(es) == False{} : Bool}) -> {shrun(es, ShA{}) == ShA{} : Shape}:
  match es:
    case Nil{}:
      {==}
    case e <> rest:
      match e:
        case Sp.Delta{}:
          ep.inert(rest, no)
        case Sp.Commit{}:
          Logic.absurd_true({shrun(rest, ShB{}) == ShA{} : Shape}, no)
        case Sp.Start{t}:
          ep.inert(rest, no)
        case Sp.Finish{}:
          ep.inert(rest, no)
        case Sp.Crash{}:
          ep.inert(rest, no)
        case Sp.Abort{k}:
          ep.inert(rest, no)
