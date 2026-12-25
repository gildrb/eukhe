use crate::kernel::bootstrap::KernelPythonSkill;
use crate::settings::TrustLevel;
use crate::skills::{Skill, SkillKind, SourceScope};

/// The session's Python skills split for the kernel: the ones it installs
/// and pre-imports at bootstrap, and the names of the project skills an
/// untrusted project kept out (their `SKILL.md` text still reaches the
/// prompt).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KernelPythonSkills {
  pub admitted: Vec<KernelPythonSkill>,
  pub withheld: Vec<String>,
}

/// Kernel-side Python skill modules: a project-scope skill (auto-discovered
/// from `<cwd>/.eukhe/skills` or an ancestor `.agents/skills`, a project
/// `skills` entry, or a project package) runs its build backend on install
/// and its module on import, so it is admitted only for a trusted project.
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
