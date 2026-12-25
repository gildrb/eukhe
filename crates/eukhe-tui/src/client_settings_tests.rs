use super::*;

fn kept(role: ModelRole, selector: &str, setting: &str, file: &str) -> AllRolesOverride {
  AllRolesOverride {
    role,
    selector: selector.to_owned(),
    setting: setting.to_owned(),
    file: file.to_owned(),
  }
}

/// The `/model --all` note: the model alone when every LLM role runs
/// on it; else one more line naming what the project keeps and the
/// edit of each file that clears it.
#[test]
fn the_all_roles_note_names_only_what_still_overrides() {
  assert_eq!(
    [
      all_roles_note("anthropic/claude-fable-5", &[]),
      all_roles_note(
        "anthropic/claude-fable-5",
        &[
          kept(
            ModelRole::Memory,
            "a/m",
            "memory.model",
            "/p/.eukhe/config.cfg"
          ),
          kept(
            ModelRole::Auxiliary,
            "a/m",
            "auxiliaryModel",
            "/p/.eukhe/settings.json"
          ),
          kept(
            ModelRole::Titles,
            "zai/glm-5.3-flash",
            "modelRoles.tiny",
            "/p/.eukhe/config.cfg"
          ),
        ],
      ),
    ],
    [
      "All roles: anthropic/claude-fable-5".to_owned(),
      "All roles: anthropic/claude-fable-5\n\
                 Still set by the project: Memory compactor (a/m), Compaction and summaries (a/m), \
                 Titles (zai/glm-5.3-flash); remove memory.model, modelRoles.tiny from \
                 /p/.eukhe/config.cfg; remove auxiliaryModel from /p/.eukhe/settings.json to use \
                 anthropic/claude-fable-5 there too"
        .to_owned(),
    ]
  );
}
