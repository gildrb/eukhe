use eukhe_types::pi_ai::ProviderEnv;

#[must_use]
pub fn get_provider_env_value(name: &str, env: Option<&ProviderEnv>) -> Option<String> {
  env
    .and_then(|env| env.get(name))
    .filter(|value| !value.is_empty())
    .cloned()
    .or_else(|| {
      std::env::var_os(name)
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
    })
}
