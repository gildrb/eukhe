import Base
import ../../bend/aws_text.bend as A
import ../../laws/aws_text.bend as AwsText
import ./base/region.bend as LR

def AwsText.aws_arn_complete(a, r, rest, ha, hr):
  match a:
    case None{}:
      LR.awr.region_arn(r, rest, hr)
    case Some{x}:
      LR.awr.part_arn(x, r, rest, ha, hr)
