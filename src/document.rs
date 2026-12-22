//! Document model, fast line indexing, UTF-8 loading, and atomic saving for `txtpad`.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::settings::atomic_write_file;

/// Cached word and character counts for a document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocStats {
    pub words: usize,
    pub chars: usize,
}

/// Byte threshold above which files default to virtualized read-only rendering
/// unless the user explicitly unlocks editing.
pub const LARGE_FILE_BYTES: usize = 512 * 1024;

/// A single open tab document.
#[derive(Debug, Clone)]
pub struct Document {
    /// Stable per-tab widget identifier seed.
    pub id: u64,
    /// Backing file path on disk, or `None` for unsaved untitled buffers.
    pub path: Option<PathBuf>,
    /// Canonicalized file path used to deduplicate tabs.
    pub canonical_path: Option<PathBuf>,
    /// Display name for untitled tabs (e.g. `"Untitled"`).
    pub untitled_title: String,
    /// Full UTF-8 text buffer.
    pub content: String,
    /// Precomputed byte start offset for each line (kept fresh for virtualized view & counts).
    pub line_starts: Vec<usize>,
    /// Whether the buffer contains unsaved edits.
    pub dirty: bool,
    /// Whether the tab is currently editable.
    pub editing: bool,
    /// Whether the file contained invalid UTF-8 bytes decoded with lossy replacement.
    pub lossy_utf8: bool,
    /// True when the backing file changed on disk while this tab had unsaved edits.
    pub external_change_pending: bool,
    /// Monotonic revision counter bumped whenever buffer contents change.
    pub content_rev: u64,
    /// Whether line index needs rebuilding after buffer mutations.
    line_index_dirty: bool,
    /// Cached word/character counts.
    stats: DocStats,
    /// Whether `stats` needs recomputing after buffer mutations.
    stats_dirty: bool,
}

impl Document {
    /// Create a new empty untitled document opened in Edit mode.
    pub fn new_untitled(id: u64, index: usize) -> Self {
        let untitled_title = if index <= 1 {
            "Untitled".to_owned()
        } else {
            format!("Untitled {index}")
        };
        Self {
            id,
            path: None,
            canonical_path: None,
            untitled_title,
            content: String::new(),
            line_starts: vec![0],
            dirty: false,
            editing: true,
            lossy_utf8: false,
            external_change_pending: false,
            content_rev: 0,
            line_index_dirty: false,
            stats: DocStats::default(),
            stats_dirty: false,
        }
    }

    /// Load a document from disk, falling back to lossy UTF-8 if needed.
    pub fn from_path(id: u64, path: PathBuf) -> anyhow::Result<Self> {
        let bytes =
            fs::read(&path).with_context(|| format!("Failed to read {}", path.display()))?;
        let (content, lossy_utf8) = decode_text_bytes(bytes);
        let line_starts = compute_line_starts(&content);
        let canonical_path = fs::canonicalize(&path).ok();
        let is_large = content.len() > LARGE_FILE_BYTES;
        Ok(Self {
            id,
            path: Some(path),
            canonical_path,
            untitled_title: String::new(),
            content,
            line_starts,
            dirty: false,
            editing: !is_large,
            lossy_utf8,
            external_change_pending: false,
            content_rev: 0,
            line_index_dirty: false,
            stats: DocStats::default(),
            stats_dirty: true,
        })
    }

    /// Short filename for tab labels.
    pub fn title(&self) -> &str {
        match &self.path {
            Some(path) => path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("Untitled"),
            None => &self.untitled_title,
        }
    }

    /// Returns true if the buffer exceeds `LARGE_FILE_BYTES`.
    pub fn is_large(&self) -> bool {
        self.content.len() > LARGE_FILE_BYTES
    }

    /// Returns true when the virtualized `show_rows` renderer should be used.
    pub fn use_virtualized_view(&self) -> bool {
        self.is_large() && !self.editing
    }

    /// Mark the text buffer as mutated by user editing.
    pub fn mark_edited(&mut self) {
        self.dirty = true;
        self.line_index_dirty = true;
        self.stats_dirty = true;
        self.content_rev = self.content_rev.wrapping_add(1);
    }

    /// Rebuild `line_starts` if the buffer was modified since the last scan.
    pub fn ensure_line_index(&mut self) {
        if self.line_index_dirty {
            self.line_starts = compute_line_starts(&self.content);
            self.line_index_dirty = false;
        }
    }

