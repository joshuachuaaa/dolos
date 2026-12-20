use std::path::Path;

pub struct Expectations {
    pub effort: String,
    pub fast: bool,
}

impl Default for Expectations {
    fn default() -> Self {
        Self {
            effort: "max".into(),
            fast: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub effort: Option<String>,
    pub fast: Option<bool>,
}

impl Model {
    pub fn agy(raw: &str) -> Self {
        let efforts = ["low", "medium", "high", "xhigh", "max", "ultra"];
        let split = raw.rsplit_once('-').filter(|(_, e)| efforts.contains(e));
        let (name, effort) = split.map_or((raw, None), |(n, e)| (n, Some(e.to_owned())));
        Self {
            name: name.into(),
            effort,
            fast: None,
        }
    }

    pub fn opencode(raw: &str) -> Self {
        // Keep the variant (#max) and speed suffix. The run header has the full route.
        Self {
            name: raw.rsplit('/').next().unwrap_or(raw).into(),
            effort: None,
            fast: None,
        }
    }

    pub fn mismatch(&self, expected: &Expectations) -> bool {
        self.fast.is_some_and(|fast| {
            fast != expected.fast || self.effort.as_ref() != Some(&expected.effort)
        })
    }

    pub fn full_name(&self) -> String {
        match (&self.effort, self.fast) {
            (Some(e), None) => format!("{}-{e}", self.name),
            _ => self.label(),
        }
    }

    pub fn label(&self) -> String {
        let speed = self.fast.map(|fast| if fast { "fast" } else { "normal" });
        let parts = [Some(self.name.as_str()), self.effort.as_deref(), speed];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }
}

pub fn session(root: &Path, thread: &str) -> Option<Model> {
    crate::session::Sessions::new(Some(root.into()), false)
        .get(thread)?
        .model()
}
