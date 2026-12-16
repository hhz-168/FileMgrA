//! In-memory filename index built from NTFS MFT / USN Journal records.
//!
//! Entries are keyed by NTFS file reference number (FRN) and keep only the
//! parent FRN, name and file attributes. Full paths are reconstructed on
//! demand from the parent chain, which keeps updates O(1) for creates, deletes
//! and renames (no subtree rewriting when a directory is renamed).
//!
//! Layout notes (performance):
//! * Nodes live in a dense `Vec<Option<Node>>` so a query scan walks contiguous
//!   memory instead of chasing a hash table.
//! * Names and their lowercase copies are packed into one contiguous `String`
//!   arena; `Node` stores byte offsets, so scanning does not dereference one
//!   heap pointer per entry.

use crate::protocol::{Kind, MatchMode, SearchHit, SearchQuery, SearchResponse};
use std::collections::HashMap;
use std::time::Instant;

pub const ROOT_FILE_REFERENCE: u64 = 5;
pub const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
pub const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
pub const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// USN_REASON_FILE_DELETE
const USN_REASON_FILE_DELETE: u32 = 0x200;

#[derive(Debug, Clone)]
pub struct Node {
    pub frn: u64,
    pub parent: u64,
    pub attrs: u32,
    name_start: u32,
    name_len: u32,
    lower_start: u32,
    lower_len: u32,
}

impl Node {
    pub fn is_dir(&self) -> bool {
        self.attrs & FILE_ATTRIBUTE_DIRECTORY != 0
    }

    pub fn is_hidden_or_system(&self) -> bool {
        self.attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0
    }
}

#[derive(Debug, Default)]
pub struct VolumeIndex {
    pub drive: char,
    by_frn: HashMap<u64, usize>,
    nodes: Vec<Option<Node>>,
    /// Packed storage: for every node, its name followed by its lowercase copy.
    text: String,
    tombstones: usize,
    /// Bytes in `text` belonging to replaced nodes / freed tombstones.
    waste: usize,
    pub journal_id: u64,
    pub next_usn: i64,
    /// True once the initial MFT enumeration for this volume has finished (or
    /// failed and recorded an error); searches may run against it.
    pub initial_done: bool,
    pub error: Option<String>,
}

impl VolumeIndex {
    pub fn new(drive: char) -> Self {
        Self {
            drive,
            ..Self::default()
        }
    }

