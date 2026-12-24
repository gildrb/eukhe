import Base
import ../../laws/optchat/queries.bend as OptchatQueries
import ./base/chain.bend as LAC

def OptchatQueries.optchat_fit_chain(m, t, budget, ph, info, v):
  LAC.ch.fit(m, t, budget, ph, info, v)
