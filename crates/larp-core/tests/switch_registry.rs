//! The switch registry: every `LARP_*` name `docs/environment-variables.md`
//! promises must be read somewhere in the code.
//!
//! The docs file is the registry of the layer's environment switches: what a
//! person may set, what values it takes and what it does. A row for a switch
//! nobody reads is worse than no row, because it tells someone to set something
//! that changes nothing, and it survives a refactor of the code that removed the
//! reading. This test checks that direction: each name written in the registry
//! appears in a Rust source of this workspace.
//!
//! The other direction - switches the code reads that the registry does not
//! name - is a known debt, roughly ninety names today (the record and capture
//! switches, the panel's, the diagnostics' and the dump folders). Making it a
//! failure would mean writing ninety rows at once, so it is not asserted here;
//! a new switch should still be documented, as the contribution rules ask.
//!
//! Only Rust sources are scanned (`crates/`, `apps/`), including `build.rs`: a
//! name set by a `.cmd` or `.ps1` launcher for a switch read in Rust is found
//! through the Rust side. A switch read through a name built at runtime
//! (`format!("LARP_{..}")`) is not found, and a row for one must name the full
//! name in a source, as the other switches do.

use std::path::{Path, PathBuf};

/// The workspace root: crates/larp-core -> the repository.
fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .expect("the workspace root resolves")
}

/// `LARP_` plus upper-case letters, digits and underscores: the names a switch
/// reads. `LARP_*` in prose is not a name and is not matched.
fn names(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut at = 0usize;
        while let Some(i) = line[at..].find("LARP_") {
            let start = at + i;
            let mut end = start + "LARP_".len();
            while end < line.len() {
                let b = line.as_bytes()[end];
                if b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_' {
                    end += 1;
                } else {
                    break;
                }
            }
            let name = &line[start..end];
            if name.len() > "LARP_".len() && !out.iter().any(|seen| seen == name) {
                out.push(name.to_owned());
            }
            at = end;
        }
    }
    out
}

/// The text of every `.rs` under `dir`, joined. A source tree of this size is
/// read once per test run, which is what a registry check costs.
fn sources(dir: &Path) -> String {
    let mut text = String::new();
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else { continue };
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && let Ok(one) = std::fs::read_to_string(&path)
            {
                text.push_str(&one);
            }
        }
    }
    text
}

/// Every name the registry promises is read in the code. A missing one is
/// listed with the file to look at, so a reader can tell a stale row from a
/// renamed switch.
#[test]
fn every_documented_switch_is_read_in_the_code() {
    let workspace = root();
    let registry = workspace.join("docs/environment-variables.md");
    let documented =
        names(&std::fs::read_to_string(&registry).expect("the switch registry is readable"));
    assert!(
        !documented.is_empty(),
        "the registry names no switch at all: something is wrong here"
    );

    let mut read = sources(&workspace.join("crates"));
    read.push_str(&sources(&workspace.join("apps")));
    let missing: Vec<&String> = documented
        .iter()
        .filter(|name| !read.contains(name.as_str()))
        .collect();
    assert!(
        missing.is_empty(),
        "{} documented switch(es) are read nowhere in the Rust sources: {}\nA row that no code reads tells someone to set something \
         that changes nothing. Document the switch's reading, or drop the row.",
        missing.len(),
        missing
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
}

/// The names a row promises are the names a switch reads, not a sentence that
/// merely looks like one: `LARP_*` is prose, and a name cut short is not a switch.
#[test]
fn prose_is_not_read_as_a_switch_name() {
    assert_eq!(
        names("Set these in `Larp\\bin\\launch.ps1` (`LARP_*`):"),
        Vec::<String>::new()
    );
    assert_eq!(
        names("`LARP_DLC` and `larp_dlc`"),
        vec!["LARP_DLC".to_owned()]
    );
    assert_eq!(
        names("LARP"),
        Vec::<String>::new(),
        "LARP_ alone is not a name"
    );
    assert_eq!(
        names("`LARP_RECORD_CHUNK_MB`"),
        vec!["LARP_RECORD_CHUNK_MB".to_owned()]
    );
    assert_eq!(
        names("two on one line: LARP_A LARP_B"),
        vec!["LARP_A".to_owned(), "LARP_B".to_owned()]
    );
    assert_eq!(
        names("LARP_A twice: LARP_A"),
        vec!["LARP_A".to_owned()],
        "a repeated name is counted once"
    );
}