    pub fn node_name<'a>(&'a self, node: &Node) -> &'a str {
        &self.text[node.name_start as usize..(node.name_start + node.name_len) as usize]
    }

    pub fn node_lower<'a>(&'a self, node: &Node) -> &'a str {
        &self.text[node.lower_start as usize..(node.lower_start + node.lower_len) as usize]
    }

    fn push_text(&mut self, name: &str, lower: &str) -> Option<(u32, u32, u32, u32)> {
        let needed = name.len() + lower.len();
        if self.text.len() + needed > u32::MAX as usize {
            // Pathological text arena overflow: compact first, give up if it
            // still does not fit (a single >4GB index is out of scope).
            self.compact();
            if self.text.len() + needed > u32::MAX as usize {
                return None;
            }
        }
        let name_start = self.text.len() as u32;
        self.text.push_str(name);
        let lower_start = self.text.len() as u32;
        self.text.push_str(lower);
        Some((
            name_start,
            name.len() as u32,
            lower_start,
            lower.len() as u32,
        ))
    }

    pub fn upsert(&mut self, frn: u64, parent: u64, name: &str, attrs: u32) {
        if name.is_empty() {
            return;
        }
        // The volume root (FRN 5) points to itself and has name ".": store it
        // as an anonymous anchor so path reconstruction stops there.
        let (parent, name) = if parent == frn || frn == ROOT_FILE_REFERENCE {
            (frn, "")
        } else {
            (parent, name)
        };
        let lower_buf;
        let lower: &str = if name.is_empty() {
            ""
        } else {
            lower_buf = name.to_lowercase();
            &lower_buf
        };
        let Some((name_start, name_len, lower_start, lower_len)) = self.push_text(name, lower) else {
            return;
        };
        let node = Node {
            frn,
            parent,
            attrs,
            name_start,
            name_len,
            lower_start,
            lower_len,
        };
        match self.by_frn.get(&frn) {
            Some(&slot) => {
                if let Some(old) = self.nodes[slot].replace(node) {
                    self.waste += (old.name_len + old.lower_len) as usize;
                }
            }
            None => {
                let slot = self.nodes.len();
                self.nodes.push(Some(node));
                self.by_frn.insert(frn, slot);
            }
        }
    }

    pub fn get(&self, frn: u64) -> Option<&Node> {
        let slot = *self.by_frn.get(&frn)?;
        self.nodes.get(slot)?.as_ref()
    }

    pub fn iter_nodes(&self) -> impl Iterator<Item = &Node> {
        self.nodes.iter().filter_map(|n| n.as_ref())
    }

    /// Apply one USN Journal record to the index.
    pub fn apply_usn(&mut self, frn: u64, parent: u64, reason: u32, name: &str, attrs: u32) {
        if reason & USN_REASON_FILE_DELETE != 0 {
            if frn != ROOT_FILE_REFERENCE {
                if let Some(slot) = self.by_frn.remove(&frn) {
                    if let Some(old) = self.nodes[slot].take() {
                        self.tombstones += 1;
                        self.waste += (old.name_len + old.lower_len) as usize;
                    }
                }
            }
        } else {
            self.upsert(frn, parent, name, attrs);
        }
    }

    /// Drop tombstones / dead text bytes and restore a dense layout when it
    /// pays off.
    pub fn maybe_compact(&mut self) {
        let live = self.by_frn.len();
        let too_many_dead_nodes = self.tombstones >= 4096 && self.tombstones >= live / 2;
        let too_much_text_waste =
            self.waste >= 4 * 1024 * 1024 && self.waste >= self.text.len() / 2;
        if too_many_dead_nodes || too_much_text_waste {
            self.compact();
        }
    }

    fn compact(&mut self) {
        let live = self.by_frn.len();
        let old_text = std::mem::take(&mut self.text);
        let mut new_text = String::with_capacity(old_text.len().saturating_sub(self.waste));
        let mut new_nodes: Vec<Option<Node>> = Vec::with_capacity(live);
        let mut new_by_frn: HashMap<u64, usize> = HashMap::with_capacity(live);
        for node in self.nodes.drain(..) {
            let Some(mut node) = node else { continue };
            let name_range = node.name_start as usize..(node.name_start + node.name_len) as usize;
            let lower_range =
                node.lower_start as usize..(node.lower_start + node.lower_len) as usize;
            let name_start = new_text.len() as u32;
            new_text.push_str(&old_text[name_range]);
            let lower_start = new_text.len() as u32;
            new_text.push_str(&old_text[lower_range]);
            node.name_start = name_start;
            node.lower_start = lower_start;
            let slot = new_nodes.len();
            new_by_frn.insert(node.frn, slot);
            new_nodes.push(Some(node));
        }
        self.text = new_text;
        self.nodes = new_nodes;
        self.by_frn = new_by_frn;
        self.tombstones = 0;
        self.waste = 0;
    }

    /// Reconstruct the full path for `frn`, e.g. `C:\Windows\notepad.exe`.
    pub fn full_path(&self, frn: u64) -> String {
        let Some(node) = self.get(frn) else {
            return String::new();
        };
        if node.name_len == 0 {
            return format!("{}:\\", self.drive);
        }
        let mut parts: Vec<&str> = Vec::with_capacity(8);
        let mut cur_frn = frn;
        let mut cur = node;
        // Bounded walk protects against stale/corrupt parent chains.
        for _ in 0..512 {
            if cur.name_len == 0 {
                break;
            }
            parts.push(self.node_name(cur));
            if cur.parent == cur_frn {
                break;
            }
            let Some(parent) = self.get(cur.parent) else {
                // Orphan (parent deleted concurrently / not enumerated): return
                // a best-effort relative path under the drive root.
                break;
            };
            cur_frn = cur.parent;
            cur = parent;
        }
        let extra: usize = parts.iter().map(|p| p.len() + 1).sum();
        let mut out = String::with_capacity(2 + extra);
        out.push(self.drive);
        out.push(':');
        for part in parts.iter().rev() {
            out.push('\\');
            out.push_str(part);
        }
        out
    }

    pub fn entry_count(&self) -> usize {
        self.by_frn.len()
    }
}

