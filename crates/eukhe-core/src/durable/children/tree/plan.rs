use std::path::Path;

use eukhe_bend::rules::agent_tree::{Bounds, Crown, CrownEvent, Event, Lim, Node, Scope};
use eukhe_types::budget::{BudgetDimension, BudgetLimits, BudgetReport};
use eukhe_types::pi_ai::Usage;

use crate::child_workspace::unit_of;

pub(crate) const MARGIN_MS: u64 = 120_000;

#[must_use]
pub(crate) fn unit_path(path: &str) -> String {
  let trimmed = path.trim().trim_start_matches("./").trim_end_matches('/');
  if trimmed == "." {
    String::new()
  } else {
    trimmed.to_owned()
  }
}

#[must_use]
pub(crate) fn refine(mut crown: Crown, mut units: Vec<String>, path: &str) -> (Crown, Vec<String>) {
  if units.iter().any(|unit| unit == path) {
    return (crown, units);
  }
  let enclosing = unit_of(&units, Path::new(path));
  let column = |scope: &Scope| enclosing.is_some_and(|unit| scope[unit]);
  refine_node(&mut crown.tree, units.len(), &column);
  units.push(path.to_owned());
  (crown, units)
}

fn refine_node(node: &mut Node, before: usize, column: &impl Fn(&Scope) -> bool) {
  let info = match node {
    Node::Leaf(info) => info,
    Node::Split {
      info,
      own,
      left,
      right,
    } => {
      let owned = column(own);
      own.push(owned);
      refine_node(left, before, column);
      refine_node(right, before, column);
      info
    }
  };
  let owned = column(&info.scope);
  info.scope.push(owned);
  if info.patch.len() == before {
    info.patch.push(None);
  }
}

#[must_use]
pub(crate) fn mask(units: &[String], paths: &[String]) -> Scope {
  units
    .iter()
    .map(|unit| {
      paths
        .iter()
        .any(|path| Path::new(unit).starts_with(path.as_str()))
    })
    .collect()
}

#[must_use]
pub(crate) fn rest(scope: &[bool], left: &[bool], right: &[bool]) -> Scope {
  scope
    .iter()
    .zip(left.iter().zip(right))
    .map(|(owned, (left, right))| *owned && !left && !right)
    .collect()
}

#[must_use]
pub(crate) fn paths(units: &[String], scope: &[bool]) -> Vec<String> {
  units
    .iter()
    .zip(scope)
    .filter(|(_, owned)| **owned)
    .map(|(unit, _)| unit.clone())
    .collect()
}

#[must_use]
pub(crate) fn bounds(crown: &Crown, event: &CrownEvent) -> Bounds {
  fn shape(node: &Node) -> (u64, u64) {
    match node {
      Node::Leaf(_) => (0, 1),
      Node::Split { left, right, .. } => {
        let (left_depth, left_nodes) = shape(left);
        let (right_depth, right_nodes) = shape(right);
        (
          1 + left_depth.max(right_depth),
          1 + left_nodes + right_nodes,
        )
      }
    }
  }
  let (depth, nodes) = shape(&crown.tree);
  let nodes = nodes + u64::try_from(crown.helps.len()).expect("help count fits u64");
  let (max_depth, max_nodes) = match event {
    CrownEvent::Tree(Event::Split { at, .. }) => (
      depth.max(u64::try_from(at.len()).expect("tree path fits u64") + 1),
      nodes + 2,
    ),
    CrownEvent::Help { .. } => (depth, nodes + 1),
    _ => (depth, nodes),
  };
  Bounds {
    max_depth,
    max_nodes,
    margin: match crown.tree.info().deadline {
      Lim::Unlimited => 0,
      Lim::Value(_) => MARGIN_MS,
    },
  }
}

#[must_use]
pub(crate) fn hold(room: Lim, worst_request: u64) -> u64 {
  match room {
    Lim::Unlimited => 0,
    Lim::Value(room) => worst_request.saturating_mul(2).max(room / 10),
  }
}

const TREE_DIMENSIONS: [BudgetDimension; 4] = [
  BudgetDimension::Cost,
  BudgetDimension::Tokens,
  BudgetDimension::Requests,
  BudgetDimension::ToolCalls,
];

#[must_use]
pub(crate) fn dimension(limits: &BudgetLimits) -> Option<BudgetDimension> {
  TREE_DIMENSIONS
    .into_iter()
    .find(|dimension| limits.get(*dimension).is_some())
}

#[must_use]
#[expect(
  clippy::cast_possible_truncation,
  clippy::cast_sign_loss,
  reason = "a non-negative cost in micro-dollars far below u64::MAX"
)]
pub(crate) fn spent(usage: &Usage, dimension: BudgetDimension) -> u64 {
  match dimension {
    BudgetDimension::Cost => (usage.cost.total.max(0.0) * 1_000_000.0).round() as u64,
    BudgetDimension::Tokens => usage.total_tokens,
    BudgetDimension::Time | BudgetDimension::Requests | BudgetDimension::ToolCalls => 0,
  }
}

#[must_use]
pub(crate) fn child_limits(
  report: &BudgetReport,
  dimension: BudgetDimension,
  amount: u64,
  time_left_ms: Option<u64>,
) -> BudgetLimits {
  let base = report.free.get(dimension).max(1);
  TREE_DIMENSIONS
    .into_iter()
    .filter(|other| report.limits.get(*other).is_some())
    .fold(BudgetLimits::default(), |limits, other| {
      let share = if other == dimension {
        amount
      } else {
        u64::try_from(u128::from(report.free.get(other)) * u128::from(amount) / u128::from(base))
          .unwrap_or(u64::MAX)
      };
      limits.with(other, Some(share))
    })
    .with(
      BudgetDimension::Time,
      report.limits.time_ms.and(time_left_ms),
    )
}
