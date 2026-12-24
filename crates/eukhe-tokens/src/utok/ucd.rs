pub(crate) use unicode_general_category::GeneralCategory;
use unicode_general_category::get_general_category;
use unicode_normalization::{IsNormalized, UnicodeNormalization, is_nfc_quick};
pub(crate) use unicode_script::Script;
use unicode_script::UnicodeScript;

#[cfg(test)]
pub(crate) const UCD_VERSION: [(u64, u64, u64); 2] = [
  unicode_general_category::UNICODE_VERSION,
  unicode_script::UNICODE_VERSION,
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GeneralCategoryGroup {
  Letter,
  Mark,
  Number,
  Punctuation,
  Symbol,
  Separator,
  Other,
}

pub(crate) trait CategoryGroup {
  fn group(self) -> GeneralCategoryGroup;
}

impl CategoryGroup for GeneralCategory {
  fn group(self) -> GeneralCategoryGroup {
    match self {
      Self::UppercaseLetter
      | Self::LowercaseLetter
      | Self::TitlecaseLetter
      | Self::ModifierLetter
      | Self::OtherLetter => GeneralCategoryGroup::Letter,
      Self::NonspacingMark | Self::SpacingMark | Self::EnclosingMark => GeneralCategoryGroup::Mark,
      Self::DecimalNumber | Self::LetterNumber | Self::OtherNumber => GeneralCategoryGroup::Number,
      Self::ConnectorPunctuation
      | Self::DashPunctuation
      | Self::OpenPunctuation
      | Self::ClosePunctuation
      | Self::InitialPunctuation
      | Self::FinalPunctuation
      | Self::OtherPunctuation => GeneralCategoryGroup::Punctuation,
      Self::MathSymbol | Self::CurrencySymbol | Self::ModifierSymbol | Self::OtherSymbol => {
        GeneralCategoryGroup::Symbol
      }
      Self::SpaceSeparator | Self::LineSeparator | Self::ParagraphSeparator => {
        GeneralCategoryGroup::Separator
      }
      _ => GeneralCategoryGroup::Other,
    }
  }
}

pub(crate) trait Ucd {
  fn general_category(self) -> GeneralCategory;
  fn general_category_group(self) -> GeneralCategoryGroup;
  fn script(self) -> Script;
}

impl Ucd for char {
  #[inline]
  fn general_category(self) -> GeneralCategory {
    get_general_category(self)
  }

  #[inline]
  fn general_category_group(self) -> GeneralCategoryGroup {
    get_general_category(self).group()
  }

  #[inline]
  fn script(self) -> Script {
    UnicodeScript::script(&self)
  }
}

#[inline]
pub(crate) fn canonical_combining_class(cp: u32) -> u8 {
  char::from_u32(cp).map_or(0, unicode_normalization::char::canonical_combining_class)
}

pub(crate) fn is_nfc(text: &str) -> bool {
  unicode_normalization::is_nfc(text)
}

pub(crate) fn is_nfc_codepoints(cps: impl Iterator<Item = u32>) -> bool {
  is_nfc_quick(cps.map(|cp| char::from_u32(cp).unwrap_or(char::REPLACEMENT_CHARACTER)))
    == IsNormalized::Yes
}

pub(crate) trait ToUnicodeNormalized {
  fn to_nfc(&self) -> String;
}

impl ToUnicodeNormalized for str {
  fn to_nfc(&self) -> String {
    self.nfc().collect()
  }
}

pub(crate) trait IntoUnicodeNormalized {
  fn into_nfc(self) -> String;
}

impl IntoUnicodeNormalized for String {
  fn into_nfc(self) -> String {
    self.nfc().collect()
  }
}
