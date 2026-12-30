use crate::execution::kernel::bootstrap::KernelPythonSkill;
use crate::resources::settings::TrustLevel;
use crate::resources::skills::{Skill, SkillKind, SourceScope};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPythonSkills {
  pub admitted: Vec<KernelPythonSkill>,
  pub withheld: Vec<String>,
}

#[must_use]
pub fn kernel_python_skills(skills: &[Skill], trust: TrustLevel) -> KernelPythonSkills {
  let mut kernel = KernelPythonSkills {
    admitted: Vec::new(),
    withheld: Vec::new(),
  };
  for skill in skills {
    let (SkillKind::Python, Some(python)) = (skill.kind, &skill.python) else {
      continue;
    };
    match (skill.source_info.scope, trust) {
      (SourceScope::Project, TrustLevel::Untrusted) => {
        kernel.withheld.push(skill.name.clone());
      }
      (SourceScope::Project, TrustLevel::Trusted)
      | (SourceScope::User | SourceScope::Temporary, _) => {
        kernel.admitted.push(KernelPythonSkill {
          name: skill.name.clone(),
          import_name: python.import_name.clone(),
          package_path: python.package_path.clone(),
          pyproject_path: python.pyproject_path.clone(),
        });
      }
    }
  }
  kernel
}

#[cfg(test)]
#[path = "python_skills_tests.rs"]
mod tests;
