use std::borrow::Cow;
use std::collections::HashMap;

use eukhe_types::ai::Model;
use unicode_segmentation::UnicodeSegmentation;

use crate::render::glyphs::ELLIPSIS;
use crate::render::width::{grapheme_width, str_width, truncate_middle, truncate_to_width};

pub(crate) fn row_labels(models: &[Model]) -> Vec<String> {
  let mut counts: HashMap<(&str, &str), usize> = HashMap::new();
  for model in models {
    *counts
      .entry((model.provider.as_str(), model.name.as_ref()))
      .or_default() += 1;
  }
  models
    .iter()
    .map(|model| {
      let shared = counts
        .get(&(model.provider.as_str(), model.name.as_ref()))
        .is_some_and(|count| *count > 1);
      if shared && model.name != model.id {
        format!("{} ({})", model.name, model.id)
      } else {
        model.name.to_string()
      }
    })
    .collect()
}

pub(crate) fn shared_prefixes(labels: &[&str]) -> Vec<usize> {
  if labels
    .iter()
    .all(|label| label.is_ascii() && !label.contains('\r'))
  {
    return prefix_lengths::<u8>(labels);
  }
  let clusters: Vec<Vec<_>> = labels
    .iter()
    .map(|label| label.graphemes(true).collect())
    .collect();
  prefix_lengths(&clusters)
}

fn prefix_lengths<T: Eq>(labels: &[impl AsRef<[T]>]) -> Vec<usize> {
  let mut shared = vec![0; labels.len()];
  for (i, label) in labels.iter().enumerate() {
    let label = label.as_ref();
    for (j, other) in labels[..i].iter().enumerate() {
      let other = other.as_ref();
      if label != other {
        let length = label.iter().zip(other).take_while(|(a, b)| a == b).count();
        shared[i] = shared[i].max(length);
        shared[j] = shared[j].max(length);
      }
    }
  }
  shared
}

pub(crate) fn cut_label(label: &str, shared: usize, width: usize) -> Cow<'_, str> {
  if str_width(label) <= width {
    return Cow::Borrowed(label);
  }
  let middle = truncate_middle(label, width, ELLIPSIS);
  let graphemes: Vec<&str> = label.graphemes(true).collect();
  let ellipsis_width = str_width(ELLIPSIS);
  if shared == 0 || shared >= graphemes.len() || width < 2 * ellipsis_width + 1 {
    return Cow::Owned(middle);
  }
  let cut: Vec<&str> = middle.graphemes(true).collect();
  let head = cut
    .iter()
    .zip(&graphemes)
    .take_while(|(a, b)| a == b)
    .count();
  let tail = cut
    .iter()
    .rev()
    .zip(graphemes.iter().rev())
    .take_while(|(a, b)| a == b)
    .count();
  if head > shared || graphemes.len() - tail <= shared {
    return Cow::Owned(middle);
  }
  let rest = graphemes[shared..].concat();
  let room = width - ellipsis_width;
  let rest_width = str_width(&rest);
  if rest_width > room {
    return Cow::Owned(format!(
      "{ELLIPSIS}{}",
      truncate_to_width(&rest, room, ELLIPSIS)
    ));
  }
  let mut lead = String::new();
  let mut used = 0;
  for grapheme in &graphemes[..shared] {
    let grapheme_columns = grapheme_width(grapheme);
    if used + grapheme_columns > room - rest_width {
      break;
    }
    lead.push_str(grapheme);
    used += grapheme_columns;
  }
  Cow::Owned(format!("{lead}{ELLIPSIS}{rest}"))
}

#[cfg(test)]
mod tests;
