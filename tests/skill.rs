use std::{fs, path::Path, process::Command};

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

fn prepare(root: &Path, job: &str) -> Command {
    let mut cmd = Command::new("bash");
    cmd.arg("skills/fable-agy-pipeline/scripts/prepare.sh")
        .arg(job)
        .arg(root.join("task.md"))
        .env("PIPELINE_ENV", root.join("pipeline.env"))
        .env("PIPELINE_REPO", root.join("work tree"))
        .env("PIPELINE_WORKTREES", root)
        .env("PIPELINE_BASE", "main")
        .env_remove("PIPELINE_BRANCH_PREFIX")
        .env("PIPELINE_LOGS", root)
        .env("PIPELINE_BRIEFS", root);
    cmd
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
        let made = prepare(root, job).output().unwrap();
        assert!(made.status.success(), "{made:?}");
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
fn preparing_makes_the_worktree_and_prints_a_subagents_instructions() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    setup(root);
    commit(root);
    let worktree = root.join("work tree-demo");
    let shell = format!("cd \"{}\" &&", worktree.display());
    for takeover in [false, true] {
        let mut cmd = prepare(root, "demo");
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
    assert!(!root.join("demo.cwd").exists());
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
    let agy = fs::read_to_string(skill.join("workers/agy.md")).unwrap();
    assert!(agy.contains("\ntools:\n  - run_command\nexcludeDefaultComponents: true\n"));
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
