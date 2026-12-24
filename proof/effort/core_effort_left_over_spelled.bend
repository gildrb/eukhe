import Base
import ../../laws/effort/ladder.bend as EffortLadder
import ./core_effort_answers_spelled/spell.bend as ES

def EffortLadder.core_effort_left_over_spelled(q, fits, c, t):
  ES.es.run(q, SCon{c, t}, fits)
