use super::SessionUi;

/// The anchor clock (Macroscope 2026-09-28: a prompt's age must
/// not be capped -- the old 24-hour cutoff reset REAL old prompts
/// to a zero loader): any past prompt anchors at its own instant,
/// however long ago; only a future timestamp falls back to the
/// re-attach anchor. A placeholder-era timestamp anchors at its
/// own wall time too -- TS `restoreTurnStartFromMessages` trusts
/// the wire's timestamp the same way.
#[test]
fn prompts_anchor_at_their_wall_time_and_future_ones_fall_back() {
  let now_ms = std::time::SystemTime::now()
    .duration_since(std::time::UNIX_EPOCH)
    .map_or_default(|since| since.as_millis() as u64);
  // A prompt two seconds old: the anchor sits ~2s in the past.
  let recent = SessionUi::loader_anchor_instant(now_ms - 2_000).expect("recent prompt");
  let rewound = std::time::Instant::now().duration_since(recent).as_millis();
  assert!(
    (1_500..).contains(&rewound),
    "the anchor rewinds to the prompt: {rewound}ms"
  );
  // A prompt older than the retired 24h cutoff anchors too.
  let old = SessionUi::loader_anchor_instant(now_ms - 90_000_000).expect("25-hour prompt");
  let rewound = std::time::Instant::now().duration_since(old).as_millis();
  assert!(
    (89_000_000..).contains(&rewound),
    "a 25h-old prompt keeps its anchor: {rewound}ms"
  );
  // A future timestamp cannot anchor anything.
  assert!(SessionUi::loader_anchor_instant(now_ms + 10_000).is_none());
  // A placeholder-era timestamp anchors at its own wall time
  // (the elapsed reads the wire's garbage, as in TS).
  let placeholder = SessionUi::loader_anchor_instant(1).expect("placeholder anchors");
  let rewound = std::time::Instant::now()
    .duration_since(placeholder)
    .as_millis();
  assert!(
    rewound > u128::from(now_ms - 10_000),
    "the placeholder anchors at its wall time, not the re-attach instant: {rewound}ms"
  );
}
