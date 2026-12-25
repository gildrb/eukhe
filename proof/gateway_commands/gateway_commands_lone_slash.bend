import Base
import ../../bend/gateway_commands.bend as Gc
import ../../bend/gateway_answer.bend as Ga
import ../../bend/slash_suggest.bend as Ss
import ../../laws/gateway_answer.bend as GatewayAnswer
import ../../laws/gateway_commands.bend as GatewayCommands
import ../gateway_answer/base.bend as LGa
import ./base.bend as LA

def GatewayCommands.gateway_commands_lone_slash(t, sess, well, ws, own):
  Equal.trans(Gc.Out, Gc.parse(GatewayAnswer.ga_spell(t), sess), Gc.known("", [], Gc.find("", Gc.names(Gc.specs()), 0n)), Gc.OAnswer{GatewayCommands.gc_help()}, LA.gcb.known(t, sess, SNil{}, [], well, ws, {==}, own), {==})