/// Wildcard matcher supporting `*` and `?` without allocating per candidate.
/// `pattern` chars and `text` must already be in the same case (both lowercase
/// for case-insensitive queries).
fn wildcard_match_chars(pattern: &[char], text: &str) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);
    while ti < text.len() {
        if pi < pattern.len() {
            let c = text[ti..].chars().next().unwrap();
            if pattern[pi] == '?' || pattern[pi] == c {
                pi += 1;
                ti += c.len_utf8();
                continue;
            } else if pattern[pi] == '*' {
                star = Some(pi);
                mark = ti;
                pi += 1;
                continue;
            }
        }
        if let Some(s) = star {
            pi = s + 1;
            let c = text[mark..].chars().next().unwrap();
            mark += c.len_utf8();
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

enum TextMatcher {
    /// `needle` is already lowercased when `case_sensitive` is false.
    Substring {
        needle: String,
        case_sensitive: bool,
    },
    /// Fast path for patterns like `*.dll`: single leading `*`, no other magic.
    Suffix {
        suffix: String,
        case_sensitive: bool,
    },
    /// Fast path for patterns like `notepad*`: single trailing `*`.
    Prefix {
        prefix: String,
        case_sensitive: bool,
    },
    /// General wildcard pattern; already lowercased when needed.
    Wildcard {
        pattern: Vec<char>,
        case_sensitive: bool,
    },
    Regex(regex::Regex),
}

impl TextMatcher {
    fn new(query: &str, case_sensitive: bool, force_regex: bool) -> Result<Self, String> {
        if force_regex {
            let re = regex::RegexBuilder::new(query)
                .case_insensitive(!case_sensitive)
                .size_limit(16 * 1024 * 1024)
                .build()
                .map_err(|e| format!("無效的正規表示式: {e}"))?;
            return Ok(Self::Regex(re));
        }
        if query.contains('*') || query.contains('?') {
            let pattern = if case_sensitive {
                query.to_string()
            } else {
                query.to_lowercase()
            };
            let magic_count = pattern.chars().filter(|&c| c == '*' || c == '?').count();
            if magic_count == 1 {
                if let Some(suffix) = pattern.strip_prefix('*') {
                    if !suffix.contains('*') && !suffix.contains('?') {
                        return Ok(Self::Suffix {
                            suffix: suffix.to_string(),
                            case_sensitive,
                        });
                    }
                }
                if let Some(prefix) = pattern.strip_suffix('*') {
                    if !prefix.contains('*') && !prefix.contains('?') {
                        return Ok(Self::Prefix {
                            prefix: prefix.to_string(),
                            case_sensitive,
                        });
                    }
                }
            }
            return Ok(Self::Wildcard {
                pattern: pattern.chars().collect(),
                case_sensitive,
            });
        }
        let needle = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        Ok(Self::Substring {
            needle,
            case_sensitive,
        })
    }

    /// `lower` must be the lowercase form of `original` (or `original` itself
    /// when the query is case-sensitive).
    fn matches(&self, lower: &str, original: &str) -> bool {
        match self {
            Self::Substring {
                needle,
                case_sensitive,
            } => {
                if *case_sensitive {
                    original.contains(needle)
                } else {
                    lower.contains(needle)
                }
            }
            Self::Suffix {
                suffix,
                case_sensitive,
            } => {
                let hay = if *case_sensitive { original } else { lower };
                hay.ends_with(suffix.as_str())
            }
            Self::Prefix {
                prefix,
                case_sensitive,
            } => {
                let hay = if *case_sensitive { original } else { lower };
                hay.starts_with(prefix.as_str())
            }
            Self::Wildcard {
                pattern,
                case_sensitive,
            } => {
                let hay = if *case_sensitive { original } else { lower };
                wildcard_match_chars(pattern, hay)
            }
            Self::Regex(re) => re.is_match(original),
        }
    }
}

fn normalize_path_filter(path: &str) -> String {
    let replaced = path.trim().replace('/', "\\");
    let trimmed = replaced.trim_end_matches('\\');
    // Keep bare drive roots usable ("C:\" -> "C:").
    let trimmed = if trimmed.is_empty() { &replaced } else { trimmed };
    trimmed.to_lowercase()
}

fn path_matches_filter(lower_path: &str, filter: &str) -> bool {
    if lower_path == filter {
        return true;
    }
    if let Some(rest) = lower_path.strip_prefix(filter) {
        return rest.starts_with('\\');
    }
    false
}

pub struct SearchAccumulator {
    query: SearchQuery,
    matcher: TextMatcher,
    path_filter: Option<String>,
    drive_filter: Option<char>,
    max_results: usize,
    total: usize,
    results: Vec<SearchHit>,
    started: Instant,
}

impl SearchAccumulator {
    pub fn new(query: &SearchQuery) -> Result<Self, String> {
        let max_results = match query.max_results {
            0 => 1000,
            n => n.min(50_000),
        };
        let matcher = TextMatcher::new(
            &query.query,
            query.case_sensitive,
            query.mode == MatchMode::Regex,
        )?;
        let path_filter = query
            .path
            .as_ref()
            .map(|p| normalize_path_filter(p))
            .filter(|p| !p.is_empty());
        let drive_filter = query
            .drive
            .as_ref()
            .and_then(|d| d.chars().find(|c| c.is_ascii_alphabetic()))
            .map(|c| c.to_ascii_uppercase());
        Ok(Self {
            query: query.clone(),
            matcher,
            path_filter,
            drive_filter,
            max_results,
            total: 0,
            results: Vec::new(),
            started: Instant::now(),
        })
    }

    pub fn scan(&mut self, vol: &VolumeIndex) {
        if let Some(wanted) = self.drive_filter {
            if vol.drive.to_ascii_uppercase() != wanted {
                return;
            }
        }
        let path_mode = self.query.mode == MatchMode::Path;
        let case_sensitive = self.query.case_sensitive;
        for node in vol.iter_nodes() {
            if node.name_len == 0 {
                continue;
            }
            if !self.query.include_hidden && node.is_hidden_or_system() {
                continue;
            }
            match self.query.kind {
                Kind::Dir if !node.is_dir() => continue,
                Kind::File if node.is_dir() => continue,
                _ => {}
            }
            let name = vol.node_name(node);
            if !path_mode && !self.matcher.matches(vol.node_lower(node), name) {
                continue;
            }

            let needs_path = path_mode || self.path_filter.is_some();
            let path = if needs_path {
                Some(vol.full_path(node.frn))
            } else {
                None
            };

            if let Some(path) = &path {
                if path_mode {
                    let lower_path = if case_sensitive {
                        String::new()
                    } else {
                        path.to_lowercase()
                    };
                    let hay = if case_sensitive {
                        path.as_str()
                    } else {
                        lower_path.as_str()
                    };
                    if !self.matcher.matches(hay, path) {
                        continue;
                    }
                }
                if let Some(filter) = &self.path_filter {
                    let lower_path = if case_sensitive {
                        String::new()
                    } else {
                        path.to_lowercase()
                    };
                    let hay = if case_sensitive {
                        path.as_str()
                    } else {
                        lower_path.as_str()
                    };
                    if !path_matches_filter(hay, filter) {
                        continue;
                    }
                }
            }

            self.total += 1;
            if self.results.len() < self.max_results {
                let path = match path {
                    Some(p) => p,
                    None => vol.full_path(node.frn),
                };
                self.results.push(SearchHit {
                    path,
                    name: name.to_string(),
                    is_dir: node.is_dir(),
                    attributes: node.attrs,
                    drive: vol.drive.to_string(),
                });
            }
        }
    }

    pub fn finish(mut self) -> SearchResponse {
        self.results
            .sort_by(|a, b| a.path.to_lowercase().cmp(&b.path.to_lowercase()));
        let returned = self.results.len();
        SearchResponse {
            total: self.total,
            returned,
            truncated: self.total > returned,
            elapsed_ms: self.started.elapsed().as_millis() as u64,
            results: self.results,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_volume() -> VolumeIndex {
        let mut v = VolumeIndex::new('C');
        v.upsert(ROOT_FILE_REFERENCE, ROOT_FILE_REFERENCE, ".", FILE_ATTRIBUTE_DIRECTORY);
        v.upsert(100, ROOT_FILE_REFERENCE, "Windows", FILE_ATTRIBUTE_DIRECTORY);
        v.upsert(101, 100, "System32", FILE_ATTRIBUTE_DIRECTORY);
        v.upsert(102, 101, "notepad.exe", 0x80);
        v.upsert(103, 101, "Kernel32.dll", FILE_ATTRIBUTE_HIDDEN | 0x80);
        v.upsert(104, ROOT_FILE_REFERENCE, "Users", FILE_ATTRIBUTE_DIRECTORY);
        v.upsert(105, 104, "Alice", FILE_ATTRIBUTE_DIRECTORY);
        v.upsert(106, 105, "notes.txt", 0x80);
        v
    }

    fn search(v: &VolumeIndex, q: SearchQuery) -> SearchResponse {
        let mut acc = SearchAccumulator::new(&q).unwrap();
        acc.scan(v);
        acc.finish()
    }

    #[test]
    fn builds_paths_from_parent_chain() {
        let v = sample_volume();
        assert_eq!(v.full_path(102), r"C:\Windows\System32\notepad.exe");
        assert_eq!(v.full_path(106), r"C:\Users\Alice\notes.txt");
        assert_eq!(v.full_path(ROOT_FILE_REFERENCE), r"C:\");
    }

    #[test]
    fn name_substring_case_insensitive_and_wildcards() {
        let v = sample_volume();
        let r = search(
            &v,
            SearchQuery {
                query: "NOTEPAD".into(),
                ..Default::default()
            },
        );
        assert_eq!(r.total, 1);
        assert_eq!(r.results[0].path, r"C:\Windows\System32\notepad.exe");

        let r = search(
            &v,
            SearchQuery {
                query: "*.dll".into(),
                ..Default::default()
            },
        );
        assert_eq!(r.total, 0, "hidden/system files are filtered by default");

        let r = search(
            &v,
            SearchQuery {
                query: "*.dll".into(),
                include_hidden: true,
                ..Default::default()
            },
        );
        assert_eq!(r.total, 1);
        assert_eq!(r.results[0].name, "Kernel32.dll");

        let r = search(
            &v,
            SearchQuery {
                query: "NOTEPAD".into(),
                case_sensitive: true,
                ..Default::default()
            },
        );
        assert_eq!(r.total, 0);
    }

    #[test]
    fn path_mode_and_path_filter() {
        let v = sample_volume();
        let r = search(
            &v,
            SearchQuery {
                query: r"users\alice".into(),
                mode: MatchMode::Path,
                ..Default::default()
            },
        );
        // Matches both the "Alice" directory and its child notes.txt.
        assert_eq!(r.total, 2);
        assert!(r.results.iter().any(|h| h.name == "notes.txt"));

        // "C:\User" must not match "C:\Users".
        let r = search(
            &v,
            SearchQuery {
                query: "a".into(),
                path: Some(r"C:\User".into()),
                include_hidden: true,
                ..Default::default()
            },
        );
        assert_eq!(r.total, 0);

        let r = search(
            &v,
            SearchQuery {
                query: "".into(),
                path: Some(r"C:\Users\Alice".into()),
                include_hidden: true,
                ..Default::default()
            },
        );
        // The directory itself and its child both live under the filter.
        assert_eq!(r.total, 2);
        assert!(r
            .results
            .iter()
            .any(|h| h.path == r"C:\Users\Alice\notes.txt"));
    }

    #[test]
    fn regex_kind_drive_and_limits() {
        let v = sample_volume();
        let r = search(
            &v,
            SearchQuery {
                query: r"^not.*\.exe$".into(),
                mode: MatchMode::Regex,
                kind: Kind::File,
                include_hidden: true,
                ..Default::default()
            },
        );
        assert_eq!(r.total, 1);

        let r = search(
            &v,
            SearchQuery {
                query: "".into(),
                kind: Kind::Dir,
                include_hidden: true,
                drive: Some("D".into()),
                ..Default::default()
            },
        );
        assert_eq!(r.total, 0);

        let r = search(
            &v,
            SearchQuery {
                query: "".into(),
                include_hidden: true,
                max_results: 2,
                ..Default::default()
            },
        );
        assert_eq!(r.returned, 2);
        assert!(r.truncated);
        assert_eq!(r.total, 7);
    }

    #[test]
    fn usn_updates_apply_create_rename_delete() {
        let mut v = sample_volume();
        // create
        v.apply_usn(200, 105, 0x100, "new.txt", 0x80);
        assert_eq!(v.full_path(200), r"C:\Users\Alice\new.txt");
        // rename new name
        v.apply_usn(200, 105, 0x2000, "renamed.txt", 0x80);
        assert_eq!(v.full_path(200), r"C:\Users\Alice\renamed.txt");
        // directory rename only changes the directory node itself
        v.apply_usn(105, 104, 0x2000, "Bob", FILE_ATTRIBUTE_DIRECTORY);
        assert_eq!(v.full_path(200), r"C:\Users\Bob\renamed.txt");
        // delete
        v.apply_usn(200, 105, USN_REASON_FILE_DELETE, "renamed.txt", 0x80);
        assert!(v.full_path(200).is_empty());
    }

    #[test]
    fn compaction_preserves_index() {
        let mut v = sample_volume();
        // Force enough churn to trigger tombstone/waste compaction paths.
        for i in 0..5000u64 {
            let frn = 10_000 + i;
            v.apply_usn(frn, 105, 0x100, &format!("temp_{i}.tmp"), 0x80);
        }
        for i in 0..4500u64 {
            v.apply_usn(10_000 + i, 105, USN_REASON_FILE_DELETE, "x", 0x80);
        }
        v.maybe_compact();
        assert_eq!(v.entry_count(), 8 + 500);
        assert_eq!(v.full_path(106), r"C:\Users\Alice\notes.txt");
        assert_eq!(v.full_path(14_999), r"C:\Users\Alice\temp_4999.tmp");
        assert!(v.get(10_000).is_none());
        // Rename after compaction still works.
        v.apply_usn(14_999, 105, 0x2000, "kept.txt", 0x80);
        assert_eq!(v.full_path(14_999), r"C:\Users\Alice\kept.txt");
    }

    #[test]
    fn wildcard_matcher_edge_cases() {
        let m = |p: &str| TextMatcher::new(p, false, false).unwrap();
        assert!(m("*.rs").matches("main.rs", "main.rs"));
        assert!(!m("*.rs").matches("main.rsx", "main.rsx"));
        assert!(m("note*").matches("notepad.exe", "notepad.exe"));
        assert!(!m("note*").matches("anotepad", "anotepad"));
        assert!(m("a?c").matches("abc", "abc"));
        assert!(!m("a?c").matches("ac", "ac"));
        // '?' consumes one Unicode scalar, not one byte.
        let unicode = TextMatcher::new("a?c", false, false).unwrap();
        assert!(unicode.matches("a目c", "a目c"));
        assert!(m("*a*b*").matches("xxaxxbxx", "xxaxxbxx"));
        assert!(m("").matches("", ""));
        assert!(!m("?").matches("", ""));
    }
}
