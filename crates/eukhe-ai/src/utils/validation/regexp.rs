use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::js_value::{JsError, JsErrorKind};

const FOLDS_TO_ASCII: [char; 2] = ['\u{017F}', '\u{212A}'];

#[derive(Debug)]
pub(crate) struct JsRegExp {
  regex: regress::Regex,
  legacy_ignore_case: bool,
}

impl JsRegExp {
  pub(crate) fn new(pattern: &str, flags: &str) -> Result<Self, JsError> {
    let legacy_ignore_case = flags.contains('i') && !flags.contains('u');
    regress::Regex::with_flags(pattern, flags)
      .map(|regex| Self {
        regex,
        legacy_ignore_case,
      })
      .map_err(|error| {
        JsError::new(
          JsErrorKind::SyntaxError,
          format!("Invalid regular expression: /{pattern}/{flags}: {error}"),
        )
      })
  }

  pub(crate) fn unicode(pattern: &str) -> Result<Self, JsError> {
    Self::new(pattern, "u")
  }

  pub(crate) fn test(&self, text: &str) -> bool {
    if self.legacy_ignore_case && text.contains(FOLDS_TO_ASCII) {
      let guarded = text.replace(FOLDS_TO_ASCII, "\u{00FF}");
      return self.regex.find(&guarded).is_some();
    }
    self.regex.find(text).is_some()
  }

  pub(crate) fn find_range(&self, text: &str) -> Option<std::ops::Range<usize>> {
    self.regex.find(text).map(|found| found.range())
  }
}

#[derive(Debug, Default)]
pub(crate) struct RegExpCache {
  compiled: RefCell<HashMap<String, Rc<JsRegExp>>>,
}

impl RegExpCache {
  pub(crate) fn unicode(&self, pattern: &str) -> Result<Rc<JsRegExp>, JsError> {
    if let Some(regexp) = self.compiled.borrow().get(pattern) {
      return Ok(Rc::clone(regexp));
    }
    let regexp = Rc::new(JsRegExp::unicode(pattern)?);
    self
      .compiled
      .borrow_mut()
      .insert(pattern.to_owned(), Rc::clone(&regexp));
    Ok(regexp)
  }
}
macro_rules! static_regexp {
  ($name:ident, $pattern:expr, $flags:expr) => {
    static $name: std::sync::LazyLock<$crate::utils::validation::regexp::JsRegExp> =
      std::sync::LazyLock::new(|| {
        $crate::utils::validation::regexp::JsRegExp::new($pattern, $flags)
          .unwrap_or_else(|error| panic!("invalid built-in pattern: {}", error.message))
      });
  };
}
pub(crate) use static_regexp;
