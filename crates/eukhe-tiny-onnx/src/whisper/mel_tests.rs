use super::*;

/// Values of `librosa.filters.mel(sr=16000, n_fft=400, n_mels=80)`
/// (Whisper's `mel_filters.npz`): bands 0 and 1 at bins 0..4.
#[test]
fn filterbank_matches_librosa() {
  let filters = mel_filters();
  assert_eq!(filters.len(), MEL_BANDS);
  let low: Vec<f32> = filters[..2]
    .iter()
    .flat_map(|band| band[..4].iter().copied())
    .collect();
  let expected = [
    0.0_f32,
    0.024_862_594,
    0.0,
    0.0,
    0.0,
    0.001_990_822,
    0.022_871_772,
    0.0,
  ];
  assert!(
    low
      .iter()
      .zip(expected)
      .all(|(actual, expected)| (actual - expected).abs() < 1e-7),
    "{low:?}"
  );
  // The wide bands integrate to about 1 (slaney area normalization).
  for band in &filters[60..] {
    let area: f64 = band.iter().map(|w| f64::from(*w) * BIN_HERTZ).sum();
    assert!((area - 1.0).abs() < 0.02, "{area}");
  }
}

#[test]
fn silence_features_are_flat() {
  let features = log_mel(&[], &mel_filters());
  assert_eq!(features, vec![-1.5_f32; MEL_BANDS * FRAMES]);
}
