//! The orchestrator's memory: one Markdown bullet per fact in a file the user can also edit.
//! Lines that are not entries are the user's own and stay as they are.

use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};

pub const CAP: usize = 4096;

#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    Add(String),
    /// Entries are numbered from 1, in file order.
    Set(usize, String),
    Remove(usize),
}

#[derive(Debug)]
pub struct Change {
    pub text: String,
    pub old: Option<String>,
    pub new: Option<String>,
}

pub fn path() -> Option<PathBuf> {
    Some(super::home_dir()?.join("memory.md"))
}

/// Empty when there is no file yet. Any other failure is an error, so it is never overwritten.
pub fn read(path: &Path) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("could not read {}: {e}", path.display())),
    }
}

pub fn write(path: &Path, text: &str) -> Result<(), String> {
    let temp = path.with_extension("md.tmp");
    path.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temp, text))
        .and_then(|()| std::fs::rename(&temp, path))
        .map_err(|e| format!("could not write {}: {e}", path.display()))
}

pub fn create_if_missing(path: &Path) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    write(path, "")
}

fn entries_at(text: &str) -> Vec<(Range<usize>, String)> {
    let mut found: Vec<(Range<usize>, String)> = Vec::new();
    let mut start = 0;
    let mut open = false;
    for line in text.split_inclusive('\n') {
        let end = start + line.len();
        let body = line.trim_start_matches('\u{feff}').trim_end();
        if let Some(fact) = body.strip_prefix("- ").or_else(|| body.strip_prefix("* ")) {
            found.push((start..end, fact.trim().to_string()));
            open = true;
        } else if open && body.starts_with([' ', '\t']) {
            if let Some((range, fact)) = found.last_mut() {
                range.end = end;
                fact.push(' ');
                fact.push_str(body.trim_start());
            }
        } else {
            open = false;
        }
        start = end;
    }
    found
}

pub fn entries(text: &str) -> Vec<String> {
    entries_at(text).into_iter().map(|(_, fact)| fact).collect()
}

fn one_line(text: &str) -> Result<String, String> {
    let printable: String = text
        .chars()
        .filter(|c| c.is_whitespace() || !c.is_control())
        .collect();
    let line = printable.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.is_empty() {
        return Err("the entry is empty".into());
    }
    Ok(line)
}

pub fn change(current: &str, edit: &Edit) -> Result<Change, String> {
    let found = entries_at(current);
    let at = |n: usize| {
        n.checked_sub(1)
            .and_then(|i| found.get(i))
            .ok_or_else(|| format!("no memory entry {n}; see `agentory app memory list`"))
    };
    let mut text = current.to_string();
    let (old, new) = match edit {
        Edit::Add(fact) => {
            let fact = one_line(fact)?;
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&format!("- {fact}\n"));
            (None, Some(fact))
        }
        Edit::Set(n, fact) => {
            let (range, old) = at(*n)?;
            let fact = one_line(fact)?;
            text.replace_range(range.clone(), &format!("- {fact}\n"));
            (Some(old.clone()), Some(fact))
        }
        Edit::Remove(n) => {
            let (range, old) = at(*n)?;
            text.replace_range(range.clone(), "");
            (Some(old.clone()), None)
        }
    };
    if new.is_some() && text.len() > CAP {
        return Err(format!(
            "the memory is limited to {CAP} bytes and this would make it {}; replace or remove an \
             entry first",
            text.len()
        ));
    }
    Ok(Change { text, old, new })
}

/// What of the memory reaches the prompt, and whether anything was left out. Cuts between lines,
/// so half a fact is not read as a whole one.
pub fn injected(text: &str) -> (&str, bool) {
    if text.len() <= CAP {
        return (text, false);
    }
    let head = &text[..text.floor_char_boundary(CAP)];
    let end = head.rfind('\n').map_or(head.len(), |i| i + 1);
    (&head[..end], true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_reduced_to_one_line() {
        let change = change(
            "",
            &Edit::Add(" api means\r\n- the\x1b\u{2028}backend ".into()),
        );
        assert_eq!(change.unwrap().text, "- api means - the backend\n");
        assert!(super::change("", &Edit::Add("\n\x07".into())).is_err());
    }

    #[test]
    fn edits_touch_only_their_entry() {
        let file = "# Mine\n\n- one\n  more of one\n* two\nnote";
        assert_eq!(entries(file), ["one more of one", "two"]);
        assert_eq!(
            change(file, &Edit::Set(1, "uno".into())).unwrap().text,
            "# Mine\n\n- uno\n* two\nnote"
        );
        assert_eq!(
            change(file, &Edit::Remove(2)).unwrap().text,
            "# Mine\n\n- one\n  more of one\nnote"
        );
        assert_eq!(
            change(file, &Edit::Add("three".into())).unwrap().text,
            format!("{file}\n- three\n")
        );
        assert!(change(file, &Edit::Remove(0)).is_err());
        assert!(change(file, &Edit::Remove(3)).is_err());
    }

    #[test]
    fn the_cap_refuses_an_oversized_write() {
        let full = format!("- {}\n", "a".repeat(CAP - 3));
        assert_eq!(full.len(), CAP);
        assert!(change(&full, &Edit::Add("b".into())).is_err());
        assert!(change(&full, &Edit::Set(1, "a".repeat(CAP))).is_err());
        assert!(change(&full, &Edit::Set(1, "b".into())).is_ok());
        let oversized = format!("{full}{full}");
        assert!(change(&oversized, &Edit::Remove(1)).is_ok());
    }

    #[test]
    fn an_oversized_file_is_cut_between_lines() {
        assert_eq!(injected("- a\n"), ("- a\n", false));
        let file = format!("- a\n- {}\n", "é".repeat(CAP));
        assert_eq!(injected(&file), ("- a\n", true));
        let (head, cut) = injected(&file[4..]);
        assert!(cut && !head.is_empty() && head.len() <= CAP);
    }

    #[test]
    fn a_missing_file_is_empty_and_a_write_creates_it() {
        let dir = std::env::temp_dir().join(format!("agentory-memory-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("memory.md");
        assert_eq!(read(&file).unwrap(), "");
        create_if_missing(&file).unwrap();
        write(&file, "- a\n").unwrap();
        create_if_missing(&file).unwrap();
        assert_eq!(read(&file).unwrap(), "- a\n");
        std::fs::write(&file, [0xff]).unwrap();
        assert!(read(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
