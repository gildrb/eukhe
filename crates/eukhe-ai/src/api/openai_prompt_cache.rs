pub const OPENAI_PROMPT_CACHE_KEY_MAX_LENGTH: usize = 64;

#[must_use]
pub fn clamp_openai_prompt_cache_key(key: Option<&str>) -> Option<String> {
  key.map(|key| {
    key
      .chars()
      .take(OPENAI_PROMPT_CACHE_KEY_MAX_LENGTH)
      .collect()
  })
}
