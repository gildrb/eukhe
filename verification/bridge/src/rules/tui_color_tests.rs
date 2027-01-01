use eukhe_theme::Token;

use super::{band, ramp, roles, NAT_MAX};

/// Each question reaches the compiled core: a ramp, a band at the
/// wire's largest window (no product past the runtime's Nat), the
/// roles.
#[test]
fn the_codec_carries_each_question_through_the_core() {
  assert_eq!(
    ramp([135, 95, 135], [139, 0, 139], 3),
    [[136, 63, 136], [137, 31, 137], [139, 0, 139]]
  );
  assert_eq!(band(64_000, 128_000), 1);
  assert_eq!(band(NAT_MAX / 10 * 9, NAT_MAX), 2);
  // t * 10 is past the runtime's 2^48 - 1: the entry never forms it.
  assert_eq!(band(28_147_497_671_066, 28_147_497_671_066), 3);
  assert_eq!(band(u64::MAX, u64::MAX), 3);
  let rgb = [
    Token::EffortLow,
    Token::EffortHigh,
    Token::LiftLight,
    Token::LiftDark,
    Token::Background,
  ];
  // The TUI splits this reply into fixed-size foreground, background and RGB arrays.
  let slots = Token::ALL
    .into_iter()
    .filter(|token| *token != Token::Foreground && !rgb.contains(token))
    .chain(rgb);
  assert!(roles().into_iter().map(|i| Token::ALL[i]).eq(slots));
}
