//! Document model, fast line indexing, UTF-8 loading, and atomic saving for `txtpad`.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;

use crate::settings::atomic_write_file;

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
    /// Whether line index needs rebuilding after buffer mutations.
    line_index_dirty: bool,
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
            line_index_dirty: false,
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
            line_index_dirty: false,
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
    }

    /// Rebuild `line_starts` if the buffer was modified since the last scan.
    pub fn ensure_line_index(&mut self) {
        if self.line_index_dirty {
            self.line_starts = compute_line_starts(&self.content);
            self.line_index_dirty = false;
        }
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
        self.line_index_dirty = false;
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
}