    /// Recompute word and character counts if the buffer was modified.
    pub fn ensure_stats(&mut self) -> DocStats {
        if self.stats_dirty {
            self.stats = DocStats {
                words: self.content.split_whitespace().count(),
                chars: self.content.chars().count(),
            };
            self.stats_dirty = false;
        }
        self.stats
    }

    /// Number of logical lines in the document (always at least 1).
    pub fn line_count(&mut self) -> usize {
        self.ensure_line_index();
        self.line_starts.len()
    }

    /// Borrow a single line slice (without trailing `\n` or `\r`) by 0-based index.
    pub fn line_slice(&self, index: usize) -> &str {
        let Some(&start) = self.line_starts.get(index) else {
            return "";
        };
        let end = self
            .line_starts
            .get(index + 1)
            .copied()
            .unwrap_or(self.content.len());
        let raw = &self.content[start..end];
        raw.trim_end_matches(['\n', '\r'])
    }

    /// Reload contents from disk, clearing dirty and external-change flags.
    pub fn reload_from_disk(&mut self) -> anyhow::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let bytes =
            fs::read(path).with_context(|| format!("Failed to reload {}", path.display()))?;
        let (content, lossy_utf8) = decode_text_bytes(bytes);
        self.content = content;
        self.line_starts = compute_line_starts(&self.content);
        self.lossy_utf8 = lossy_utf8;
        self.dirty = false;
        self.external_change_pending = false;
        self.content_rev = self.content_rev.wrapping_add(1);
        self.line_index_dirty = false;
        self.stats_dirty = true;
        Ok(())
    }

    /// Atomically write the buffer to `target` and update metadata.
    pub fn save_to(&mut self, target: &Path) -> anyhow::Result<()> {
        atomic_write_file(target, self.content.as_bytes())
            .with_context(|| format!("Failed to save {}", target.display()))?;
        self.path = Some(target.to_path_buf());
        self.canonical_path = fs::canonicalize(target).ok();
        self.dirty = false;
        self.lossy_utf8 = false;
        self.external_change_pending = false;
        Ok(())
    }

    /// Returns the parent directory to watch for external edits, preferring the
    /// canonical target path so symlinks and bare relative paths are watched correctly.
    pub fn watch_dir(&self) -> Option<&Path> {
        let target = self.canonical_path.as_deref().or(self.path.as_deref())?;
        target.parent().filter(|p| !p.as_os_str().is_empty())
    }

    /// Returns whether this tab matches `candidate` via canonical path or literal path.
    pub fn matches_path(&self, candidate: &Path, candidate_canon: Option<&Path>) -> bool {
        if let (Some(a), Some(b)) = (self.canonical_path.as_deref(), candidate_canon) {
            return a == b;
        }
        self.path.as_deref() == Some(candidate)
    }
}

/// Decode raw bytes as UTF-8, falling back to lossy replacement when invalid bytes occur.
pub fn decode_text_bytes(bytes: Vec<u8>) -> (String, bool) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, false),
        Err(err) => (String::from_utf8_lossy(err.as_bytes()).into_owned(), true),
    }
}

/// Compute byte start offsets for every line in `text` (at least `[0]`).
pub fn compute_line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    for (idx, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            starts.push(idx + 1);
        }
    }
    starts
}

/// Format a byte count into a short human-readable string.
pub fn format_byte_size(bytes: usize) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / KB)
    } else {
        format!("{:.1} MB", bytes as f64 / MB)
    }
}

/// Find all non-overlapping byte ranges matching `needle` in `haystack`.
pub fn find_all_matches(haystack: &str, needle: &str, case_sensitive: bool) -> Vec<Range<usize>> {
    if needle.is_empty() || haystack.is_empty() {
        return Vec::new();
    }
    let mut matches = Vec::new();
    if case_sensitive {
        let mut start = 0;
        while start <= haystack.len() {
            let Some(rel) = haystack[start..].find(needle) else {
                break;
            };
            let abs = start + rel;
            let end = abs + needle.len();
            matches.push(abs..end);
            start = end;
        }
        return matches;
    }

    // Fast path for ASCII text and needle.
    if haystack.is_ascii() && needle.is_ascii() {
        let h = haystack.as_bytes();
        let n = needle.as_bytes();
        if n.len() > h.len() {
            return matches;
        }
        let mut i = 0;
        while i + n.len() <= h.len() {
            if h[i..i + n.len()].eq_ignore_ascii_case(n) {
                matches.push(i..i + n.len());
                i += n.len();
            } else {
                i += 1;
            }
        }
        return matches;
    }

    // General UTF-8 case-insensitive match preserving exact byte ranges in `haystack`.
    let needle_lower: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    if needle_lower.is_empty() {
        return matches;
    }
    let mut search_from = 0;
    while search_from < haystack.len() {
        let mut found_end = None;
        let mut chars = haystack[search_from..].char_indices();
        let mut matched = 0;
        'scan: while matched < needle_lower.len() {
            let Some((rel_idx, ch)) = chars.next() else {
                break;
            };
            for lc in ch.to_lowercase() {
                if matched < needle_lower.len() && lc == needle_lower[matched] {
                    matched += 1;
                } else {
                    break 'scan;
                }
            }
            if matched == needle_lower.len() {
                found_end = Some(search_from + rel_idx + ch.len_utf8());
            }
        }
        if let Some(end) = found_end {
            matches.push(search_from..end);
            search_from = end;
        } else if let Some(ch) = haystack[search_from..].chars().next() {
            search_from += ch.len_utf8();
        } else {
            break;
        }
    }
    matches
}

