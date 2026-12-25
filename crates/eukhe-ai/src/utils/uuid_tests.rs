use super::*;

/// A lowercase `UUIDv7`: 8-4-4-4-12 hex digits, version 7, variant 8-b.
fn is_uuid_v7(id: &str) -> bool {
  let chars: Vec<char> = id.chars().collect();
  chars.len() == 36
    && chars.iter().enumerate().all(|(at, c)| match at {
      8 | 13 | 18 | 23 => *c == '-',
      14 => *c == '7',
      19 => matches!(c, '8' | '9' | 'a' | 'b'),
      _ => matches!(c, '0'..='9' | 'a'..='f'),
    })
}

const TIMESTAMP: f64 = 1_250_999_896_491.0; // 0x0123456789ab

fn parse_timestamp(uuid: &str) -> u64 {
  u64::from_str_radix(&uuid.replace('-', "")[..12], 16).unwrap()
}

fn os_random(bytes: &mut [u8; 16]) -> Result<(), UuidError> {
  getrandom::fill(bytes).map_err(|error| UuidError::Random(error.to_string()))
}

#[test]
fn generates_ordered_uuidv7s_while_preserving_follower_timestamps() {
  let mut generator = UuidV7Generator::default();
  let first = generator.generate(None, TIMESTAMP, &mut os_random).unwrap();
  let second = generator.generate(None, TIMESTAMP, &mut os_random).unwrap();
  let after_rollback = generator
    .generate(None, TIMESTAMP - 1.0, &mut os_random)
    .unwrap();
  let after_advance = generator
    .generate(None, TIMESTAMP + 1.0, &mut os_random)
    .unwrap();
  let ordinary = vec![first, second, after_rollback, after_advance];
  let follower_timestamp = TIMESTAMP - 1_000.0;
  let followers = vec![
    generator
      .generate(Some(follower_timestamp), TIMESTAMP + 1.0, &mut os_random)
      .unwrap(),
    generator
      .generate(Some(follower_timestamp), TIMESTAMP + 1.0, &mut os_random)
      .unwrap(),
  ];

  for id in ordinary.iter().chain(&followers) {
    assert!(is_uuid_v7(id), "{id}");
  }
  let mut sorted = ordinary.clone();
  sorted.sort();
  assert_eq!(ordinary, sorted);
  assert_eq!(
    ordinary
      .iter()
      .collect::<std::collections::HashSet<_>>()
      .len(),
    ordinary.len()
  );
  let base = 0x0123_4567_89ab;
  assert_eq!(
    ordinary
      .iter()
      .map(|id| parse_timestamp(id))
      .collect::<Vec<_>>(),
    [base, base, base, base + 1]
  );
  assert_eq!(
    followers
      .iter()
      .map(|id| parse_timestamp(id))
      .collect::<Vec<_>>(),
    [base - 1_000, base - 1_000]
  );
  assert_ne!(followers[0], followers[1]);
}

#[test]
fn uses_fresh_randomness_for_every_uuid_tail() {
  let mut generator = UuidV7Generator::default();
  let mut random_byte = 0u8;
  let mut fill = |bytes: &mut [u8; 16]| {
    random_byte += 1;
    bytes.fill(random_byte);
    Ok(())
  };
  let first = generator.generate(Some(TIMESTAMP), 0.0, &mut fill).unwrap();
  let second = generator.generate(Some(TIMESTAMP), 0.0, &mut fill).unwrap();
  assert_eq!(
    [&first[first.len() - 8..], &second[second.len() - 8..]],
    ["01010101", "02020202"]
  );
}

#[test]
fn accepts_timestamp_boundaries() {
  for timestamp in [0.0, 2f64.powi(48) - 1.0] {
    let id = uuidv7(Some(timestamp)).unwrap();
    #[allow(clippy::cast_precision_loss)]
    let parsed = parse_timestamp(&id) as f64;
    assert!((parsed - timestamp).abs() < f64::EPSILON);
  }
}

#[test]
fn rejects_invalid_timestamps() {
  for timestamp in [-1.0, 2f64.powi(48), 1.5, f64::NAN, f64::INFINITY] {
    assert!(uuidv7(Some(timestamp)).is_err(), "{timestamp}");
  }
}
