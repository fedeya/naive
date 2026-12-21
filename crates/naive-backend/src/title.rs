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
    output: String,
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
        let output = dir.path().join(filename(&self.output)?);
        let (program, args) = self
            .command
            .split_first()
            .ok_or_else(|| io::Error::other("Empty title command"))?;
        let mut child = Command::new(program)
            .current_dir(dir.path())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut stdin = child.stdin.take().expect("piped stdin");
        stdin.write_all(self.stdin.as_bytes()).await?;
        drop(stdin);
        if !child.wait().await?.success() {
            return Err(io::Error::other("Title generation failed"));
        }
        fs::read(output).await
    }
}

fn parse_title(bytes: &[u8]) -> Option<String> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let title = value.get("title")?.as_str()?.trim();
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

    #[test]
    fn codex_module_keeps_title_jobs_separate_and_read_only() {
        let provider = Provider {
            name: "codex".into(),
            module: "naive.backends.codex".into(),
            path: String::new(),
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
        assert_eq!(schema["required"][0], "title");
    }
}
