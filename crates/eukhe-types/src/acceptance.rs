//! Verified-completion wire state. The `acceptance_update` session event
//! and the attach snapshot's `state.acceptance` field carry this object to
//! every attached surface (TUI, ACP, CLI, SDK clients), so the shared
//! vocabulary lives in eukhe-types; the verifier (evidence, verdicts, the
//! compiled core's decisions) lives in eukhe-core. Field shape: camelCase,
//! optional keys omitted.

use serde::{Deserialize, Serialize};

/// What one acceptance check asks. Set by the task's owner, never by the
/// worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum CheckSpec {
    /// A shell command the harness runs in the session cwd: confirmed
    /// exactly when it exits with `expect` and no `protect` file changed.
    Command {
        command: String,
        /// The expected exit code.
        #[serde(default)]
        expect: u32,
        /// The time limit; the default when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        /// Files the worker must not change (the check's own tests or
        /// script), relative to the session cwd.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        protect: Vec<String>,
        /// The share of deliberate breaks of the changed code the check
        /// must catch before it certifies done, in percent; absent:
        /// [`DEFAULT_STRENGTH`]; 0: the owner waives it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strength: Option<u32>,
    },
    /// A condition a judge (a separate model request) decides from evidence the harness
    /// gathers: the output of the other checks of the round and of the
    /// `evidence` commands (the workspace diff when there is neither).
    Judge {
        condition: String,
        /// Shell commands whose output the judge reads.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        evidence: Vec<String>,
        /// The judge's model (`provider/id`); the session's when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// A loop's until-condition: a shell command that exits 0 when the
    /// condition holds and 1 when it does not yet.
    Until {
        command: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout_ms: Option<u64>,
        /// As [`CheckSpec::Command`]'s `strength`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strength: Option<u32>,
    },
    /// The task's intent: an independent judge reads the user's own
    /// messages (never the worker's), decides what the conversation asks
    /// for now (a later requirement extends the task, a dropped one is
    /// gone, a side question adds none) and whether the final state, as
    /// the harness observes it, meets it.
    Intent {
        /// The judge's model (`provider/id`); the session's when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
}

impl CheckSpec {
    /// The intent check with the session's model.
    #[must_use]
    pub fn intent() -> Self {
        Self::Intent { model: None }
    }

    /// What the owner asks of the check's strength: a command and an
    /// until-condition must catch their share of the breaks; a judge and
    /// the intent check have no code to break.
    #[must_use]
    pub fn bar(&self) -> StrengthBar {
        match self {
            Self::Command { strength, .. } | Self::Until { strength, .. } => {
                match strength.unwrap_or(DEFAULT_STRENGTH) {
                    0 => StrengthBar::Waived,
                    pct => StrengthBar::Needs(pct),
                }
            }
            Self::Judge { .. } | Self::Intent { .. } => StrengthBar::Exempt,
        }
    }
}

/// The share of the breaks a gauged check must catch when its owner names
/// none, in percent.
pub const DEFAULT_STRENGTH: u32 = 80;

/// What the owner asks of a check's strength.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrengthBar {
    /// A judge or the intent check: no code to break for it.
    Exempt,
    /// The owner waived it (`--strength 0`): it neither shows nor blocks.
    Waived,
    /// It must catch at least this percent of the breaks.
    Needs(u32),
}

/// The checks an owner's surface sets (the CLI's flags, `/accept`, the
/// `set_acceptance` command, a parent's spawn): `explicit`, then the
/// intent check unless `intent` is false or `explicit` already holds one.
/// The intent check goes last: its judge reads the round's other checks.
#[must_use]
pub fn owner_checks(explicit: Vec<CheckSpec>, intent: bool) -> Vec<CheckSpec> {
    let mut checks = explicit;
    if intent
        && !checks
            .iter()
            .any(|check| matches!(check, CheckSpec::Intent { .. }))
    {
        checks.push(CheckSpec::intent());
    }
    checks
}

crate::pi_ai::string_enum! {
    /// The verdict of one check on one state.
    pub enum CheckVerdict {
        Confirmed => "confirmed",
        Refuted => "refuted",
        /// The check itself failed to judge (no exit code, a timeout, a judge
        /// with no readable answer): never read as passed or failed.
        Broken => "broken",
        /// Nothing was learned (a cancelled check).
        Unjudged => "unjudged",
    }
}

