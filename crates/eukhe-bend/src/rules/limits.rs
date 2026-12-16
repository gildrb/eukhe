//! The limits of a run (`bend/limits.bend`, entry `bend/ffi_limits.bend`;
//! `laws/limits.bend`, spec `spec/budget/limits.bend`). A run is what one
//! request of the principal starts; each of its dimensions (money, tokens,
//! time, tool calls, model requests) holds a number or `unlimited`, and
//! the source it came from. [`fill`] gives a run its limits; [`profile`]
//! and [`preset`] are the limits profile and the shipped presets of a kind;
//! [`plan_wraps`] and [`plan_notice`] read a plan's quota windows;
//! [`floor`] says whether a run's limits hold its first request; [`renew`]
//! sets an account to a run's limits; [`prefix`] reads the `/b` words at
//! the start of a message. Rust gathers the facts; it decides nothing.
//!
//! Every number crosses the wire, so each stays within
//! [`NAT_MAX`](crate::wire::NAT_MAX); a number past it is an [`Error`].

use crate::rules::budget::{
    get_acct, get_dimension, put_acct, put_amt, put_ask, Acct, Amt, Ask, Dim,
};
use crate::wire::{Reader, WireError, Writer};
use crate::{Entry, Error};
pub use eukhe_types::budget::{AuthClass as Auth, BudgetLimitsMode as Toggle, RunKind as Kind};
use eukhe_types::budget::{LimitValue, RunLimits};

/// Where a dimension's limit came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Src {
    /// Nothing set it: until finished (the default).
    UntilFinished,
    /// The principal set it for this run.
    Set,
    /// The limits profile (limits on).
    LimitsProfile,
    /// The principal's profile for the kind (limits on).
    Profile,
    /// The preset at this place among the presets given to [`fill`].
    Preset(usize),
}

/// A source per dimension, in the order of [`RunLimits`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Srcs {
    pub cost: Src,
    pub tok: Src,
    pub ms: Src,
    pub calls: Src,
    pub reqs: Src,
}

/// A run's limits, every dimension filled, and their sources.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filled {
    pub lims: RunLimits,
    pub srcs: Srcs,
}

/// A shipped preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scale {
    /// A quarter of the limits profile.
    Quick,
    /// Four times the limits profile.
    Deep,
}

/// A plan quota window's last reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub label: String,
    /// Used, in permille (may pass 1000).
    pub used_permille: u64,
}

/// The windows to tell of now and the labels told of since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    /// Places in the windows given, in order.
    pub now: Vec<usize>,
    /// The labels told of: the next call's `told`.
    pub told: Vec<String>,
}

/// A key of a `/b` pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Cost,
    Tokens,
    Time,
    Calls,
    Requests,
}

/// The `/b` prefix of a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Prefix {
    /// The presets named (places in the names given, in order), the
    /// `key=value` pairs (each value with its full-width chars read as
    /// ASCII and `,` as `.`), and the rest of the message verbatim. A
    /// message with no `/b` prefix is all `rest`.
    Read {
        presets: Vec<usize>,
        pairs: Vec<(Key, String)>,
        rest: String,
    },
    /// A pair with an empty value or a key given twice: the word as typed.
    Refused { word: String },
}

fn put_kind(w: &mut Writer, kind: Kind) {
    w.tag(kind as u32);
}

fn put_auth(w: &mut Writer, auth: Auth) {
    w.tag(auth as u32);
}

fn put_val(w: &mut Writer, val: Option<LimitValue>) {
    match val {
        None => w.tag(0),
        Some(LimitValue::At(n)) => w.tag(1).nat(n),
        Some(LimitValue::Unlimited) => w.tag(2),
    };
}

fn put_lims(w: &mut Writer, lims: &RunLimits) {
    put_val(w, lims.cost_micros);
    put_val(w, lims.tokens);
    put_val(w, lims.time_ms);
    put_val(w, lims.tool_calls);
    put_val(w, lims.requests);
}

fn get_val(r: &mut Reader<'_>) -> Result<Option<LimitValue>, WireError> {
    Ok(match r.tag_of(3, "a limit")? {
        0 => None,
        1 => Some(LimitValue::At(r.nat()?)),
        // `tag_of` answers a tag below 3: this is 2.
        _ => Some(LimitValue::Unlimited),
    })
}

