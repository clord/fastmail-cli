//! Local mail classifier: a pretrained embedding model plus a linear head
//! trained on mail the user has already filed. The mailbox a message sits in is
//! its label, so correcting the classifier means moving a message and retraining.
//!
//! Nothing here is account-specific. Labels, weights and the embedding cache
//! live in files outside the source tree.

pub mod embed;
pub mod head;

use crate::models::{Email, Mailbox};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_EMBED_MODEL: &str = "BAAI/bge-small-en-v1.5";
/// Buckets for hashed sender/recipient features, appended to the embedding.
pub const HASH_DIM: usize = 2048;
/// Mailbox roles that are never labels and never move destinations.
const FORBIDDEN_ROLES: &[&str] = &["inbox", "drafts", "sent", "trash", "junk"];

/// A trained classifier, as stored on disk.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelFile {
    pub version: u32,
    pub embed_model: String,
    pub embed_dim: usize,
    pub hash_dim: usize,
    pub labels: Vec<Label>,
    /// Row-major `[feature_dim, labels.len()]` f32, little-endian, base64.
    pub weights: String,
    /// `[labels.len()]` f32, little-endian, base64.
    pub bias: String,
    /// Logits are divided by this before softmax (fitted on held-out mail).
    pub temperature: f32,
    pub trained_at: String,
    pub eval: serde_json::Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub mailbox_id: String,
    pub path: String,
    pub examples: usize,
}

impl ModelFile {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path).map_err(|e| {
            anyhow::anyhow!(
                "Cannot read classifier model {}: {e}. Run `classify train` first.",
                path.display()
            )
        })?;
        let model: ModelFile = serde_json::from_str(&text)?;
        if model.version != 1 {
            anyhow::bail!("Unsupported classifier model version {}", model.version);
        }
        Ok(model)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Write then rename, so a reader never sees a half-written model.
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn feature_dim(&self) -> usize {
        self.embed_dim + self.hash_dim
    }
}

pub fn encode_f32(values: &[f32]) -> String {
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn decode_f32(text: &str) -> anyhow::Result<Vec<f32>> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(text)?;
    if bytes.len() % 4 != 0 {
        anyhow::bail!("Corrupt f32 block: {} bytes", bytes.len());
    }
    Ok(bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect())
}

/// Directory for downloaded embedding models and the embedding cache.
/// `FASTMAIL_CLI_CACHE` overrides the platform cache dir.
pub fn cache_dir() -> anyhow::Result<PathBuf> {
    if let Ok(dir) = std::env::var("FASTMAIL_CLI_CACHE")
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir));
    }
    Ok(dirs::cache_dir()
        .ok_or_else(|| anyhow::anyhow!("Could not find a cache directory"))?
        .join("fastmail-cli"))
}

pub fn default_model_path() -> anyhow::Result<PathBuf> {
    Ok(dirs::home_dir()
        .ok_or_else(|| anyhow::anyhow!("Could not find home directory"))?
        .join(".config")
        .join("fastmail-cli")
        .join("classify.json"))
}

/// Current UTC time, `YYYY-MM-DDTHH:MM:SSZ`.
pub fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let (y, m, d) = crate::caldav::civil_from_days((secs / 86_400) as i64);
    let rem = secs % 86_400;
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// The text the embedding model reads. Built from fields the search listing
/// already returns, so training on thousands of messages needs no body fetches.
pub fn email_text(email: &Email) -> String {
    let from = email
        .from
        .as_ref()
        .and_then(|a| a.first())
        .map(|a| match a.name.as_deref() {
            Some(name) if !name.is_empty() => format!("{name} <{}>", a.email),
            _ => a.email.clone(),
        })
        .unwrap_or_default();
    format!(
        "From: {from}\nSubject: {}\n\n{}",
        email.subject.as_deref().unwrap_or(""),
        email.preview.as_deref().unwrap_or("")
    )
}

