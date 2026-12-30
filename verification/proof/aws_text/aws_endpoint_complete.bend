import Base
import ../../bend/aws_text.bend as A
import ../../laws/aws_text.bend as AwsText
import ./base/region.bend as LR

def AwsText.aws_endpoint_complete(f, r, c, h):
  match f:
    case True{}:
      LR.awr.region_ep(r, c, h)
    case False{}:
      LR.awr.region_ep(r, c, h)
