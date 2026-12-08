//! The static samplers met outside [`super::TITLE`] under Wine, kept beside
//! the cached blobs ([`FILE`], one line each, in the order first met), so
//! that the next start makes them in that order after the title's.
//!
//! The format and the lenient reading are larpcity/larp #1008's: a list
//! written by it holds the title's samplers too, which
//! [`super::every_run`] passes over.

use std::io::Write;
use std::path::{Path, PathBuf};

use super::Words;

/// The list, beside the folders of cached blobs.
const FILE: &str = "static-samplers.txt";

fn path() -> Option<PathBuf> {
    super::super::blobs::dir().map(|d| d.join(FILE))
}

/// The list's samplers, in its order: none without a pipeline cache folder
/// or a list.
pub(super) fn read() -> Vec<Words> {
    path().map(|p| read_list(&p)).unwrap_or_default()
}

/// Adds `samplers` at the end of the list; said where it cannot.
pub(super) fn append(samplers: &[Words]) {
    let text: String = samplers.iter().map(|w| line(w) + "\n").collect();
    let written = path()
        .ok_or_else(|| std::io::Error::other("no pipeline cache folder"))
        .and_then(|p| append_to(&p, &text));
    match written {
        Ok(()) => tracing::debug!(
            added = samplers.len(),
            "static samplers: new ones added to the list"
        ),
        Err(e) => {
            tracing::warn!(error = %e, "static samplers: the list was not written; they are placed anew at every start")
        }
    }
}

/// The list at `path`: empty where there is none yet, and said where it
/// cannot be read.
fn read_list(path: &Path) -> Vec<Words> {
    match std::fs::read(path) {
        Ok(bytes) => listed(&String::from_utf8_lossy(&bytes)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, "static samplers: the list was not read; the title's order alone");
            Vec::new()
        }
    }
}

/// The samplers of the list's `text`, in its order; lines that are not a
/// sampler (a torn last line) are passed over.
fn listed(text: &str) -> Vec<Words> {
    text.lines().filter_map(parse).collect()
}

/// Appends `text` to the file at `path`, on a line of its own.
fn append_to(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A list cut short in the middle of a line (a run killed while it wrote)
    // must not glue the next sampler to it.
    let torn = std::fs::read(path).is_ok_and(|b| b.last().is_some_and(|&c| c != b'\n'));
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    if torn {
        file.write_all(b"\n")?;
    }
    file.write_all(text.as_bytes())
}

fn line(w: &Words) -> String {
    w.iter()
        .map(|v| format!("{v:x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn parse(line: &str) -> Option<Words> {
    let mut words = [0u32; 10];
    let mut given = line.split_ascii_whitespace();
    for w in &mut words {
        *w = u32::from_str_radix(given.next()?, 16).ok()?;
    }
    given.next().is_none().then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_reads_back_as_its_sampler() {
        let w: Words = [0x15, 3, 3, 3, 0, 1, 1, 0, 0, 0x4140_0000];
        assert_eq!(parse(&line(&w)), Some(w));
        assert_eq!(parse("15 3 3"), None);
        assert_eq!(parse("15 3 3 3 0 1 1 0 0 41400000 7"), None);
        assert_eq!(parse(""), None);
    }

    /// A sampler that differs from the others by its least LOD.
    fn w(n: u32) -> Words {
        [0x15, 3, 3, 3, 0, 1, 1, 0, n, 0x4140_0000]
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("larp-samplers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    #[test]
    fn the_list_reads_back_in_its_order_past_lines_that_are_not_samplers() {
        let text = format!(
            "{}\nnot a sampler\n{}\n{}\n15 3 3",
            line(&w(2)),
            line(&w(1)),
            line(&w(3))
        );
        assert_eq!(listed(&text), [w(2), w(1), w(3)]);
    }

    #[test]
    fn a_list_with_a_byte_that_is_not_text_keeps_its_samplers() {
        let path = scratch("bytes");
        std::fs::write(
            &path,
            [line(&w(1)).as_bytes(), b"\n\xff\n", line(&w(2)).as_bytes()].concat(),
        )
        .unwrap();
        assert_eq!(read_list(&path), [w(1), w(2)]);
        assert!(read_list(&path.with_extension("missing")).is_empty());
    }

    #[test]
    fn an_append_after_a_torn_line_starts_a_line_of_its_own() {
        let path = scratch("torn");
        std::fs::write(&path, format!("{}\n15 3 3", line(&w(1)))).unwrap();
        append_to(&path, &(line(&w(2)) + "\n")).unwrap();
        assert_eq!(read_list(&path), [w(1), w(2)]);
        // Control: a whole list gets no empty line.
        std::fs::write(&path, line(&w(1)) + "\n").unwrap();
        append_to(&path, &(line(&w(2)) + "\n")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            format!("{}\n{}\n", line(&w(1)), line(&w(2)))
        );
    }

    /// What a list written by larpcity/larp #1008 holds reads back for the
    /// order of every run: the title's samplers stay in the title's places.
    #[test]
    fn an_older_list_reads_into_the_title_then_its_others() {
        let path = scratch("older");
        let text: String = [super::super::TITLE[5], w(9), super::super::TITLE[0]]
            .iter()
            .map(|s| line(s) + "\n")
            .collect();
        std::fs::write(&path, text).unwrap();
        let order = super::super::every_run(&read_list(&path));
        assert_eq!(order, [&super::super::TITLE[..], &[w(9)]].concat());
    }
}
