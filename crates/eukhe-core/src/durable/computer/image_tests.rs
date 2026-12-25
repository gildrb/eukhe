use eukhe_types::pi_ai::{
  Api, ModelCost, ModelImageInputLimits, ModelImageResizeOptions, ModelInputLimits, ProviderId,
};

use super::*;

fn model(api: &str, id: &str, vision: bool, resize: Option<ModelImageResizeOptions>) -> Model {
  Model {
    id: id.into(),
    name: id.into(),
    api: Api::parse(api),
    provider: ProviderId::parse("p"),
    base_url: String::new(),
    input: if vision {
      vec![Modality::Text, Modality::Image]
    } else {
      vec![Modality::Text]
    },
    input_limits: resize.map(|resize| ModelInputLimits {
      max_request_bytes: None,
      images: Some(ModelImageInputLimits {
        resize: Some(resize),
        max_per_message: None,
        max_per_request: None,
      }),
    }),
    cost: ModelCost::default(),
    headers: None,
    model_type: None,
    reasoning: false,
    thinking_level_map: None,
    prompt_cache: None,
    context_window: 100_000,
    max_tokens: 4_096,
    sampling_params: None,
    sampling_params_by_thinking_level: None,
    compat: None,
    featured: None,
  }
}

fn sees(width: u32, height: u32, max_base64: Option<u64>) -> Vision {
  Vision::Sees {
    caps: ImageCaps {
      max_width: nonzero(width.into()),
      max_height: nonzero(height.into()),
    },
    max_base64,
  }
}

/// A Claude screenshot fits the area Claude keeps unscaled (1,568
/// tokens of 28px patches); an unknown vision model gets the read
/// ceiling; the model's own resize limits lower either; a model
/// without vision, or blocked images, gets none.
#[test]
fn the_screenshot_fits_what_the_provider_keeps() {
  let claude = model("anthropic-messages", "claude-sonnet-4-5", true, None);
  let unknown = model("custom", "", true, None);
  let small = model(
    "custom",
    "",
    true,
    Some(ModelImageResizeOptions {
      max_width: Some(1000),
      max_height: Some(700),
      max_bytes: Some(400_000),
      jpeg_quality: None,
    }),
  );
  let text = model("anthropic-messages", "claude-sonnet-4-5", false, None);
  assert_eq!(
    [
      vision(Some(&claude), Images::Allowed),
      vision(Some(&unknown), Images::Allowed),
      vision(Some(&small), Images::Allowed),
      vision(Some(&text), Images::Allowed),
      vision(None, Images::Allowed),
      vision(Some(&claude), Images::Blocked),
    ],
    [
      sees(1402, 876, None),
      sees(1568, 1568, None),
      sees(1000, 700, Some(400_000)),
      Vision::Blind(Blind::TextOnly),
      Vision::Blind(Blind::TextOnly),
      Vision::Blind(Blind::Blocked),
    ]
  );
}

#[test]
fn base64_length_rounds_up_to_whole_groups() {
  assert_eq!(
    [base64_len(0), base64_len(1), base64_len(3), base64_len(4)],
    [0, 4, 4, 8]
  );
}