fn get_lims(r: &mut Reader<'_>) -> Result<RunLimits, WireError> {
    Ok(RunLimits {
        cost_micros: get_val(r)?,
        tokens: get_val(r)?,
        time_ms: get_val(r)?,
        tool_calls: get_val(r)?,
        requests: get_val(r)?,
    })
}

fn get_src(r: &mut Reader<'_>) -> Result<Src, WireError> {
    Ok(match r.tag_of(5, "a limit source")? {
        0 => Src::UntilFinished,
        1 => Src::Set,
        2 => Src::LimitsProfile,
        3 => Src::Profile,
        // `tag_of` answers a tag below 5: this is 4.
        _ => Src::Preset(r.count()?),
    })
}

/// The limits of a run of `kind` paid by `auth`: per dimension `set` (the
/// principal's limits for this run), else the last of `presets` (in the
/// order typed) that gives it, else with `toggle` on `own` (the
/// principal's profile for the kind), else the limits profile, else
/// unlimited until finished.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn fill(
    toggle: Toggle,
    kind: Kind,
    auth: Auth,
    set: &RunLimits,
    presets: &[RunLimits],
    own: &RunLimits,
) -> Result<Filled, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(0).bool(toggle == Toggle::On);
            put_kind(w, kind);
            put_auth(w, auth);
            put_lims(w, set);
            w.list(presets, |w, preset| {
                put_lims(w, preset);
            });
            put_lims(w, own);
        },
        |r| {
            let lims = get_lims(r)?;
            Ok(Filled {
                lims,
                srcs: Srcs {
                    cost: get_src(r)?,
                    tok: get_src(r)?,
                    ms: get_src(r)?,
                    calls: get_src(r)?,
                    reqs: get_src(r)?,
                },
            })
        },
    )
}

/// The limits profile of `kind` paid by `auth`: time, tool calls (unset
/// for a local model) and model requests; money and tokens unset.
///
/// # Errors
///
/// A failure of the compiled core.
pub fn profile(kind: Kind, auth: Auth) -> Result<RunLimits, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(1);
            put_kind(w, kind);
            put_auth(w, auth);
        },
        get_lims,
    )
}

/// The shipped preset `scale` of `kind` paid by `auth`.
///
/// # Errors
///
/// A failure of the compiled core.
pub fn preset(scale: Scale, kind: Kind, auth: Auth) -> Result<RunLimits, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(2).tag(scale as u32);
            put_kind(w, kind);
            put_auth(w, auth);
        },
        get_lims,
    )
}

/// The place of the first window whose used permille is at or past
/// `1000 - reserve_permille`, if any.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn plan_wraps(used_permille: &[u64], reserve_permille: u64) -> Result<Option<usize>, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(3).count(used_permille.len());
            for used in used_permille {
                w.nat(*used);
            }
            w.nat(reserve_permille);
        },
        |r| r.optional(Reader::count),
    )
}

/// The windows to tell of: each reading at or past `1000 -
/// reserve_permille` whose label is not in `told`; a reading below it
/// takes its label out of `told`.
///
/// # Errors
///
/// A number or string past the wire, or a failure of the compiled core.
pub fn plan_notice(
    windows: &[Window],
    reserve_permille: u64,
    told: &[String],
) -> Result<Told, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(4).count(windows.len());
            for window in windows {
                w.str(&window.label).nat(window.used_permille);
            }
            w.nat(reserve_permille).count(told.len());
            for label in told {
                w.str(label);
            }
        },
        |r| {
            Ok(Told {
                now: r.list(Reader::count)?,
                told: r.list(crate::wire::read_string)?,
            })
        },
    )
}

/// The first dimension in which `lims` cannot hold the run's first work
/// request `first` with its final-answer reserve `keep`, if any; an
/// unbounded dimension holds anything.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn floor(lims: &RunLimits, first: Ask, keep: Ask) -> Result<Option<Dim>, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(5);
            put_lims(w, lims);
            put_ask(w, first);
            put_ask(w, keep);
        },
        |r| r.optional(get_dimension),
    )
}