crate::pi_ai::string_enum! {
    /// The label of a result.
    pub enum AcceptanceLabel {
        /// There is a check, every check is confirmed on the final state and
        /// the run's programs ran confined. No confinement exists yet, so no
        /// result carries it.
        Verified => "verified",
        /// A check is refuted on the final state.
        Failed => "failed",
        /// Neither: no checks, or a check that did not judge the final state,
        /// is broken or unjudged.
        Unverified => "unverified",
        /// There is a check and every check is confirmed on the final state,
        /// while the run's programs ran unconfined: they could reach what the
        /// checks read. Done is certified: the checks were shown to catch
        /// broken code.
        ChecksPassedUnconfined => "checks_passed_unconfined",
        /// Every check is confirmed on the final state, but done is not
        /// certified: a check let the deliberate breaks of the changed code
        /// through, was not measured on that state, or no check could be
        /// measured (only judges).
        ChecksPassedNotCertified => "checks_passed_not_certified",
    }
}

impl AcceptanceLabel {
    /// The label as surfaces show it.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Failed => "failed",
            Self::Unverified => "unverified",
            Self::ChecksPassedUnconfined => "checks passed, unconfined",
            Self::ChecksPassedNotCertified => "checks passed, not certified",
        }
    }

    /// Done: every check is confirmed on the final state and done is
    /// certified (verified, or checks passed, unconfined).
    #[must_use]
    pub fn passed(self) -> bool {
        matches!(self, Self::Verified | Self::ChecksPassedUnconfined)
    }
}

#[cfg(test)]
mod tests {
    use super::{AcceptanceLabel, CheckVerdict};

    /// The verdict and label words the acceptance rows, reports and ACP
    /// run reports write (`slug` renamed to `as_str` with the shared
    /// vocabulary macro): the words must not drift from the wire.
    #[test]
    fn verdict_and_label_wire_words_are_pinned() {
        for (verdict, word) in [
            (CheckVerdict::Confirmed, "confirmed"),
            (CheckVerdict::Refuted, "refuted"),
            (CheckVerdict::Broken, "broken"),
            (CheckVerdict::Unjudged, "unjudged"),
        ] {
            assert_eq!(verdict.as_str(), word);
            assert_eq!(CheckVerdict::parse(word), Some(verdict));
        }
        for (label, word) in [
            (AcceptanceLabel::Verified, "verified"),
            (AcceptanceLabel::Failed, "failed"),
            (AcceptanceLabel::Unverified, "unverified"),
            (
                AcceptanceLabel::ChecksPassedUnconfined,
                "checks_passed_unconfined",
            ),
            (
                AcceptanceLabel::ChecksPassedNotCertified,
                "checks_passed_not_certified",
            ),
        ] {
            assert_eq!(label.as_str(), word);
            assert_eq!(AcceptanceLabel::parse(word), Some(label));
        }
    }
}

/// How one blind attack on the checks ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttackOutcome {
    /// Its wrong code passed every gauged check, its witness printed the
    /// required output on the code under test and another on the wrong
    /// code, and the judge agreed: the checks let it through.
    Survived,
    /// Its witness does not print the required output on the code under
    /// test, and the judge agreed the task requires it: the code under test
    /// is wrong. It keeps done from being certified, as a survivor does.
    Fails,
    /// The checks caught it, its witness did not show it wrong (it prints
    /// the required output on both versions), or the judge rejected it.
    Clean,
    /// It did not run (the budget, the time, a reply that did not read, no
    /// verdict of the judge): it shows nothing.
    Unrun,
}

/// One blind attack on the checks: an attacker that never saw the
/// worker's transcript wrote wrong code for the task and a witness, a
/// command and the output the task requires of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttackMark {
    pub outcome: AttackOutcome,
    /// The state the attack was made on.
    pub at: u64,
    /// The file the attack replaced, relative to the workspace (empty
    /// when none was written).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    /// The witness command.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub witness: String,
    /// The output the task requires of the witness.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub required: String,
    /// What the witness printed on the wrong code, cut to a bound.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub got: String,
    /// Why it ended as it did, in one line.
    pub note: String,
    /// When the attack ended (ms since the epoch).
    pub attacked_at: u64,
}

/// One deliberate break of the changed code that the check let through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Survivor {
    /// The file, relative to the workspace.
    pub path: String,
    /// The line, from 1.
    pub line: u32,
    /// What the break did (`` `<` to `<=` ``, `line dropped`).
    pub change: String,
}

