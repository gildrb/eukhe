import Base
import ../color.bend as Co

type Val is Data:
  Dflt{}
  Idx{i: U32}
  Hex{c: Co.Rgb}

type Json is Data:
  JStr{s: String, at: Maybe<&2, Nat>}
  JNum{text: String}
  JOther{text: String}

type Var is Data:
  Var{name: String, val: Json}

type REnt is Data:
  REnt{key: String, t: Maybe<&2, U32>, val: Json}

type RFile is Data:
  RFile{name: String, vars: List<&2, Var>, cols: List<&2, REnt>, page: Maybe<&2, Json>, card: Maybe<&2, Json>, info: Maybe<&2, Json>}

type Ent is Data:
  Ent{t: U32, v: Val}

type Th is Data:
  Th{name: String, cols: List<&2, Ent>, page: Maybe<&2, Co.Rgb>, card: Maybe<&2, Co.Rgb>, info: Maybe<&2, Co.Rgb>}

type Why is Data:
  Circular{name: String}
  NotFound{name: String}
  BadHex{text: String}
  BadValue{text: String}

type Surf is Data:
  OnPage{}
  OnCard{}
  OnInfo{}

type Fault is Data:
  Unknown{key: String}
  InColor{key: String, why: Why}
  Missing{ts: List<&2, U32>}
  InExport{at: Surf, why: Why}
