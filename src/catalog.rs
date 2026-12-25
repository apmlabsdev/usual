//! Plain-language descriptions of apps, from the files in `processes/`.
use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;

include!(concat!(env!("OUT_DIR"), "/processes.rs")); // const FILES: &[(&str, &str)]

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// File names such as `chrome.exe`, or `service:` and the short name of a Windows service.
    #[serde(rename = "match")]
    pub matches: Vec<String>,
    pub name: String,
    pub maker: String,
    pub what: String,
    /// When it is normal for this app to use a lot.
    pub busy: String,
}

fn all() -> &'static HashMap<String, Entry> {
    static ALL: OnceLock<HashMap<String, Entry>> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut m = HashMap::new();
        // A bad file is stopped by the test below; here it is only skipped.
        for e in FILES.iter().filter_map(|(_, text)| toml::from_str::<Entry>(text).ok()) {
            for k in &e.matches {
                m.insert(k.to_lowercase(), e.clone());
            }
        }
        m
    })
}

/// The description of an app, by its key. A borrowed Windows name gets none.
pub fn find(key: &str) -> Option<&'static Entry> {
    all().get(&key.to_lowercase())
}

/// The name to show: ours, else the one the program gives itself, else its file name.
pub fn name(key: &str, label: &str) -> String {
    match find(key) {
        Some(e) => e.name.clone(),
        None if !label.is_empty() => label.to_string(),
        None => key.split('|').next().unwrap_or(key).trim_start_matches("service:").to_string(),
    }
}

/// A new file for `processes/`, filled in as far as possible. Never holds a path.
pub fn template(key: &str, label: &str) -> String {
    let file = key.split('|').next().unwrap_or(key);
    let q = |s: &str| serde_json::Value::from(s).to_string(); // JSON strings are valid TOML strings
    format!(
        "match = [{}]\nname = {}\nmaker = \"\"\nwhat = \"\"  # What does it do, in one plain sentence?\nbusy = \"\"  # When is it normal for it to use a lot?\n",
        q(file), q(if label.is_empty() { file } else { label })
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This is the check a contributor sees when a file in `processes/` has a mistake.
    #[test]
    fn every_description_is_well_formed() {
        let mut seen: HashMap<String, &str> = HashMap::new();
        for (file, text) in FILES {
            let e: Entry = toml::from_str(text).unwrap_or_else(|x| panic!("processes/{file}: {x}"));
            assert!(!e.matches.is_empty(), "processes/{file}: `match` is empty");
            for (field, v, max) in [("name", &e.name, 40), ("maker", &e.maker, 40), ("what", &e.what, 120), ("busy", &e.busy, 120)] {
                assert!(!v.trim().is_empty(), "processes/{file}: `{field}` is empty");
                assert!(v.chars().count() <= max, "processes/{file}: `{field}` is longer than {max} characters");
                for word in ["virus-free", "malware", "hacker", "http", "\\"] {
                    assert!(!v.to_lowercase().contains(word), "processes/{file}: `{field}` contains {word:?}");
                }
            }
            for f in ["what", "busy"] {
                let v = if f == "what" { &e.what } else { &e.busy };
                assert!(v.ends_with('.'), "processes/{file}: `{f}` should end with a full stop");
            }
            for m in e.matches {
                if let Some(other) = seen.insert(m.to_lowercase(), file) {
                    panic!("processes/{file}: {m} is already in processes/{other}");
                }
            }
        }
        assert!(FILES.len() >= 100);
    }

    #[test]
    fn template_has_no_path_and_is_valid() {
        let t = template("svchost.exe|c:\\users\\ana\\svchost.exe", "");
        assert!(!t.contains("ana"));
        assert_eq!(toml::from_str::<Entry>(&t).unwrap().matches, ["svchost.exe"]);
        assert!(toml::from_str::<Entry>(&template("a.exe", "He said \"hi\"")).is_ok());
    }
}
