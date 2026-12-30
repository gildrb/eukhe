use super::*;

#[test]
fn wav_round_trip_keeps_rate_and_16_bit_samples() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = dir.path().join("clip.wav");
  let audio = Audio {
    sample_rate: 24_000,
    samples: vec![0.0, 0.5, -0.5, 1.0, -1.0, 0.25],
  };
  write_wav(&path, &audio).expect("write");
  let quantized = Audio {
    sample_rate: 24_000,
    samples: vec![
      0.0,
      16_384.0 / 32_768.0,
      -16_384.0 / 32_768.0,
      32_767.0 / 32_768.0,
      -32_767.0 / 32_768.0,
      8_192.0 / 32_768.0,
    ],
  };
  assert_eq!(read_wav(&path).expect("read"), quantized);
}

#[test]
fn stereo_float_wav_mixes_to_mono() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = dir.path().join("stereo.wav");
  let spec = WavSpec {
    channels: 2,
    sample_rate: 8_000,
    bits_per_sample: 32,
    sample_format: SampleFormat::Float,
  };
  let mut writer = WavWriter::create(&path, spec).expect("create");
  for sample in [0.5_f32, 0.25, -1.0, 0.0] {
    writer.write_sample(sample).expect("sample");
  }
  writer.finalize().expect("finalize");
  assert_eq!(
    read_wav(&path).expect("read"),
    Audio {
      sample_rate: 8_000,
      samples: vec![0.375, -0.5],
    }
  );
}

#[test]
fn resample_interpolates_linearly() {
  let audio = Audio {
    sample_rate: 2,
    samples: vec![0.0, 1.0, 0.0, -1.0],
  };
  assert_eq!(
    resample(&audio, 4),
    Audio {
      sample_rate: 4,
      samples: vec![0.0, 0.5, 1.0, 0.5, 0.0, -0.5, -1.0, -1.0],
    }
  );
  assert_eq!(
    resample(&audio, 1),
    Audio {
      sample_rate: 1,
      samples: vec![0.0, 0.0],
    }
  );
}

#[test]
fn resample_same_rate_returns_samples_unchanged() {
  let audio = Audio {
    sample_rate: 16_000,
    samples: vec![0.25, -0.5],
  };
  assert_eq!(resample(&audio, 16_000), audio);
  assert_eq!(
    resample(
      &Audio {
        sample_rate: 0,
        samples: vec![1.0]
      },
      8_000
    )
    .samples,
    vec![1.0]
  );
  assert_eq!(
    resample(
      &Audio {
        sample_rate: 16_000,
        samples: vec![]
      },
      8_000
    )
    .samples,
    Vec::<f32>::new()
  );
}

#[test]
fn wav_output_clamps_rounds_and_casts_nan_to_zero() {
  let dir = tempfile::tempdir().expect("temp dir");
  let path = dir.path().join("edges.wav");
  write_wav(
    &path,
    &Audio {
      sample_rate: 8_000,
      samples: vec![f32::NAN, 1.0, -1.0, 0.5],
    },
  )
  .expect("write");
  assert_eq!(
    read_wav(&path).expect("read").samples,
    vec![
      0.0,
      32767.0 / 32768.0,
      -32767.0 / 32768.0,
      16384.0 / 32768.0
    ]
  );
}