/// `acct` set to `lims`: free in each bounded dimension becomes its limit
/// less what the run used (spent since `mark`, the account's spent when
/// the run started; held; lent), a time limit puts the deadline at `now`
/// (Unix ms) plus it; spent, lent, the overrun and the holds stay.
///
/// # Errors
///
/// A number past the wire, or a failure of the compiled core.
pub fn renew(lims: &RunLimits, mark: Amt, now: u64, acct: &Acct) -> Result<Acct, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(6);
            put_lims(w, lims);
            put_amt(w, mark);
            w.nat(now);
            put_acct(w, acct);
        },
        get_acct,
    )
}

/// The `/b` prefix of `text`, with `names` the preset names.
///
/// # Errors
///
/// A string past the wire, or a failure of the compiled core.
pub fn prefix(text: &str, names: &[&str]) -> Result<Prefix, Error> {
    Entry::Limits.try_decide(
        |w| {
            w.tag(7).str(text).count(names.len());
            for name in names {
                w.str(name);
            }
        },
        |r| {
            if r.tag_of(2, "a prefix")? == 1 {
                return Ok(Prefix::Refused {
                    word: r.str()?.to_string(),
                });
            }
            let presets = r.list(Reader::count)?;
            let pairs = r.list(|r| {
                let key = r.choice(
                    "a limit key",
                    &[Key::Cost, Key::Tokens, Key::Time, Key::Calls, Key::Requests],
                )?;
                Ok((key, r.str()?.to_string()))
            })?;
            Ok(Prefix::Read {
                presets,
                pairs,
                rest: r.str()?.to_string(),
            })
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With limits off a run is until finished unless the principal sets
    /// a limit; with limits on the limits profile fills time, tool calls
    /// and requests, money and tokens stay until finished.
    #[test]
    fn a_run_fills_from_set_presets_and_the_profiles() {
        let unset = RunLimits::default();
        let set = RunLimits {
            cost_micros: Some(LimitValue::At(2_000_000)),
            ..unset
        };
        let quick = preset(Scale::Quick, Kind::Interactive, Auth::ApiKey).unwrap();
        assert_eq!(
            [
                fill(
                    Toggle::Off,
                    Kind::Interactive,
                    Auth::ApiKey,
                    &set,
                    &[],
                    &unset
                )
                .unwrap(),
                fill(Toggle::On, Kind::Loop, Auth::Local, &unset, &[], &unset).unwrap(),
                fill(
                    Toggle::Off,
                    Kind::Interactive,
                    Auth::ApiKey,
                    &unset,
                    &[quick],
                    &unset
                )
                .unwrap(),
            ],
            [
                Filled {
                    lims: RunLimits {
                        cost_micros: Some(LimitValue::At(2_000_000)),
                        tokens: Some(LimitValue::Unlimited),
                        time_ms: Some(LimitValue::Unlimited),
                        tool_calls: Some(LimitValue::Unlimited),
                        requests: Some(LimitValue::Unlimited),
                    },
                    srcs: Srcs {
                        cost: Src::Set,
                        tok: Src::UntilFinished,
                        ms: Src::UntilFinished,
                        calls: Src::UntilFinished,
                        reqs: Src::UntilFinished,
                    },
                },
                Filled {
                    lims: RunLimits {
                        cost_micros: Some(LimitValue::Unlimited),
                        tokens: Some(LimitValue::Unlimited),
                        time_ms: Some(LimitValue::At(28_800_000)),
                        tool_calls: Some(LimitValue::Unlimited),
                        requests: Some(LimitValue::At(6400)),
                    },
                    srcs: Srcs {
                        cost: Src::UntilFinished,
                        tok: Src::UntilFinished,
                        ms: Src::LimitsProfile,
                        calls: Src::UntilFinished,
                        reqs: Src::LimitsProfile,
                    },
                },
                Filled {
                    lims: RunLimits {
                        cost_micros: Some(LimitValue::Unlimited),
                        tokens: Some(LimitValue::Unlimited),
                        time_ms: Some(LimitValue::At(3_600_000)),
                        tool_calls: Some(LimitValue::At(1000)),
                        requests: Some(LimitValue::At(800)),
                    },
                    srcs: Srcs {
                        cost: Src::UntilFinished,
                        tok: Src::UntilFinished,
                        ms: Src::Preset(0),
                        calls: Src::Preset(0),
                        reqs: Src::Preset(0),
                    },
                },
            ]
        );
    }

    /// A plan window at 80 % wraps the run and is told of once until a
    /// reading below 80 %.
    #[test]
    fn plan_windows_wrap_and_are_told_of_once() {
        let windows = [
            Window {
                label: "5h".into(),
                used_permille: 850,
            },
            Window {
                label: "7d".into(),
                used_permille: 100,
            },
        ];
        let first = plan_notice(&windows, 200, &[]).unwrap();
        assert_eq!(
            (
                plan_wraps(&[100, 800], 200).unwrap(),
                first.clone(),
                plan_notice(&windows, 200, &first.told).unwrap().now,
            ),
            (
                Some(1),
                Told {
                    now: vec![0],
                    told: vec!["5h".into()],
                },
                vec![],
            )
        );
    }

    /// Limits that cannot hold the first request name the short
    /// dimension; renewal counts what the run holds.
    #[test]
    fn floor_and_renewal() {
        let lims = RunLimits {
            requests: Some(LimitValue::At(1)),
            time_ms: Some(LimitValue::At(60_000)),
            ..RunLimits::default()
        };
        let one = Ask {
            amt: Amt {
                reqs: 1,
                ..Amt::default()
            },
            ms: 10_000,
        };
        let acct = Acct {
            spent: Amt {
                reqs: 5,
                ..Amt::default()
            },
            until: 7,
            ..Acct::default()
        };
        assert_eq!(
            (
                floor(&lims, one, Ask::default()).unwrap(),
                floor(&lims, one, one).unwrap(),
                renew(
                    &lims,
                    Amt {
                        reqs: 4,
                        ..Amt::default()
                    },
                    1000,
                    &acct
                )
                .unwrap(),
            ),
            (
                None,
                Some(Dim::Requests),
                Acct {
                    free: Amt::default(),
                    until: 61_000,
                    ..acct.clone()
                },
            )
        );
    }

    /// `/b` reads presets and pairs, full-width digits and a decimal
    /// comma; the first other word starts the message.
    #[test]
    fn the_prefix_ends_at_the_first_other_word() {
        assert_eq!(
            [
                prefix("/b quick 2h after lunch", &["quick"]).unwrap(),
                prefix("/b cost=1,5 time=２h  hi  there", &["quick"]).unwrap(),
                prefix("/b cost=1 cost=2 x", &[]).unwrap(),
                prefix("/bob hi", &[]).unwrap(),
            ],
            [
                Prefix::Read {
                    presets: vec![0],
                    pairs: vec![],
                    rest: "2h after lunch".into(),
                },
                Prefix::Read {
                    presets: vec![],
                    pairs: vec![(Key::Cost, "1.5".into()), (Key::Time, "2h".into())],
                    rest: "hi  there".into(),
                },
                Prefix::Refused {
                    word: "cost=2".into(),
                },
                Prefix::Read {
                    presets: vec![],
                    pairs: vec![],
                    rest: "/bob hi".into(),
                },
            ]
        );
    }

    /// The fill and preset wire strings Rust sends and the replies it
    /// reads, pinned here and not in LAW `limits_entry_example`: their
    /// replies read the profile table, past the proof kernel's fuel for
    /// unary `Nat`.
    #[test]
    fn the_fill_and_preset_wire_strings_and_replies() {
        assert_eq!(
            [
                "0,T0,1,0,0,0,0,0,0,0,0,0,0,0,",
                "0,F0,1,1,5,0,0,0,0,0,0,0,0,0,0,",
                "2,0,3,1,",
            ]
            .map(|request| crate::call(Entry::Limits, request).unwrap()),
            [
                "2,2,1,14400000,1,4000,1,3200,0,0,2,2,2,",
                "1,5,2,2,2,2,1,0,0,0,0,",
                "0,0,1,900000,1,1000,1,800,",
            ]
        );
    }
}
