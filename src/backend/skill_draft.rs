pub fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Default)]
pub struct SkillDraft {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
    pub allowed_tools: String,
    pub model: Option<&'static str>,
    pub effort: Option<&'static str>,
    pub manual_only: bool,
    pub instructions: String,
}

impl SkillDraft {
    /// `name`, `model` and `effort` are restricted values, so only free text is quoted. A JSON
    /// string is also a YAML string.
    pub fn to_markdown(&self) -> String {
        let mut out = format!("---\nname: {}\n", self.name);
        let mut push = |key: &str, value: &str| {
            out.push_str(&format!("{key}: {value}\n"));
        };
        for (key, text) in [
            ("description", &self.description),
            ("argument-hint", &self.argument_hint),
            ("allowed-tools", &self.allowed_tools),
        ] {
            let text = collapse_whitespace(text);
            if !text.is_empty() {
                push(key, &serde_json::Value::String(text).to_string());
            }
        }
        if let Some(model) = self.model {
            push("model", model);
        }
        if let Some(effort) = self.effort {
            push("effort", effort);
        }
        if self.manual_only {
            push("disable-model-invocation", "true");
        }
        out.push_str(&format!("---\n\n{}\n", self.body()));
        out
    }

    fn body(&self) -> String {
        let lines: Vec<&str> = self.instructions.lines().collect();
        let filled = |line: &&str| !line.trim().is_empty();
        match (
            lines.iter().position(filled),
            lines.iter().rposition(filled),
        ) {
            (Some(first), Some(last)) => lines[first..=last].join("\n"),
            _ => format!("# {}", self.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(description: &str) -> SkillDraft {
        SkillDraft {
            name: "my-skill".into(),
            description: description.into(),
            ..Default::default()
        }
    }

    fn value_of<'a>(markdown: &'a str, key: &str) -> &'a str {
        markdown
            .lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(": "))
            .unwrap()
    }

    #[test]
    fn name_and_description_alone_give_a_heading_only_body() {
        let mut d = draft("Does things.");
        d.argument_hint = "  ".into();
        d.instructions = "\n  \n".into();
        assert_eq!(
            d.to_markdown(),
            "---\nname: my-skill\ndescription: \"Does things.\"\n---\n\n# my-skill\n"
        );
    }

    #[test]
    fn every_field_is_written_in_order() {
        let d = SkillDraft {
            argument_hint: " [issue-number] ".into(),
            allowed_tools: "Read  Grep\nBash(git status *)".into(),
            model: Some("opus"),
            effort: Some("high"),
            manual_only: true,
            instructions: "\n\nFix issue $ARGUMENTS.\n\n".into(),
            ..draft("Fixes an issue.")
        };
        assert_eq!(
            d.to_markdown(),
            concat!(
                "---\n",
                "name: my-skill\n",
                "description: \"Fixes an issue.\"\n",
                "argument-hint: \"[issue-number]\"\n",
                "allowed-tools: \"Read Grep Bash(git status *)\"\n",
                "model: opus\n",
                "effort: high\n",
                "disable-model-invocation: true\n",
                "---\n",
                "\n",
                "Fix issue $ARGUMENTS.\n",
            )
        );
    }

    #[test]
    fn a_description_with_yaml_syntax_stays_one_quoted_line() {
        let markdown = draft("Say \"hi\": # not a comment\r\n\n[or a list]").to_markdown();
        let read: String = serde_json::from_str(value_of(&markdown, "description")).unwrap();
        assert_eq!(read, "Say \"hi\": # not a comment [or a list]");
        assert_eq!(markdown.lines().count(), 6);
    }

    #[test]
    fn a_bracketed_hint_is_quoted_and_read_back_without_the_quotes() {
        let mut d = draft("d");
        d.argument_hint = "[file]".into();
        let markdown = d.to_markdown();
        assert_eq!(value_of(&markdown, "argument-hint"), "\"[file]\"");
        assert_eq!(claude_spm::parse_skill(&markdown).argument_hint, "[file]");
    }

    #[test]
    fn instructions_keep_inner_blank_lines_indentation_and_rules() {
        let mut d = draft("d");
        d.instructions = "\r\n    code\r\n\r\n---\r\n\r\n- a\r\n  - b\r\n \r\n".into();
        let markdown = d.to_markdown();
        assert!(markdown.ends_with("---\n\n    code\n\n---\n\n- a\n  - b\n"));
        assert_eq!(claude_spm::parse_skill(&markdown).description, "d");
    }
}
