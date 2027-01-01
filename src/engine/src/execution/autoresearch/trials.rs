mod sandbox;

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use anyhow::{ensure, Context as _, Result};
use eukhe_bend::rules::autoresearch::{Config, TrialDecision, TrialRequest};
use eukhe_platform::path_policy::resolve;
use eukhe_shell::{paths, Steps};
use eukhe_types::path_policy::{PathClass, PathPolicy};
use futures::future::try_join_all;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest as _, Sha256};

use super::runner::{self, Harness};
use super::score::Spec;
use super::trial_tree::{Edit, TrialTree};
use super::{git, Autoresearch, Session};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Batch {
  spec: String,
  baseline: Option<String>,
  proposals: Vec<Vec<Edit>>,
  timeout_s: u64,
}

enum ConstraintWatch<'a> {
  Watching(&'a mut Session),
  Drifted,
}

struct Inputs<'a> {
  root: &'a Path,
  excluded: Vec<&'a Path>,
  harness: Harness,
  config: &'a Config,
  policy: &'a PathPolicy,
  spec: Spec,
  constraints: Option<String>,
  watch: Mutex<ConstraintWatch<'a>>,
  next_sample: AtomicU64,
}

impl Inputs<'_> {
  fn constraints_current(&self, workspace: Option<&git::Workspace>) -> Result<bool> {
    let mut watch = self
      .watch
      .lock()
      .map_err(|_| anyhow::anyhow!("trial constraint observation failed"))?;
    let ConstraintWatch::Watching(session) = &mut *watch else {
      return Ok(false);
    };
    if workspace.is_some() {
      session.opened()?.store.verified_prefix()?;
    }
    let current = workspace.is_none_or(|workspace| session.workspace == *workspace)
      && session.trial_constraints()? == self.constraints;
    if !current {
      *watch = ConstraintWatch::Drifted;
    }
    Ok(current)
  }

  async fn rules_current(&self, lab: &Autoresearch, protected: bool) -> Result<bool> {
    let workspace = git::Workspace::of(&lab.cwd).await?;
    Ok(
      self.constraints_current(Some(&workspace))?
        && (lab.gate)().paths == *self.policy
        && workspace.protected().await? == protected,
    )
  }

  async fn prepare(&self, edits: &[Edit]) -> Result<TrialTree> {
    let changed: Vec<_> = edits.iter().map(|edit| edit.path.clone()).collect();
    ensure!(
      git::deviations(&changed, &self.config.scope, &self.config.off_limits).is_empty(),
      "proposal outside experiment scope"
    );
    for edit in edits {
      let real = resolve(&self.root.join(&edit.path));
      let judged = paths::judge(self.policy, &real);
      ensure!(
        judged.class == PathClass::Inside
          && !judged.holds_secret
          && paths::own_write(self.policy, &real, judged.class).is_none(),
        "trial edit not permitted: {}",
        edit.path
      );
    }
    TrialTree::create(self.root, &self.excluded, edits, &self.spec.frozen).await
  }

  async fn compare(
    &self,
    baseline: &TrialTree,
    candidate: &TrialTree,
    steps: &impl Steps,
    reverse: bool,
  ) -> Result<(Value, Option<f64>)> {
    ensure!(
      candidate.identity() == baseline.identity(),
      "trial base changed"
    );
    let mut before = Vec::new();
    let mut after = Vec::new();
    for i in 0..self.spec.repeats {
      let first = (i % 2 == 0) != reverse;
      for control in [first, !first] {
        let (tree, samples) = if control {
          (baseline, &mut before)
        } else {
          (candidate, &mut after)
        };
        let id = self.next_sample.fetch_add(1, Ordering::Relaxed);
        let sample = sandbox::sample(tree, self.harness, self.policy, steps, id, &self.spec).await;
        self.constraints_current(None)?;
        match sample {
          Ok(value) => samples.push(value),
          Err(error) if !control && error.is::<sandbox::InvalidSample>() => {
            return Ok((json!({"rejected": error.to_string()}), None))
          }
          Err(error) => return Err(error),
        }
      }
    }
    let gain = self.spec.improvement(&before, &after)?;
    Ok((
      json!({"control":before,"candidate":after,"gain":gain,"median":self.spec.median(&after)?}),
      gain,
    ))
  }

  async fn screen(
    &self,
    batch: &Batch,
    base: &TrialTree,
    steps: &impl Steps,
    width: usize,
  ) -> Result<(Value, bool)> {
    use eukhe_bend::rules::trial_winner::Selection;

    let mut results = Vec::with_capacity(batch.proposals.len());
    let mut selection = Selection::default();
    for wave in batch.proposals.chunks(width) {
      let candidates = try_join_all(wave.iter().map(|edits| self.prepare(edits))).await?;
      let comparisons = try_join_all(
        candidates
          .iter()
          .map(|candidate| self.compare(base, candidate, steps, false)),
      )
      .await;
      try_join_all(candidates.into_iter().map(TrialTree::close)).await?;
      for (report, gain) in comparisons? {
        selection.observe(results.len(), gain)?;
        results.push(report);
      }
    }
    let (confirmation, winner) = if let Some(target) = selection.finish()? {
      let index = target.index();
      let fresh = self.prepare(&[]).await?;
      ensure!(fresh.identity() == base.identity(), "trial base changed");
      let candidate = self.prepare(&batch.proposals[index]).await?;
      let measured = self.compare(&fresh, &candidate, steps, true).await;
      candidate.close().await?;
      fresh.close().await?;
      let (report, gain) = measured?;
      (
        Some(json!({"index": index, "result": report})),
        target.winner(gain)?,
      )
    } else {
      (None, None)
    };
    let current = self.prepare(&[]).await?;
    let unchanged = current.identity() == base.identity();
    current.close().await?;
    Ok((
      json!({"results":results,"confirmation":confirmation,"winner":winner}),
      unchanged,
    ))
  }
}

