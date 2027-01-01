use eukhe_ai::env_api_keys::find_env_keys;
use eukhe_types::pi_ai::ProviderEnv;

#[test]
fn reuses_the_international_token_plan_environment_variable() {
  let env = ProviderEnv::from([("QWEN_TOKEN_PLAN_API_KEY".to_owned(), "test".to_owned())]);
  assert_eq!(
    find_env_keys("qwen-token-plan-individual", Some(&env)),
    Some(vec!["QWEN_TOKEN_PLAN_API_KEY".to_owned()])
  );
}
