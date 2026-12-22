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

fn commit(root: &Path) {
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
}

fn worker(root: &Path, action: &str, args: &[&str]) -> Command {
    let mut cmd = Command::new("bash");
    cmd.arg(format!("skills/fable-agy-pipeline/scripts/{action}-agy.sh"))
        .args(args)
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
            let mut cmd = worker(root, action, &["demo"]);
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
    commit(root);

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
        let launch = worker(root, "launch", &[job]).output().unwrap();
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

#[test]
fn a_subagent_prompt_prepares_the_worktree_without_running_agy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    commit(root);
    let worktree = root.join("work tree-demo");
    let shell = format!("cd \"{}\" &&", worktree.display());
    for takeover in [false, true] {
        let mut cmd = worker(root, "launch", &["--prompt", "demo"]);
        if takeover {
            cmd.args(["-", "main", "resume"]);
        }
        let result = cmd.output().unwrap();
        assert!(result.status.success(), "{result:?}");
        let prompt = String::from_utf8(result.stdout).unwrap();
        assert!(prompt.starts_with("Your working directory is "), "{prompt}");
        assert!(prompt.contains("scratch/brief/task.md"), "{prompt}");
        assert!(prompt.contains(&shell), "{prompt}");
        assert_eq!(prompt.contains("A previous worker started"), takeover);
        assert_eq!(
            fs::read_to_string(worktree.join("scratch/brief/task.md")).unwrap(),
            "Local test"
        );
    }
    for file in ["demo.agy.jsonl", "demo.agy.err", "demo.cwd"] {
        assert!(!root.join(file).exists(), "{file}");
    }
}

#[test]
fn every_agent_that_ships_has_bash_and_nothing_else() {
    let skill = Path::new("skills/fable-agy-pipeline");
    for entry in fs::read_dir(skill.join("agents")).unwrap() {
        let path = entry.unwrap().path();
        let agent = fs::read_to_string(&path).unwrap();
        let header = agent.split("---").nth(1).unwrap();
        let tools: Vec<_> = header.lines().filter(|l| l.starts_with("tools:")).collect();
        assert_eq!(tools, ["tools: Bash"], "{}", path.display());
    }
    let worker = fs::read_to_string(skill.join("scripts/bash-worker.sh")).unwrap();
    assert!(worker.contains("--tools Bash --allowedTools Bash "));
}

#[test]
fn the_example_architect_ships_with_the_skill_and_pins_its_model() {
    let skill = Path::new("skills/fable-agy-pipeline");
    let example = fs::read_to_string(skill.join("pipeline.env.example")).unwrap();
    let architect = example
        .lines()
        .find_map(|line| line.strip_prefix("PIPELINE_ARCHITECT="))
        .unwrap();
    let agent = fs::read_to_string(skill.join(format!("agents/{architect}.md"))).unwrap();
    let header = agent.split("---").nth(1).unwrap();
    assert!(
        header
            .lines()
            .any(|line| line == format!("name: {architect}"))
    );
    for field in ["model: claude-", "effort: "] {
        assert!(
            header.lines().any(|line| line.starts_with(field)),
            "{architect}: no {field}"
        );
    }
}
