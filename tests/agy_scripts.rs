use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};

fn setup(root: &Path) {
    let repo = root.join("work tree");
    assert!(
        Command::new("git")
            .args(["init", "-q", "-b", "main"])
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
}

fn worker(root: &Path, action: &str, job: &str) -> Command {
    let mut cmd = Command::new("bash");
    cmd.arg(format!("skills/fable-agy-pipeline/scripts/{action}-agy.sh"))
        .arg(job)
        .arg(root.join("task.md"))
        .env("PIPELINE_ENV", root.join("pipeline.env"))
        .env("PIPELINE_REPO", root.join("work tree"))
        .env("PIPELINE_WORKTREES", root)
        .env("PIPELINE_BASE", "main")
        .env_remove("PIPELINE_BRANCH_PREFIX")
        .env("PIPELINE_LOGS", root)
        .env("PIPELINE_BRIEFS", root)
        .env("TEST_STATUS", "0")
        .env(
            "PATH",
            format!("{}:{}", root.display(), std::env::var("PATH").unwrap()),
        );
    cmd
}

#[test]
fn launch_and_resume_propagate_the_worker_exit_status() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    for status in [37, 0] {
        for action in ["launch", "resume"] {
            let mut cmd = worker(root, action, "demo");
            cmd.env("TEST_STATUS", status.to_string());
            if action == "launch" {
                cmd.arg(root.join("work tree"));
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

#[test]
fn new_worktrees_use_the_job_name_unless_a_prefix_is_configured() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    let commit = Command::new("git")
        .current_dir(root.join("work tree"))
        .args([
            "-c",
            "user.name=Example",
            "-c",
            "user.email=example@example.com",
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            "initial",
        ])
        .output()
        .unwrap();
    assert!(commit.status.success(), "{commit:?}");

    let example = include_str!("../skills/fable-agy-pipeline/pipeline.env.example")
        .lines()
        .find(|line| line.starts_with("PIPELINE_BRANCH_PREFIX="))
        .unwrap();
    for (job, setting, expected) in [
        ("file-tracking", "", "file-tracking"),
        ("new-install", example, "new-install"),
        ("custom", "PIPELINE_BRANCH_PREFIX=team/", "team/custom"),
    ] {
        fs::write(root.join("pipeline.env"), setting).unwrap();
        let launch = worker(root, "launch", job).output().unwrap();
        assert!(launch.status.success(), "{launch:?}");
        let branch = Command::new("git")
            .current_dir(root.join(format!("work tree-{job}")))
            .args(["branch", "--show-current"])
            .output()
            .unwrap();
        assert!(branch.status.success(), "{branch:?}");
        assert_eq!(String::from_utf8(branch.stdout).unwrap().trim(), expected);
    }
}
