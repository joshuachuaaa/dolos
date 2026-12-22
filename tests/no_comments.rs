use std::{fs, path::Path};

fn check(folder: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            check(&path, found);
            continue;
        }
        let markers: &[&str] = match path.extension().and_then(|e| e.to_str()) {
            Some("rs") => &["//", "/*"],
            Some("sh" | "py") => &["#", "\"\"\""],
            _ => continue,
        };
        for (index, line) in fs::read_to_string(&path).unwrap().lines().enumerate() {
            let line = line.trim_start();
            let read_by_a_tool = line.starts_with("#!") || line.contains("shellcheck");
            if markers.iter().any(|m| line.starts_with(m)) && !read_by_a_tool {
                found.push(format!("{}:{}: {line}", path.display(), index + 1));
            }
        }
    }
}

#[test]
fn the_code_carries_no_comments() {
    let mut found = vec![];
    for folder in ["src", "tests", "skills/fable-agy-pipeline/scripts"] {
        check(Path::new(folder), &mut found);
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}
