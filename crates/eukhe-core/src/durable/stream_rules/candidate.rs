//! Generated JSON and saved Markdown share the same compiled triggers and scope gates.

use std::path::Path;

use anyhow::{ensure, Context, Result};
use eukhe_bend::rules::glob::{self, GlobOptions};
use eukhe_bend::{expect_core, Entry};
use fancy_regex::Regex;
use serde::Deserialize;
use serde_json::Value;

use super::outputs::Output;
use crate::skills::frontmatter::parse_frontmatter;

#[derive(Clone, Debug)]
pub(super) struct Rule {
    pub(super) name: String,
    pub(super) repeat_gap: usize,
    description: String,
    /// Each condition's source pattern beside its compiled regex: the injection
    /// names the trigger that fired, so a pattern is part of what a match reports.
    conditions: Vec<(String, Regex)>,
    ast_conditions: Vec<String>,
    pub(super) question: Option<String>,
    scopes: Vec<Scope>,
    globs: Vec<String>,
    pub(super) body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Scope {
    Text,
    Thinking,
    Tool {
        name: Option<String>,
        glob: Option<String>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Generated,
    Markdown,
}

impl Rule {
    pub(super) fn parse(text: &str) -> Result<Self> {
        // Prefer a fenced answer over braces in the surrounding prose. Deserialize
        // one value so braces and escaped quotes inside strings stay opaque.
        let text = text.trim();
        let answer = if text.starts_with('{') {
            text
        } else {
            text.split("```")
                .skip(1)
                .step_by(2)
                .find(|block| block.contains('{'))
                .unwrap_or(text)
        };
        let start = answer
            .find('{')
            .context("Missing generated rule JSON object")?;
        let fields = Value::deserialize(&mut serde_json::Deserializer::from_str(&answer[start..]))
            .map_err(|error| anyhow::anyhow!("Invalid generated rule JSON: {error}"))?;
        let body = string(&fields["body"]).context("Rule must include a non-empty body")?;
        let body = body.replace("\r\n", "\n").replace('\r', "\n");
        Self::build(&fields, body, Source::Generated)
    }

    pub(super) fn from_markdown(text: &str) -> Result<Self> {
        let (fields, body) = parse_frontmatter(text)?;
        ensure!(fields["enabled"] != false, "Rule is disabled");
        ensure!(!body.is_empty(), "Rule must include a non-empty body");
        let mut rule = Self::build(&fields, body, Source::Markdown)?;
        if let Some(gap) = fields.get("repeatGap") {
            rule.repeat_gap = usize::deserialize(gap)
                .context("repeatGap must be a non-negative message count")?;
        }
        Ok(rule)
    }

    fn build(fields: &Value, body: String, source: Source) -> Result<Self> {
        let raw = string(&fields["name"]).context("Rule must include a non-empty name")?;
        let name = sanitize_name(raw);
        ensure!(!name.is_empty(), "Rule name must contain a letter or digit");
        let description = string(&fields["description"]).or_else(|| string(&fields["desc"]));
        let mut scopes = Vec::new();
        for token in strings(&fields["scope"]).flat_map(scope_tokens) {
            let scope = Scope::parse(token)?;
            if !scopes.contains(&scope) {
                scopes.push(scope);
            }
        }
        if source == Source::Generated {
            ensure!(
                description.is_some(),
                "Rule must include a non-empty description"
            );
            ensure!(!scopes.is_empty(), "Rule must include at least one scope");
        } else if scopes.is_empty() {
            ensure!(fields["scope"].is_null(), "Rule has no reachable scope");
            scopes.extend([
                Scope::Text,
                Scope::Tool {
                    name: None,
                    glob: None,
                },
            ]);
        }
        let mut conditions = Vec::new();
        let mut patterns = strings(&fields["condition"]).peekable();
        if patterns.peek().is_none() {
            patterns = strings(&fields["cond"]).peekable();
        }
        for pattern in patterns {
            let regex = compile(pattern)?;
            if !conditions
                .iter()
                .any(|(_, other): &(String, Regex)| other.as_str() == regex.as_str())
            {
                conditions.push((pattern.to_owned(), regex));
            }
        }
        let ast_conditions = unique_strings(&fields["astCondition"]);
        let question = string(&fields["question"]).map(str::to_owned);
        ensure!(
            !conditions.is_empty() || !ast_conditions.is_empty() || question.is_some(),
            "Rule must include a `condition`, `astCondition`, or `question`"
        );
        let globs = unique_strings(&fields["globs"]);
        for pattern in &globs {
            glob::check(pattern)??;
        }
        Ok(Self {
            description: description.unwrap_or(&name).to_owned(),
            name,
            repeat_gap: 0,
            conditions,
            ast_conditions,
            question,
            scopes,
            globs,
            body,
        })
    }

    pub(super) fn markdown(&self) -> String {
        let mut out = String::from("---\nname: ");
        // Names that could be YAML scalars (including numbers) need quoting.
        if self.name.starts_with(|c: char| c.is_ascii_digit())
            || matches!(self.name.as_str(), "true" | "false" | "null")
        {
            out.push('"');
            out.push_str(&self.name);
            out.push('"');
        } else {
            out.push_str(&self.name);
        }
        out.push('\n');
        if self.repeat_gap > 0 {
            out.push_str("repeatGap: ");
            out.push_str(&self.repeat_gap.to_string());
            out.push('\n');
        }
        field(&mut out, "description", std::iter::once(&self.description));
        field(
            &mut out,
            "condition",
            self.conditions.iter().map(|(pattern, _)| pattern),
        );
        field(&mut out, "astCondition", self.ast_conditions.iter());
        field(&mut out, "question", self.question.iter());
        field(&mut out, "scope", self.scopes.iter().map(Scope::token));
        field(&mut out, "globs", self.globs.iter());
        out.push_str("---\n\n");
        out.push_str(&self.body);
        out
    }

    /// Path-independent check before buffering a stream whose arguments
    /// may not yet include a file path.
    pub(super) fn allows_scope(&self, scope: &str) -> bool {
        self.scopes.iter().any(|entry| entry.allows(scope))
    }

    pub(super) fn has_regex(&self) -> bool {
        self.question.is_none() && !self.conditions.is_empty()
    }

    /// Only unjudged regex triggers may interrupt an incomplete output.
    pub(super) fn matches_regex(&self, output: &Output) -> bool {
        self.has_regex() && self.in_scope(output) && self.regex_hit(&output.content).is_some()
    }

    fn in_scope(&self, output: &Output) -> bool {
        !output.content.is_empty()
            && self.scopes.iter().any(|scope| scope.matches(output))
            && (self.globs.is_empty() || path_matches(&self.globs, output))
    }

    /// The first condition that fires, as its source pattern. The interruption names it:
    /// "a rule fired" alone leaves the reader to guess which of a rule's triggers did.
    pub(super) fn regex_hit(&self, content: &str) -> Option<&str> {
        self.conditions
            .iter()
            .find_map(|(pattern, regex)| match regex.is_match(content) {
                Ok(true) => Some(pattern.as_str()),
                Ok(false) => None,
                Err(error) => {
                    tracing::warn!(rule = %self.name, %error, "rule condition failed");
                    None
                }
            })
    }

    /// For a judged rule a match only admits this output to the judge.
    pub(super) fn matches(&self, output: &Output) -> bool {
        if !self.in_scope(output) {
            return false;
        }
        if self.conditions.is_empty() && self.ast_conditions.is_empty() {
            return self.question.is_some();
        }
        if self.regex_hit(&output.content).is_some() {
            return true;
        }
        // Only these tools project written source instead of serialized arguments.
        !self.ast_conditions.is_empty()
            && matches!(output.scope.as_str(), "tool:edit" | "tool:write")
            && output.path.as_deref().is_some_and(|path| {
                self.ast_conditions
                    .iter()
                    .any(|pattern| super::ast::matches(pattern, path, &output.content))
            })
    }

    /// A double escape can compile but match a literal backslash. Only try this
    /// alternative after the original missed the conversation. The pattern text is repaired
    /// with its regex, so what a saved rule reports is what it matches.
    pub(super) fn repaired(&self) -> Option<Self> {
        if !self
            .conditions
            .iter()
            .any(|(pattern, _)| pattern.contains(r"\\"))
        {
            return None;
        }
        let mut repaired = self.clone();
        for (pattern, regex) in &mut repaired.conditions {
            if pattern.contains(r"\\") {
                let unescaped = pattern.replace(r"\\", r"\");
                *regex = Regex::new(&unescaped).ok()?;
                *pattern = unescaped;
            }
        }
        Some(repaired)
    }

    pub(super) fn scope_feedback(&self, output: &Output) -> Option<String> {
        if self.question.is_some()
            || !self.scopes.iter().any(|scope| {
                matches!(
                    scope,
                    Scope::Text
                        | Scope::Tool {
                            name: None,
                            glob: None
                        }
                )
            })
        {
            return None;
        }
        let tool = output.scope.strip_prefix("tool:")?;
        let path = output.path.as_deref()?;
        let filename = path.rsplit(['/', '\\']).next()?;
        let extension = Path::new(filename)
            .extension()?
            .to_str()?
            .to_ascii_lowercase();
        if extension.is_empty() {
            return None;
        }
        Some(format!(
            "The trigger matched the `{tool}` call on `{path}`, but the scope is too broad. Use `tool:{tool}(*.{extension})` instead of `tool` or `text`."
        ))
    }
}

pub(super) fn sanitize_name(raw: &str) -> String {
    let mut name = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            name.push(c.to_ascii_lowercase());
        } else if !matches!(c, '\'' | '"' | '`') && !name.ends_with('-') {
            name.push('-');
        }
    }
    name.truncate(name.trim_end_matches(['-', '_']).len());
    name.drain(..name.len() - name.trim_start_matches(['-', '_']).len());
    name
}

fn string(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn strings(value: &Value) -> impl Iterator<Item = &str> {
    value
        .as_array()
        .map_or_else(|| std::slice::from_ref(value), Vec::as_slice)
        .iter()
        .filter_map(string)
}

fn unique_strings(value: &Value) -> Vec<String> {
    let mut result = Vec::new();
    for item in strings(value) {
        if !result.iter().any(|s| s == item) {
            result.push(item.to_owned());
        }
    }
    result
}

fn compile(pattern: &str) -> Result<Regex> {
    Regex::new(pattern)
        .map_err(|error| anyhow::anyhow!("Invalid condition regex {pattern:?}: {error}"))
        .or_else(|error| {
            if !pattern.contains(r"\\") {
                return Err(error);
            }
            Regex::new(&pattern.replace(r"\\", r"\")).map_err(|_| error)
        })
}

/// JSON strings and arrays are YAML flow scalars and sequences. Quoting also
/// prevents a newline in a model field from introducing a frontmatter key.
fn field(out: &mut String, key: &str, values: impl ExactSizeIterator<Item = impl AsRef<str>>) {
    let len = values.len();
    if len == 0 {
        return;
    }
    out.push_str(key);
    out.push_str(": ");
    if len > 1 {
        out.push('[');
    }
    for (index, value) in values.enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        out.push_str(
            &serde_json::to_string(value.as_ref()).expect("strings always encode as JSON"),
        );
    }
    if len > 1 {
        out.push(']');
    }
    out.push('\n');
}

/// Commas in a glob like `tool:edit(*.{ts,tsx})` are not separators.
fn scope_tokens(raw: &str) -> impl Iterator<Item = &str> {
    let mut in_glob = false;
    raw.split(move |c| {
        if c == '(' {
            in_glob = true;
        } else if c == ')' {
            in_glob = false;
        }
        c == ',' && !in_glob
    })
    .map(str::trim)
    .filter(|token| !token.is_empty())
}

impl Scope {
    fn parse(token: &str) -> Result<Self> {
        if token.eq_ignore_ascii_case("text") {
            return Ok(Self::Text);
        }
        if token.eq_ignore_ascii_case("thinking") {
            return Ok(Self::Thinking);
        }
        let (tool, glob) = if let Some((tool, tail)) = token.split_once('(') {
            let pattern = tail
                .strip_suffix(')')
                .context("Unclosed tool scope glob")?
                .trim();
            ensure!(
                !pattern.is_empty() && !pattern.contains(')'),
                "Invalid tool scope {token:?}"
            );
            glob::check(pattern)??;
            (tool, Some(pattern.to_owned()))
        } else {
            (token, None)
        };
        let tool = tool.to_ascii_lowercase();
        let name = if tool == "tool" || tool == "toolcall" {
            None
        } else {
            let name = tool.strip_prefix("tool:").unwrap_or(&tool);
            ensure!(
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
                "Invalid rule scope {token:?}"
            );
            Some(name.to_owned())
        };
        Ok(Self::Tool { name, glob })
    }

    fn token(&self) -> String {
        match self {
            Self::Text => "text".into(),
            Self::Thinking => "thinking".into(),
            Self::Tool { name, glob } => {
                let mut token = String::from("tool");
                if let Some(name) = name {
                    token.push(':');
                    token.push_str(name);
                }
                if let Some(pattern) = glob {
                    token.push('(');
                    token.push_str(pattern);
                    token.push(')');
                }
                token
            }
        }
    }

    fn allows(&self, scope: &str) -> bool {
        match self {
            Self::Text => scope == "text",
            Self::Thinking => scope == "thinking",
            Self::Tool { name, .. } => scope.strip_prefix("tool:").is_some_and(|tool| {
                name.as_ref()
                    .is_none_or(|name| name.eq_ignore_ascii_case(tool))
            }),
        }
    }

    fn matches(&self, output: &Output) -> bool {
        self.allows(&output.scope)
            && match self {
                Self::Tool {
                    glob: Some(pattern),
                    ..
                } => path_matches(std::slice::from_ref(pattern), output),
                Self::Tool { glob: None, .. } | Self::Text | Self::Thinking => true,
            }
    }
}

fn path_matches(patterns: &[String], output: &Output) -> bool {
    const OPTIONS: GlobOptions = GlobOptions {
        literal_separator: true,
        case_insensitive: false,
    };
    let Some(path) = output.path.as_deref() else {
        return false;
    };
    let normalized;
    let path = if path.contains('\\') {
        normalized = path.replace('\\', "/");
        normalized.as_str()
    } else {
        path
    };
    let path = path.strip_prefix("./").unwrap_or(path);
    let result = if let Some((_, basename)) = path.rsplit_once('/') {
        glob::matches_any(OPTIONS, patterns, &[path, basename])
    } else {
        glob::matches_any(OPTIONS, patterns, &[path])
    };
    expect_core(Entry::Glob, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(scope: &str, path: Option<&str>, content: &str) -> Output {
        Output {
            scope: scope.into(),
            path: path.map(str::to_owned),
            content: content.into(),
        }
    }

    #[test]
    fn fenced_answer_round_trips_escapes_and_keeps_scope_glob_commas() {
        let rule = Rule::parse(r#"Here is {the rule}:
```json
{"name":"  ../No `Eval`! __", "desc":"Avoid \"eval\": }\n---", "cond":["(?i)\\beval\\s*\\(", "debugger"],
 "scope":"tool:edit(*.{js,ts}), tool:write(src/**/*.js)", "body":" Use an API.\r\nNo eval. "}
```
Done"#).unwrap();
        let saved = rule.markdown();
        let loaded = Rule::from_markdown(&saved).unwrap();
        assert_eq!(loaded.name, "no-eval");
        assert_eq!(loaded.description, "Avoid \"eval\": }\n---");
        assert_eq!(loaded.body, "Use an API.\nNo eval.");
        assert_eq!(loaded.markdown(), saved);
        assert!(loaded.matches(&output("tool:edit", Some(r"lib\a.ts"), "EVAL (x)")));
        assert!(loaded.matches(&output("tool:write", Some("./src/sub/a.js"), "debugger")));
        assert!(!loaded.matches(&output("tool:write", Some("lib/a.js"), "debugger")));
        assert!(!loaded.matches(&output("tool:edit", Some("src/a.md"), "eval(x)")));
        assert!(!loaded.matches(&output("tool:edit", None, "eval(x)")));
    }

    #[test]
    fn distinguishes_compile_repair_from_history_repair() {
        let rule = Rule::parse(r#"{"name":"no-eval","description":"x","condition":["\\\\beval\\\\s*\\\\(","\\\\balert\\\\b"],"scope":"text","body":"x"}"#).unwrap();
        assert!(rule.matches(&output("text", None, "eval(x)")));
        let alert = output("text", None, "alert(x)");
        assert!(!rule.matches(&alert));
        let repaired = rule.repaired().unwrap();
        assert!(Rule::from_markdown(&repaired.markdown())
            .unwrap()
            .matches(&alert));
        assert!(repaired.repaired().is_none());
    }

    #[test]
    fn question_prefilter_and_global_globs_gate_the_same_output() {
        let rule = Rule::from_markdown("---\nname: review\nquestion: Is this verified?\ncondition: '(?i)tests? pass(?!ed)'\nglobs: ['src/**/*.rs']\n---\nVerify first.").unwrap();
        assert!(rule.matches(&output("tool:write", Some("src/x.rs"), "Tests pass")));
        assert!(!rule.matches_regex(&output("tool:write", Some("src/x.rs"), "Tests pass")));
        assert!(!rule.matches(&output("tool:write", Some("src/x.rs"), "Tests passed")));
        assert!(!rule.matches(&output("tool:write", Some("lib/x.rs"), "Tests pass")));
        assert!(!rule.matches(&output("text", None, "Tests pass")));
        let semantic = Rule::parse(r#"{"name":"123","description":"x","question":"A claim?","scope":"thinking","body":"x"}"#).unwrap();
        let semantic = Rule::from_markdown(&semantic.markdown()).unwrap();
        assert!(semantic.matches(&output("thinking", None, "All fine")));
        assert!(!semantic.matches(&output("text", None, "All fine")));
    }

    #[test]
    fn ast_patterns_are_not_literal_triggers_or_streaming_checks() {
        let rule = Rule::parse(r#"{"name":"no-calls","description":"x","astCondition":"eval($X)","condition":"debugger","scope":"tool:write(*.js), text","body":"x"}"#).unwrap();
        let rule = Rule::from_markdown(&rule.markdown()).unwrap();
        assert!(rule.allows_scope("tool:write"));
        assert!(!rule.allows_scope("tool:edit"));
        assert!(!rule.matches(&output("text", None, "eval($X)")));
        assert!(!rule.matches_regex(&output("tool:write", Some("x.js"), "eval(value)")));
        assert!(rule.matches_regex(&output("tool:write", Some("x.js"), "debugger")));
        assert!(!rule.matches_regex(&output("tool:write", Some("x.md"), "debugger")));
    }

    #[test]
    fn recommends_an_extension_only_for_a_broad_file_match() {
        let rule = Rule::from_markdown(
            "---\nname: narrow\ncondition: debug\nscope: toolcall\n---\nRemove debug output.",
        )
        .unwrap();
        let write = output("tool:write", Some("x.TS"), "debug");
        assert!(rule.matches(&write));
        assert!(rule
            .scope_feedback(&write)
            .unwrap()
            .contains("tool:write(*.ts)"));
        assert!(rule
            .scope_feedback(&output("tool:bash", None, "debug"))
            .is_none());
    }

    #[test]
    fn rejects_invalid_generated_rules_before_history_matching() {
        let valid = serde_json::json!({"name":"avoid","description":"x","body":"x","scope":"text","condition":"token"});
        for (key, value) in [
            ("name", "../_"),
            ("body", " "),
            ("description", ""),
            ("scope", "tool:"),
            ("scope", ""),
            ("condition", ""),
            ("condition", "["),
        ] {
            let mut fields = valid.clone();
            fields[key] = value.into();
            assert!(Rule::parse(&fields.to_string()).is_err(), "{fields}");
        }
    }
}
