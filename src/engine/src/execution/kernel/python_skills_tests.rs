use std::path::PathBuf;

use super::{kernel_python_skills, KernelPythonSkills};
use crate::execution::kernel::bootstrap::KernelPythonSkill;
use crate::resources::settings::TrustLevel;
use crate::resources::skills::{
  Skill, SkillKind, SkillPythonMetadata, SourceInfo, SourceOrigin, SourceScope,
};

fn python_skill(name: &str, scope: SourceScope) -> Skill {
  let dir = PathBuf::from(format!("/skills/{name}"));
  Skill {
    name: name.to_string(),
    description: "d".to_string(),
    file_path: dir.join("SKILL.md"),
    base_dir: dir.clone(),
    source_info: SourceInfo {
      path: dir.join("SKILL.md").display().to_string(),
      source: "auto".to_string(),
      scope,
      origin: SourceOrigin::TopLevel,
      base_dir: None,
    },
    disable_model_invocation: false,
    kind: SkillKind::Python,
    python: Some(SkillPythonMetadata {
      import_name: name.replace('-', "_"),
      package_path: dir.clone(),
      pyproject_path: dir.join("pyproject.toml"),
    }),
  }
}

fn kernel_skill(name: &str) -> KernelPythonSkill {
  let dir = PathBuf::from(format!("/skills/{name}"));
  KernelPythonSkill {
    name: name.to_string(),
    import_name: name.replace('-', "_"),
    package_path: dir.clone(),
    pyproject_path: dir.join("pyproject.toml"),
  }
}

/// An untrusted project's Python skill (auto-discovered from
/// `<cwd>/.eukhe/skills`) never reaches the kernel's install/import;
/// user and explicitly passed skills still do.
#[test]
fn untrusted_project_python_skills_stay_out_of_the_kernel() {
  let skills = [
    python_skill("user-tool", SourceScope::User),
    python_skill("repo-tool", SourceScope::Project),
    python_skill("flag-tool", SourceScope::Temporary),
  ];
  assert_eq!(
    kernel_python_skills(&skills, TrustLevel::Untrusted),
    KernelPythonSkills {
      admitted: vec![kernel_skill("user-tool"), kernel_skill("flag-tool")],
      withheld: vec!["repo-tool".to_string()],
    }
  );
  assert_eq!(
    kernel_python_skills(&skills, TrustLevel::Trusted),
    KernelPythonSkills {
      admitted: vec![
        kernel_skill("user-tool"),
        kernel_skill("repo-tool"),
        kernel_skill("flag-tool"),
      ],
      withheld: Vec::new(),
    }
  );
}
