use std::path::Path;

use eukhe_types::pi_ai::{
  Api, ModelCost, ModelImageInputLimits, ModelImageResizeOptions, ModelInputLimits, ProviderId,
};

use super::*;

fn model(input: Vec<Modality>, resize: Option<ModelImageResizeOptions>) -> Model {
  Model {
    id: "m".into(),
    name: "m".into(),
    api: Api::parse("faux"),
    provider: ProviderId::parse("p"),
    base_url: String::new(),
    input,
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

/// `read` attaches a PNG or JPEG to a vision model within 1568 pixels a
/// side and 500 KB, lowered by the model's own resize limits; anything
/// else names `attach_image`, and a model without vision gets none.
#[test]
fn read_attaches_images_within_the_read_and_model_limits() {
  fn image(width: u32, height: u32, bytes: &[u8]) -> ReadImage<'_> {
    ReadImage {
      absolute: Some(Path::new("/w/shot.png")),
      mime_type: "image/png",
      width,
      height,
      bytes,
    }
  }
  let bytes = vec![0; 300 * 1024];
  let bytes = bytes.as_slice();
  let vision = model(vec![Modality::Text, Modality::Image], None);
  let small = model(
    vec![Modality::Text, Modality::Image],
    Some(ModelImageResizeOptions {
      max_width: Some(1000),
      max_height: Some(2000),
      // The base64 length of 200 KB.
      max_bytes: Some(273_068),
      jpeg_quality: Some(80),
    }),
  );
  let text_only = model(vec![Modality::Text], None);
  let over = |limits: &str| {
    Some(format!(
                "Not attached: over the read limit of {limits}. `print(await attach_image.run(\"/w/shot.png\"))` in `python` resizes it into context."
            ))
  };
  assert_eq!(
    [
      image_refusal(&image(1568, 980, bytes), Some(&vision)),
      image_refusal(&image(1569, 980, bytes), Some(&vision)),
      image_refusal(&image(1000, 980, &bytes[..200 * 1024]), Some(&small)),
      image_refusal(&image(1001, 980, &bytes[..200 * 1024]), Some(&small)),
      image_refusal(&image(1000, 980, bytes), Some(&small)),
      image_refusal(&image(10, 10, &bytes[..10]), Some(&text_only)),
      image_refusal(&image(10, 10, &bytes[..10]), None),
    ],
    [
      None,
      over("1568x1568 pixels and 500 KB"),
      None,
      over("1000x1568 pixels and 200 KB"),
      over("1000x1568 pixels and 200 KB"),
      Some("Not attached: this model cannot see images.".to_owned()),
      Some("Not attached: this model cannot see images.".to_owned()),
    ]
  );
}
