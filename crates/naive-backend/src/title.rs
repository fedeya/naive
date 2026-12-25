//! Optional, isolated naming jobs. The module supplies the command and input.
//! Failure leaves the existing local title intact.
use crate::Provider;
use mlua::{Function, Table};
use serde_json::Value;
use std::{collections::HashMap, io, path::Path, process::Stdio, time::Duration};
use tokio::{fs, io::AsyncWriteExt, process::Command, time::timeout};

struct Job {
    command: Vec<String>,
    files: HashMap<String, String>,
    stdin: String,
    output: Option<String>,
}

impl Provider {
    fn title_job(
        &self,
        model: String,
        project: String,
        prompt: String,
    ) -> mlua::Result<Option<Job>> {
        let (_lua, module) = self.load()?;
        let Some(title) = module.get::<Option<Function>>("title")? else {
            return Ok(None);
        };
        let job = title.call::<Table>((model, project, prompt))?;
        Ok(Some(Job {
            command: job.get("command")?,
            files: job.get::<Option<_>>("files")?.unwrap_or_default(),
            stdin: job.get("stdin")?,
            output: job.get("output")?,
        }))
    }

    pub async fn generate_title(
        self,
        model: String,
        project: String,
        prompt: String,
    ) -> Option<String> {
        let job = tokio::task::spawn_blocking(move || {
            self.title_job(model, project, prompt).ok().flatten()
        })
        .await
        .ok()??;
        let result = timeout(Duration::from_secs(45), job.run())
            .await
            .ok()?
            .ok()?;
        parse_title(&result)
    }
}

fn filename(name: &str) -> io::Result<&str> {
    if Path::new(name).file_name().is_some_and(|s| s == name) {
        Ok(name)
    } else {
        Err(io::Error::other("Expected a file name"))
    }
}

impl Job {
    async fn run(self) -> io::Result<Vec<u8>> {
        let dir = tempfile::tempdir()?;
        for (name, text) in self.files {
            fs::write(dir.path().join(filename(&name)?), text).await?;
        }
        let output = self.output.as_deref().map(filename).transpose()?;
        let (program, args) = self
            .command
            .split_first()
            .ok_or_else(|| io::Error::other("Empty title command"))?;
        let mut child = Command::new(program)
            .current_dir(dir.path())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(if output.is_some() {
                Stdio::null()
            } else {
                Stdio::piped()
            })
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        stdin.write_all(self.stdin.as_bytes()).await?;
        drop(stdin);
        let result = child.wait_with_output().await?;
        if !result.status.success() {
            return Err(io::Error::other("Title generation failed"));
        }
        match output {
            Some(file) => fs::read(dir.path().join(file)).await,
            None => Ok(result.stdout),
        }
    }
}

fn parse_title(bytes: &[u8]) -> Option<String> {
    let mut value: Value = serde_json::from_slice(bytes).ok()?;
    // Claude Code prints every event when the user's settings enable `verbose`.
    if let Value::Array(events) = value {
        value = events
            .into_iter()
            .rfind(|event| event["type"] == "result")?;
    }
    if value.get("is_error") == Some(&Value::Bool(true)) {
        return None;
    }
    let value = value.get("structured_output").unwrap_or(&value);
    valid_title(value.get("title")?.as_str()?)
}

pub(crate) fn valid_title(title: &str) -> Option<String> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 80 || title.chars().any(char::is_control) {
        return None;
    }
    Some(title.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accept_only_short_single_line_titles() {
        assert_eq!(
            parse_title(br#"{"title":"  SQLite session titles "}"#).as_deref(),
            Some("SQLite session titles")
        );
        for invalid in ["", "   ", "Title\nMore", "a\x1b[0m", &"x".repeat(81)] {
            assert_eq!(
                parse_title(json!({"title": invalid}).to_string().as_bytes()),
                None
            );
        }
        assert_eq!(parse_title(b"unstructured"), None);
        assert_eq!(parse_title(br#"{"title":true}"#), None);
    }

    #[tokio::test]
    async fn claude_titles_use_an_isolated_haiku_request_and_read_structured_stdout() {
        let provider = Provider {
            name: "claude".into(),
            module: "naive.backends.claude".into(),
            path: String::new(),
            dirs: Vec::new(),
        };
        let mut job = provider
            .title_job("gpt-6-luna".into(), "proj".into(), "first message".into())
            .unwrap()
            .unwrap();
        assert_eq!(job.command[..2], ["claude", "--print"]);
        for flag in ["--safe-mode", "--no-session-persistence", "--json-schema"] {
            assert!(job.command.iter().any(|arg| arg == flag));
        }
        for pair in [
            ["--tools", ""],
            ["--model", "haiku"],
            ["--output-format", "json"],
        ] {
            assert!(job.command.windows(2).any(|args| args == pair));
        }
        let input: Value = serde_json::from_str(job.stdin.lines().last().unwrap()).unwrap();
        assert_eq!(input["first_message"], "first message");
        assert_eq!(input["project"], "proj");
        job.command = vec!["cat".into()];
        job.stdin = r#"{"is_error":false,"structured_output":{"title":"Session search"}}"#.into();
        let result = job.run().await.unwrap();
        assert_eq!(parse_title(&result).as_deref(), Some("Session search"));
        assert_eq!(
            parse_title(br#"{"is_error":true,"structured_output":{"title":"Error"}}"#),
            None
        );
    }

    #[test]
    fn read_the_result_event_from_verbose_claude_output() {
        let events = |is_error: bool| {
            json!([
                {"type": "system", "subtype": "init"},
                {"type": "result", "is_error": is_error, "structured_output": {"title": "Session search"}},
            ])
            .to_string()
        };
        assert_eq!(
            parse_title(events(false).as_bytes()).as_deref(),
            Some("Session search")
        );
        assert_eq!(parse_title(events(true).as_bytes()), None);
        assert_eq!(parse_title(br#"[{"type":"system"}]"#), None);
    }

    #[test]
    fn codex_module_keeps_title_jobs_separate_and_read_only() {
        let provider = Provider {
            name: "codex".into(),
            module: "naive.backends.codex".into(),
            path: String::new(),
            dirs: Vec::new(),
        };
        let job = provider
            .title_job("test-model".into(), "proj".into(), "message\ntext".into())
            .unwrap()
            .unwrap();
        assert_eq!(job.command[..3], ["codex", "exec", "--ephemeral"]);
        assert!(
            job.command
                .windows(2)
                .any(|pair| pair == ["--sandbox", "read-only"])
        );
        assert!(
            job.command
                .windows(2)
                .any(|pair| pair == ["--model", "test-model"])
        );
        let input: Value = serde_json::from_str(job.stdin.lines().last().unwrap()).unwrap();
        assert_eq!(input["first_message"], "message\ntext");
        let schema: Value = serde_json::from_str(&job.files["schema.json"]).unwrap();
        assert_eq!(schema["required"], json!(["language", "title"]));
    }
}
