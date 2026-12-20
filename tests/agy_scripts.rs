use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn launch_and_resume_propagate_the_worker_exit_status() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let repo = root.join("work tree");
    let scripts = "skills/fable-agy-pipeline/scripts";
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .arg(&repo)
            .status()
            .unwrap()
            .success()
    );
    let brief = root.join("task.md");
    fs::write(&brief, "Local test").unwrap();
    let stub = root.join("agy");
    fs::write(
        &stub,
        r#"#!/bin/sh
echo '{"conversation_id":"local","event":"init"}'
echo "worker stderr" >&2
exit "$TEST_STATUS"
"#,
    )
    .unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    for status in [37, 0] {
        for action in ["launch", "resume"] {
            let mut cmd = Command::new("bash");
            cmd.arg(format!("{scripts}/{action}-agy.sh"))
                .arg("demo")
                .arg(&brief)
                .env("PIPELINE_ENV", root.join("unused"))
                .env("PIPELINE_REPO", &repo)
                .env("PIPELINE_LOGS", root)
                .env("PIPELINE_BRIEFS", root)
                .env("TEST_STATUS", status.to_string())
                .env(
                    "PATH",
                    format!("{}:{}", root.display(), std::env::var("PATH").unwrap()),
                );
            if action == "launch" {
                cmd.arg(&repo);
            }
            let result = cmd.output().unwrap();
            assert_eq!(result.status.code(), Some(status), "{action} {result:?}");
            assert!(String::from_utf8_lossy(&result.stdout).contains(&format!("exit {status}")));
        }
        assert_eq!(
            fs::read_to_string(root.join("demo.agy.err")).unwrap(),
            "worker stderr\n".repeat(2)
        );
        assert_eq!(
            fs::read_to_string(root.join("demo.agy.jsonl"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }
}
