import Base
import ../../bend/supervise.bend as Su
import ../../laws/supervise.bend as Supervise

def Supervise.restart_counts_ages(c, s, g):
  match s:
    case Su.St{a, n}:
      {==}