/// Replace all non-overlapping occurrences of `needle` with `replacement`.
/// Returns the new string and the number of replacements performed.
pub fn replace_all_matches(
    haystack: &str,
    needle: &str,
    replacement: &str,
    case_sensitive: bool,
) -> (String, usize) {
    let matches = find_all_matches(haystack, needle, case_sensitive);
    if matches.is_empty() {
        return (haystack.to_owned(), 0);
    }
    let count = matches.len();
    let mut out = String::with_capacity(haystack.len());
    let mut cursor = 0;
    for range in matches {
        out.push_str(&haystack[cursor..range.start]);
        out.push_str(replacement);
        cursor = range.end;
    }
    out.push_str(&haystack[cursor..]);
    (out, count)
}

/// Convert a byte offset in `text` (snapped down to a UTF-8 char boundary) to a char index.
pub fn byte_offset_to_char_index(text: &str, byte_offset: usize) -> usize {
    let mut clamped = byte_offset.min(text.len());
    while clamped > 0 && !text.is_char_boundary(clamped) {
        clamped -= 1;
    }
    text[..clamped].chars().count()
}

/// Convert a `TextEdit` character index into a 1-based `(line, col)` tuple.
pub fn char_index_to_line_col(
    line_starts: &[usize],
    text: &str,
    char_idx: usize,
) -> (usize, usize) {
    let byte_off = text
        .char_indices()
        .nth(char_idx)
        .map_or(text.len(), |(idx, _)| idx);
    let line_idx = line_starts
        .partition_point(|&start| start <= byte_off)
        .saturating_sub(1);
    let line_start = line_starts.get(line_idx).copied().unwrap_or(0);
    let col = text[line_start..byte_off].chars().count() + 1;
    (line_idx + 1, col)
}

