import Base
import ../../bend/slash_args.bend as Sa
import ../../bend/ffi_slash_args.bend as FSa
import ../../bend/wire.bend as Wr
import ../../laws/base.bend as LawsBase
import ../../laws/wire.bend as Wire
import ../../laws/slash_args/entry.bend as SlashArgsEntry
import ../base/wire.bend as LWire
import ../wire/wire_strs_spells.bend as PWireStrsSpells
import ./base/entry.bend as LE
import ../base/wire_dec.bend as D

def SlashArgsEntry.slash_args_entry_answers(q, fit):
  match q:
    case FSa.QGoal{+a}:
      %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(a, "")), Wr.Got{a, ""}, Wire.wire_str_round_trip(a, "", fit)) : {FSa.ffi.got(FSa.get_goal(_)) == SlashArgsEntry.sae_reply(FSa.QGoal{a}) : String}
      {==}
    case FSa.QAuto{+a}:
      %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(a, "")), Wr.Got{a, ""}, Wire.wire_str_round_trip(a, "", fit)) : {FSa.ffi.got(FSa.get_auto(_)) == SlashArgsEntry.sae_reply(FSa.QAuto{a}) : String}
      LE.sae.auto(Sa.auto(a))
    case FSa.QWords{+a}:
      %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(a, "")), Wr.Got{a, ""}, Wire.wire_str_round_trip(a, "", fit)) : {FSa.ffi.got(FSa.get_words(_)) == SlashArgsEntry.sae_reply(FSa.QWords{a}) : String}
      Wire.wire_strs_spells(Sa.words(a), "")
    case FSa.QCommand{+long, +a}:
      %D.dcw.bool_back(long, Wr.put_str(a, "")) : {FSa.ffi.got(FSa.get_command.name(_)) == SlashArgsEntry.sae_reply(FSa.QCommand{long, a}) : String}
      %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(a, "")), Wr.Got{a, ""}, Wire.wire_str_round_trip(a, "", fit)) : {FSa.ffi.got(FSa.get_command(long, _)) == SlashArgsEntry.sae_reply(FSa.QCommand{long, a}) : String}
      LE.sae.auto(Sa.auto_command(a))
    case FSa.QAutonomous{+a}:
      %Equal.sym(Wr.Dec<String>, Wr.get_str(Wr.put_str(a, "")), Wr.Got{a, ""}, Wire.wire_str_round_trip(a, "", fit)) : {FSa.ffi.got(FSa.get_autonomous(_)) == SlashArgsEntry.sae_reply(FSa.QAutonomous{a}) : String}
      LE.sae.auto(Sa.auto(a))
