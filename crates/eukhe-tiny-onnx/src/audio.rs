use std::borrow::Cow;
use std::path::{Path, PathBuf};

use eukhe_tiny::Audio;
use hound::{SampleFormat, WavReader, WavSpec, WavWriter};

/// A WAV file that could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum AudioFileError {
  /// The file is missing, unreadable, or not a WAV file.
  #[error("{}: {source}", path.display())]
  Read {
    path: PathBuf,
    #[source]
    source: hound::Error,
  },
  /// The WAV's sample encoding is not one this reads.
  #[error("{}: unsupported WAV encoding ({bits}-bit {format})", path.display())]
  Unsupported {
    path: PathBuf,
    bits: u16,
    format: &'static str,
  },
  /// The file could not be written.
  #[error("{}: {source}", path.display())]
  Write {
    path: PathBuf,
    #[source]
    source: hound::Error,
  },
}

/// Reads a WAV file (8/16/24/32-bit integer PCM or 32-bit float) as mono
/// samples: the channels are averaged.
///
/// # Errors
///
/// [`AudioFileError::Read`] when the file is not a readable WAV,
/// [`AudioFileError::Unsupported`] for other sample encodings.
pub fn read_wav(path: &Path) -> Result<Audio, AudioFileError> {
  let read = |source| AudioFileError::Read {
    path: path.to_path_buf(),
    source,
  };
  let reader = WavReader::open(path).map_err(read)?;
  let spec = reader.spec();
  let interleaved: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
    (SampleFormat::Float, 32) => reader
      .into_samples::<f32>()
      .collect::<Result<_, _>>()
      .map_err(read)?,
    (SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
      let scale = int_scale(bits);
      reader
        .into_samples::<i32>()
        .map(|sample| {
          sample.map(|value| {
            #[allow(
              clippy::cast_possible_truncation,
              reason = "a scaled sample lies in -1.0..=1.0"
            )]
            let scaled = (f64::from(value) * scale) as f32;
            scaled
          })
        })
        .collect::<Result<_, _>>()
        .map_err(read)?
    }
    (format, bits) => {
      return Err(AudioFileError::Unsupported {
        path: path.to_path_buf(),
        bits,
        format: match format {
          SampleFormat::Float => "float",
          SampleFormat::Int => "integer",
        },
      });
    }
  };
  let samples = mono(interleaved, spec.channels);
  Ok(Audio {
    sample_rate: spec.sample_rate,
    samples,
  })
}

/// Writes mono samples as a 16-bit PCM WAV file; samples outside
/// `-1.0..=1.0` are clipped.
///
/// # Errors
///
/// [`AudioFileError::Write`] when the file cannot be written.
pub fn write_wav(path: &Path, audio: &Audio) -> Result<(), AudioFileError> {
  let write = |source| AudioFileError::Write {
    path: path.to_path_buf(),
    source,
  };
  let spec = WavSpec {
    channels: 1,
    sample_rate: audio.sample_rate,
    bits_per_sample: 16,
    sample_format: SampleFormat::Int,
  };
  let mut writer = WavWriter::create(path, spec).map_err(write)?;
  for sample in &audio.samples {
    #[allow(
      clippy::cast_possible_truncation,
      reason = "the clamped, rounded sample lies in i16's range"
    )]
    let value = (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16;
    writer.write_sample(value).map_err(write)?;
  }
  writer.finalize().map_err(write)
}

/// The scale of `bits`-bit integer samples to `-1.0..1.0`.
fn int_scale(bits: u16) -> f64 {
  1.0 / f64::from(1_u32 << (bits - 1))
}

/// Interleaved frames of `channels` (0 read as 1) averaged to mono; a
/// trailing partial frame drops.
fn mono(interleaved: Vec<f32>, channels: u16) -> Vec<f32> {
  match channels {
    0 | 1 => interleaved,
    count => {
      let share = 1.0 / f32::from(count);
      interleaved
        .chunks_exact(usize::from(count))
        .map(|frame| frame.iter().sum::<f32>() * share)
        .collect()
    }
  }
}

/// The clip at `rate` samples a second, linearly interpolated.
#[cfg(test)]
pub(crate) fn resample(audio: &Audio, rate: u32) -> Audio {
  Audio {
    sample_rate: rate,
    samples: resampled_samples(audio, rate).into_owned(),
  }
}

pub(crate) fn resampled_samples(audio: &Audio, rate: u32) -> Cow<'_, [f32]> {
  if audio.sample_rate == rate || audio.samples.is_empty() || audio.sample_rate == 0 {
    return Cow::Borrowed(&audio.samples);
  }
  let step = f64::from(audio.sample_rate) / f64::from(rate);
  let input = &audio.samples;
  let len = u128::try_from(input.len()).unwrap_or(u128::MAX);
  let output_len = len * u128::from(rate) / u128::from(audio.sample_rate);
  let last = input.len() - 1;
  #[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "sample positions stay far below 2^52 and are non-negative"
  )]
  let samples = (0..output_len)
    .map(|index| {
      let position = index as f64 * step;
      let left = (position.floor() as usize).min(last);
      let right = (left + 1).min(last);
      let fraction = (position - left as f64) as f32;
      input[left] + (input[right] - input[left]) * fraction
    })
    .collect();
  Cow::Owned(samples)
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