/// Return the character index at the start of a 1-based line number (clamped to valid range).
pub fn line_start_char_index(line_starts: &[usize], text: &str, line_1based: usize) -> usize {
    if line_starts.is_empty() {
        return 0;
    }
    let idx = line_1based.clamp(1, line_starts.len()) - 1;
    let byte_start = line_starts[idx];
    byte_offset_to_char_index(text, byte_start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn compute_line_starts_and_slices_handle_crlf_and_trailing_newline() {
        let text = "alpha\r\nbeta\ngamma\n";
        let mut doc = Document::new_untitled(1, 1);
        doc.content = text.to_owned();
        doc.line_starts = compute_line_starts(&doc.content);
        assert_eq!(doc.line_count(), 4);
        assert_eq!(doc.line_slice(0), "alpha");
        assert_eq!(doc.line_slice(1), "beta");
        assert_eq!(doc.line_slice(2), "gamma");
        assert_eq!(doc.line_slice(3), "");
    }

    #[test]
    fn decode_text_bytes_detects_lossy_utf8() {
        let (ok_text, ok_lossy) = decode_text_bytes(b"hello".to_vec());
        assert_eq!(ok_text, "hello");
        assert!(!ok_lossy);

        let (bad_text, bad_lossy) = decode_text_bytes(vec![b'a', 0xff, b'b']);
        assert!(bad_lossy);
        assert!(bad_text.contains('\u{FFFD}'));
    }

    #[test]
    fn save_reload_and_dedup_roundtrip() {
        let dir = env::temp_dir().join(format!("txtpad_doc_test_{}", std::process::id()));
        let file = dir.join("note.txt");
        let mut doc = Document::new_untitled(1, 1);
        doc.content = "line 1\nline 2".to_owned();
        doc.mark_edited();
        doc.save_to(&file).expect("save_to should succeed");
        assert!(!doc.dirty);
        assert_eq!(doc.title(), "note.txt");

        let canon = fs::canonicalize(&file).ok();
        assert!(doc.matches_path(&file, canon.as_deref()));

        doc.content = "modified".to_owned();
        doc.mark_edited();
        assert!(doc.dirty);
        doc.reload_from_disk().expect("reload should succeed");
        assert!(!doc.dirty);
        assert_eq!(doc.content, "line 1\nline 2");
        assert_eq!(doc.line_count(), 2);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_byte_size_scales_units() {
        assert_eq!(format_byte_size(512), "512 B");
        assert_eq!(format_byte_size(2048), "2.0 KB");
        assert_eq!(format_byte_size(3 * 1024 * 1024), "3.0 MB");
    }

    #[test]
    fn from_path_sets_canonical_watch_dir_and_large_threshold() {
        let dir = env::temp_dir().join(format!("txtpad_from_path_{}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");

        let small = dir.join("small.txt");
        fs::write(&small, "hello\nworld").expect("write small file");
        let doc = Document::from_path(1, small.clone()).expect("load small");
        assert!(doc.editing);
        assert!(!doc.use_virtualized_view());
        assert_eq!(doc.watch_dir(), fs::canonicalize(&dir).ok().as_deref());

        let large = dir.join("large.txt");
        fs::write(&large, vec![b'a'; LARGE_FILE_BYTES + 1]).expect("write large file");
        let large_doc = Document::from_path(2, large).expect("load large");
        assert!(!large_doc.editing);
        assert!(large_doc.use_virtualized_view());

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn watch_dir_follows_symlink_target_parent() {
        let root = env::temp_dir().join(format!("txtpad_sym_watch_{}", std::process::id()));
        let dir_a = root.join("target_dir");
        let dir_b = root.join("link_dir");
        fs::create_dir_all(&dir_a).expect("create target_dir");
        fs::create_dir_all(&dir_b).expect("create link_dir");
        let real_file = dir_a.join("note.txt");
        fs::write(&real_file, "abc").expect("write real file");
        let link = dir_b.join("note_link");
        std::os::unix::fs::symlink(&real_file, &link).expect("create symlink");

        let doc = Document::from_path(1, link).expect("load symlink");
        assert_eq!(doc.watch_dir(), fs::canonicalize(&dir_a).ok().as_deref());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn find_and_replace_helpers_handle_case_and_unicode() {
        let text = "Hello hello HELLO café CAFÉ";
        let cs = find_all_matches(text, "hello", true);
        assert_eq!(cs.len(), 1);
        assert_eq!(&text[cs[0].clone()], "hello");

        let ci = find_all_matches(text, "hello", false);
        assert_eq!(ci.len(), 3);
        assert_eq!(&text[ci[0].clone()], "Hello");
        assert_eq!(&text[ci[1].clone()], "hello");
        assert_eq!(&text[ci[2].clone()], "HELLO");

        let uni = find_all_matches(text, "café", false);
        assert_eq!(uni.len(), 2);
        assert_eq!(&text[uni[0].clone()], "café");
        assert_eq!(&text[uni[1].clone()], "CAFÉ");

        let (replaced, count) = replace_all_matches("aa bb aa", "aa", "zz", true);
        assert_eq!(replaced, "zz bb zz");
        assert_eq!(count, 2);

        assert!(find_all_matches("abc", "", false).is_empty());
        assert_eq!(
            replace_all_matches("abc", "", "x", false),
            ("abc".to_owned(), 0)
        );
    }

    #[test]
    fn line_col_and_stats_helpers_handle_utf8() {
        let mut doc = Document::new_untitled(1, 1);
        doc.content = "one two\ncafé ok\nend".to_owned();
        doc.mark_edited();
        doc.ensure_line_index();

        let stats = doc.ensure_stats();
        assert_eq!(stats.words, 5);
        assert_eq!(stats.chars, doc.content.chars().count());

        assert_eq!(
            char_index_to_line_col(&doc.line_starts, &doc.content, 0),
            (1, 1)
        );
        assert_eq!(
            char_index_to_line_col(&doc.line_starts, &doc.content, 8),
            (2, 1)
        );
        assert_eq!(
            char_index_to_line_col(&doc.line_starts, &doc.content, 12),
            (2, 5)
        );

        assert_eq!(line_start_char_index(&doc.line_starts, &doc.content, 1), 0);
        assert_eq!(line_start_char_index(&doc.line_starts, &doc.content, 2), 8);
        assert_eq!(
            line_start_char_index(&doc.line_starts, &doc.content, 99),
            16
        );
    }
}