/// What the verifier measured of a check's strength on one state: it broke
/// the code the task changed on purpose in a scratch copy and ran the
/// check on each broken copy.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrengthMark {
    /// The breaks the check caught (it did not pass on them).
    pub caught: u64,
    /// The breaks run.
    pub ran: u64,
    /// The breaks planned (the sample of the breaks of the changed lines).
    pub planned: u64,
    /// The state the breaks were made from.
    pub at: u64,
    /// The breaks the check let through (the first ones, cut to a bound).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub survivors: Vec<Survivor>,
    /// Why fewer breaks ran than planned, or why none was planned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// When the measurement ended (ms since the epoch).
    pub measured_at: u64,
}

/// A file a check protects, as its owner left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectedFile {
    pub path: String,
    /// The sha256 of its bytes when the check was set; `None`: no such
    /// file then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

/// The last verdict of a check, with what the harness observed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub verdict: CheckVerdict,
    /// The state the verdict judged: the conversation's newest tool
    /// result then. A later effect of the worker makes it stale.
    pub at: u64,
    /// One line: how the check ended (`exited with code 1`, `the judge
    /// answered FAIL`, `protected file changed: tests/x.py`).
    pub summary: String,
    /// What the harness observed (the command's output, the judge's
    /// reply), cut to a bound.
    pub evidence: String,
    /// When the verdict was recorded (ms since the epoch).
    pub judged_at: u64,
}

/// One acceptance check and its last verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceCheck {
    pub spec: CheckSpec,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub protected: Vec<ProtectedFile>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CheckResult>,
    /// The last measurement of the check's strength; only the verifier
    /// records it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strength: Option<StrengthMark>,
}

/// How the last claim ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceEnd {
    pub label: AcceptanceLabel,
    /// The state the claim was judged on.
    pub at: u64,
    /// When it ended (ms since the epoch).
    pub ended_at: u64,
    /// The returns in a row to the worker the claim made before it ended
    /// (an end clears the count the state carries).
    #[serde(default)]
    pub returns: u64,
}

/// The acceptance of one conversation as every surface reads it (the
/// `acceptance_update` event payload and `state.acceptance`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceState {
    /// The label of the result on the conversation's state now: the
    /// compiled core's. `unverified` with no checks.
    pub label: AcceptanceLabel,
    /// The conversation's state now: it moves with the newest effect, the
    /// newest user message and the workspace; 0 before any of them.
    pub state: u64,
    /// The revision of the checks: it grows each time the owner sets them.
    pub revision: u64,
    pub checks: Vec<AcceptanceCheck>,
    /// A claim of "done" waits for its verdict.
    pub claimed: bool,
    /// How many times in a row a refuted claim went back to the worker.
    pub tries: u64,
    /// The most returns in a row before a refuted claim ends failed.
    pub max_returns: u64,
    /// How the last claim ended; cleared by the worker's next effect and
    /// by a change of the checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_end: Option<AcceptanceEnd>,
    /// The blind attacks on the checks made on the newest state the
    /// verifier attacked; only the verifier records them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attacks: Vec<AttackMark>,
}

impl Default for AcceptanceState {
    fn default() -> Self {
        Self {
            label: AcceptanceLabel::Unverified,
            state: 0,
            revision: 0,
            checks: Vec::new(),
            claimed: false,
            tries: 0,
            max_returns: DEFAULT_MAX_RETURNS,
            last_end: None,
            attacks: Vec::new(),
        }
    }
}

/// The checks a session starts with: the CLI's `--accept-cmd` and
/// `--accept-judge` flags, a client's create config (`acceptance`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptanceSeed {
    /// The explicit checks.
    #[serde(default)]
    pub checks: Vec<CheckSpec>,
    /// The most returns in a row; the default when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_returns: Option<u64>,
    /// Whether the intent check joins the explicit ones (default true).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub intent: bool,
}

impl AcceptanceSeed {
    /// The checks the session starts with: [`owner_checks`] of this seed.
    #[must_use]
    pub fn specs(&self) -> Vec<CheckSpec> {
        owner_checks(self.checks.clone(), self.intent)
    }
}

fn yes() -> bool {
    true
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_yes(value: &bool) -> bool {
    *value
}

/// The default of [`AcceptanceState::max_returns`].
pub const DEFAULT_MAX_RETURNS: u64 = 3;