impl Autoresearch {
  pub(super) async fn trials(
    &self,
    payload: &str,
    steps: &impl Steps,
    width: usize,
  ) -> Result<Value> {
    let started = tokio::time::Instant::now();
    ensure!(payload.len() <= 4 << 20, "trial batch exceeds 4 MiB");
    let batch: Batch = serde_json::from_str(payload)?;
    ensure!(
      batch.proposals.len() <= 256 && batch.proposals.iter().all(|edits| !edits.is_empty()),
      "expected at most 256 nonempty proposals"
    );
    ensure!(
      (1..=3600).contains(&batch.timeout_s),
      "trial batch timeout must be 1..3600 seconds"
    );
    let deadline = started + Duration::from_secs(batch.timeout_s);
    let result = tokio::time::timeout_at(
      deadline,
      self.evaluate_trials(&batch, payload, steps, width),
    )
    .await
    .context("trial batch timed out")?;
    ensure!(
      tokio::time::Instant::now() < deadline,
      "trial batch timed out"
    );
    result
  }

  async fn evaluate_trials(
    &self,
    batch: &Batch,
    payload: &str,
    steps: &impl Steps,
    width: usize,
  ) -> Result<Value> {
    let spec: Spec = serde_json::from_str(&batch.spec)?;
    spec.validate()?;
    let mut session = self.session().await?;
    let snapshot = session.snapshot()?;
    let config = snapshot
      .config
      .as_ref()
      .context("initialize autoresearch before screening trials")?;
    ensure!(
      spec.objective == config.metric && spec.direction == config.direction,
      "trial objective differs from active experiment"
    );
    let constraints = session.trial_constraints()?;
    let gate = (self.gate)();
    let root = gate
      .paths
      .roots()
      .first()
      .context("trial root outside workspace")?;
    ensure!(
      root == &session.workspace.root
        && !matches!(
          paths::judge_path(&gate.paths, root).class,
          PathClass::Outside | PathClass::Secret
        ),
      "trial root outside workspace"
    );
    let mut excluded = vec![self.home.parent().context("missing agent directory")?];
    excluded.extend(gate.paths.secret().iter().map(std::path::PathBuf::as_path));
    excluded.extend(
      gate
        .paths
        .protected()
        .iter()
        .filter_map(|rule| rule.entry()),
    );
    let harness = runner::discover(root).context("missing benchmark harness")?;
    ensure!(
      paths::judge_path(&gate.paths, &root.join(harness.path)).class == PathClass::Inside,
      "trial harness not permitted"
    );
    ensure!(
      spec.frozen.iter().any(|path| path == harness.path),
      "freeze {} explicitly",
      harness.path
    );
    let protected = session
      .protected_measurement(&snapshot, Some(harness))
      .await?;
    let branch = session.workspace.branch.clone();
    let inputs = Inputs {
      root,
      excluded,
      harness,
      config,
      policy: &gate.paths,
      spec,
      constraints,
      watch: Mutex::new(ConstraintWatch::Watching(&mut session)),
      next_sample: AtomicU64::new(0),
    };
    let base = inputs.prepare(&[]).await?;
    let contract = serde_json::to_vec(&(
      base.identity(),
      root.as_os_str().as_encoded_bytes(),
      branch,
      harness.path,
      &protected,
      &batch.spec,
      batch.timeout_s,
      config,
      &inputs.constraints,
      snapshot.segment,
    ))?;
    let key = format!("{:x}", Sha256::digest(contract));
    let request = TrialRequest {
      proposals: !batch.proposals.is_empty(),
      pinned: batch.baseline.as_ref() == Some(&key),
    };
    let measured = async {
      let prepared = inputs.prepare(&[]).await?;
      let source_matches = prepared.identity() == base.identity();
      prepared.close().await?;
      let rules_current = inputs.rules_current(self, protected.is_some()).await?;
      let action = request.decide(source_matches, rules_current)?;
      let (report, source_current) = match action {
        TrialDecision::Freeze => (json!({"baseline": key, "source":base.identity(), "harness":harness.path, "unit":config.unit}), source_matches),
        TrialDecision::Stale => anyhow::bail!("missing or stale frozen trial baseline"),
        TrialDecision::Drift => anyhow::bail!("trial inputs changed during preparation"),
        TrialDecision::Screen => {
          let (mut report, unchanged) = inputs.screen(batch, &base, steps, width.max(1)).await?;
          report["baseline"] = json!(key);
          report["batch"] = json!(format!("{:x}", Sha256::digest(payload)));
          (report, unchanged)
        }
      };
      let rules_current = inputs.rules_current(self, protected.is_some()).await?;
      ensure!(request.decide(source_current, rules_current)? == action, "trial base or constraints changed during measurement");
      Ok(report)
    }.await;
    base.close().await?;
    let report = measured?;
    drop(inputs);
    if let Some(evidence) = protected {
      evidence.unchanged(&session.workspace).await?;
    }
    Ok(report)
  }
}
