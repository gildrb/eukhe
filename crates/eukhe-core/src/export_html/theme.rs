use eukhe_theme::{ExportSurface, Palette, Rgb, Token};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExportTheme {
  pub(crate) theme_vars: String,
  pub(crate) body_bg: Rgb,
  pub(crate) container_bg: Rgb,
  pub(crate) info_bg: Rgb,
}

fn derived_backgrounds(base: Rgb) -> [Rgb; 3] {
  let shifted = |r: u8, g: u8, b: u8| {
    Rgb::new(
      base.r.saturating_add(r),
      base.g.saturating_add(g),
      base.b.saturating_sub(b),
    )
  };
  if eukhe_bend::rules::color::light(base.channels()) {
    [base.scaled(0.96), base, shifted(10, 5, 20)]
  } else {
    [base.scaled(0.7), base.scaled(0.85), shifted(20, 15, 0)]
  }
}

pub(crate) fn export_theme(palette: &Palette) -> ExportTheme {
  let theme_vars = Token::ALL
    .iter()
    .map(|token| format!("--{}: {};", token.name(), palette.rgb(*token)))
    .collect::<Vec<_>>()
    .join("\n      ");
  let [page, card, info] = derived_backgrounds(palette.rgb(Token::UserMessageBg));
  let surface =
    |surface: ExportSurface, derived: Rgb| palette.export_surface(surface).unwrap_or(derived);
  ExportTheme {
    theme_vars,
    body_bg: surface(ExportSurface::Page, page),
    container_bg: surface(ExportSurface::Card, card),
    info_bg: surface(ExportSurface::Info, info),
  }
}

#[cfg(test)]
#[path = "theme_tests.rs"]
mod tests;
