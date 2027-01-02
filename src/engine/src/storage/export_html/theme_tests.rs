use super::*;

fn palette(raw: &str) -> Palette {
  Palette::parse(raw, crate::resources::theme_rules::THEME_RULES).expect("a valid theme")
}

#[test]
fn exported_css_preserves_each_palette_color() {
  let palette = palette(include_str!(
    "../../../../protocol/theme/tests/fixtures/dusk-apple-theme.json"
  ));
  let theme = export_theme(&palette);
  let mut colors = std::collections::BTreeMap::new();
  for declaration in theme.theme_vars.split_terminator(';') {
    let (name, value) = declaration.trim().split_once(':').expect("CSS declaration");
    let name = name.strip_prefix("--").expect("custom property");
    assert_eq!(colors.insert(name, value.trim()), None);
  }
  for token in Token::ALL {
    assert_eq!(colors[token.name()], palette.rgb(token).to_string());
  }
  assert_eq!(colors.len(), Token::ALL.len());
}

/// Without an `export` section the backgrounds derive from the
/// user-message surface: a dark one at 0.7/0.85, the info row shifted
/// +20/+15/+0; a light one at 0.96, the info row +10/+5/-20; the
/// terminal default on that surface is the theme's background.
#[test]
fn backgrounds_derive_from_the_user_message_surface() {
  let dusk = palette(include_str!(
    "../../../../protocol/theme/tests/fixtures/dusk-apple-theme.json"
  ));
  let with_surface = |surface: &str| {
    let mut value: serde_json::Value = serde_json::from_str(include_str!(
      "../../../../protocol/theme/tests/fixtures/dusk-apple-theme.json"
    ))
    .expect("json");
    value["colors"]["userMessageBg"] = serde_json::Value::from(surface);
    value["colors"]["background"] = serde_json::Value::from(surface);
    let theme = export_theme(&palette(&value.to_string()));
    (theme.body_bg, theme.container_bg, theme.info_bg)
  };
  let dusk = export_theme(&dusk);
  assert_eq!(
    [
      with_surface("#343541"),
      with_surface("#eeeeee"),
      (dusk.body_bg, dusk.container_bg, dusk.info_bg),
    ],
    [
      (
        Rgb::new(36, 37, 46),
        Rgb::new(44, 45, 55),
        Rgb::new(72, 68, 65)
      ),
      (
        Rgb::new(228, 228, 228),
        Rgb::new(238, 238, 238),
        Rgb::new(248, 243, 218)
      ),
      // dusk-apple's surface is the terminal default: the default
      // theme's background, #1e1711.
      (
        Rgb::new(21, 16, 12),
        Rgb::new(26, 20, 14),
        Rgb::new(50, 38, 17)
      ),
    ]
  );
}
