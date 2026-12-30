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