/// Hashed sender and recipient features. The sender address and domain stand in
/// for a hand-written sender table; the recipient address tells apart mail sent
/// to different identities of the same account.
pub fn hashed_features(email: &Email, hash_dim: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut push = |kind: &str, value: &str| {
        let key = format!("{kind}:{}", value.to_lowercase());
        out.push((fnv1a(key.as_bytes()) % hash_dim as u64) as usize);
    };
    for a in email.from.iter().flatten() {
        push("from", &a.email);
        if let Some((_, domain)) = a.email.rsplit_once('@') {
            push("fromdom", domain);
        }
    }
    for a in email.to.iter().flatten().chain(email.cc.iter().flatten()) {
        push("rcpt", &a.email);
        if let Some((_, domain)) = a.email.rsplit_once('@') {
            push("rcptdom", domain);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// FNV-1a. `std`'s hasher may change between Rust releases, which would
/// silently scramble the buckets of an already-trained model.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// One message as the head sees it: embedding followed by hashed buckets.
pub fn feature_row(embedding: &[f32], buckets: &[usize], hash_dim: usize) -> Vec<f32> {
    let mut row = Vec::with_capacity(embedding.len() + hash_dim);
    row.extend_from_slice(embedding);
    row.resize(embedding.len() + hash_dim, 0.0);
    for b in buckets {
        row[embedding.len() + b] = 1.0;
    }
    row
}

/// Full slash-separated path of every mailbox, keyed by id.
pub fn mailbox_paths(mailboxes: &[Mailbox]) -> HashMap<String, String> {
    let by_id: HashMap<&str, &Mailbox> = mailboxes.iter().map(|m| (m.id.as_str(), m)).collect();
    mailboxes
        .iter()
        .map(|m| {
            let mut parts = vec![m.name.as_str()];
            let mut cur = m;
            // Bounded walk: a malformed parent cycle must not hang the CLI.
            for _ in 0..32 {
                match cur.parent_id.as_deref().and_then(|p| by_id.get(p)) {
                    Some(parent) => {
                        parts.push(parent.name.as_str());
                        cur = parent;
                    }
                    None => break,
                }
            }
            parts.reverse();
            (m.id.clone(), parts.join("/"))
        })
        .collect()
}

pub fn is_forbidden_role(mailbox: &Mailbox) -> bool {
    mailbox
        .role
        .as_deref()
        .is_some_and(|r| FORBIDDEN_ROLES.contains(&r.to_lowercase().as_str()))
}

/// Mailboxes that serve as labels: path matches an include pattern, matches no
/// exclude pattern, and is not Inbox/Drafts/Sent/Trash/Junk.
pub fn select_label_mailboxes<'a>(
    mailboxes: &'a [Mailbox],
    include: &[String],
    exclude: &[String],
) -> Vec<(&'a Mailbox, String)> {
    let paths = mailbox_paths(mailboxes);
    let mut out: Vec<(&Mailbox, String)> = mailboxes
        .iter()
        .filter(|m| !is_forbidden_role(m))
        .filter_map(|m| {
            let path = paths.get(&m.id)?.clone();
            let included = include.iter().any(|p| glob_match(p, &path));
            let excluded = exclude.iter().any(|p| glob_match(p, &path));
            (included && !excluded).then_some((m, path))
        })
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

/// Case-insensitive match where `*` stands for any run of characters,
/// including `/`. `Personal/*` matches every mailbox under Personal.
pub fn glob_match(pattern: &str, text: &str) -> bool {
    fn go(p: &[char], t: &[char]) -> bool {
        match p.split_first() {
            None => t.is_empty(),
            Some(('*', rest)) => (0..=t.len()).any(|i| go(rest, &t[i..])),
            Some((c, rest)) => t.first() == Some(c) && go(rest, &t[1..]),
        }
    }
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    go(&p, &t)
}

/// First path segment: `Personal/Receipts` → `Personal`. Filing under the wrong
/// top-level mailbox is the costlier mistake, so eval reports it separately.
pub fn top_level(path: &str) -> &str {
    path.split('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mailbox(id: &str, name: &str, parent: Option<&str>, role: Option<&str>) -> Mailbox {
        Mailbox {
            id: id.into(),
            name: name.into(),
            parent_id: parent.map(Into::into),
            role: role.map(Into::into),
            total_emails: 0,
            unread_emails: 0,
            total_threads: 0,
            unread_threads: 0,
            sort_order: 0,
        }
    }

    #[test]
    fn glob_matches_nested_and_case() {
        assert!(glob_match("Work/*", "work/Clients/Acme"));
        assert!(glob_match("*/ToReview", "Home/ToReview"));
        assert!(glob_match("Newsletters", "newsletters"));
        assert!(!glob_match("Work/*", "Work"));
        assert!(!glob_match("Work", "Work/Clients"));
    }

    #[test]
    fn paths_walk_parents() {
        let boxes = [
            mailbox("1", "Work", None, None),
            mailbox("2", "Clients", Some("1"), None),
            mailbox("3", "Acme", Some("2"), None),
        ];
        let paths = mailbox_paths(&boxes);
        assert_eq!(paths["3"], "Work/Clients/Acme");
        assert_eq!(top_level(&paths["3"]), "Work");
    }

    #[test]
    fn label_selection_skips_roles_and_excludes() {
        let boxes = [
            mailbox("1", "Inbox", None, Some("inbox")),
            mailbox("2", "Junk", None, Some("junk")),
            mailbox("3", "Work", None, None),
            mailbox("4", "Receipts", Some("3"), None),
            mailbox("5", "ToReview", Some("3"), None),
        ];
        let picked = select_label_mailboxes(&boxes, &["*".into()], &["*/ToReview".into()]);
        let paths: Vec<&str> = picked.iter().map(|(_, p)| p.as_str()).collect();
        assert_eq!(paths, ["Work", "Work/Receipts"]);
    }

    #[test]
    fn f32_round_trip() {
        let v = [0.0f32, -1.5, 3.25, f32::MAX];
        assert_eq!(decode_f32(&encode_f32(&v)).unwrap(), v);
        assert!(decode_f32("AAA=").is_err());
    }

    #[test]
    fn fnv_is_stable() {
        // Published FNV-1a 64 test vector; a change here would break every
        // model trained before it.
        assert_eq!(fnv1a(b"a"), 0xaf63dc4c8601ec8c);
    }

    #[test]
    fn feature_row_sets_buckets_after_embedding() {
        let row = feature_row(&[0.5, 0.25], &[0, 3], 4);
        assert_eq!(row, [0.5, 0.25, 1.0, 0.0, 0.0, 1.0]);
    }
}
