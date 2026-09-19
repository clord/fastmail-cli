use crate::classify::embed::{Embedder, EmbeddingCache};
pub use crate::classify::head::TrainParams;
use crate::classify::head::{self, Head, Scored};
use crate::classify::{
    self, DEFAULT_EMBED_MODEL, HASH_DIM, Label, ModelFile, email_text, feature_row,
    hashed_features, is_forbidden_role, mailbox_paths, select_label_mailboxes, top_level,
};
use crate::commands::SearchFilter;
use crate::commands::bulk::resolve_targets;
use crate::jmap::{JmapClient, authenticated_client, compute_keyword_update};
use crate::models::{Email, Output};
use std::collections::HashMap;
use std::path::PathBuf;

const PAGE: u32 = 200;
const THRESHOLDS: &[f64] = &[0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.99];

pub struct TrainArgs {
    pub labels_from: Vec<String>,
    pub exclude: Vec<String>,
    pub model: Option<PathBuf>,
    pub embed_model: Option<String>,
    pub max_per_label: u32,
    pub min_per_label: usize,
    pub holdout: f64,
    pub params: TrainParams,
}

/// Newest `max` emails in a mailbox, paged.
async fn fetch_mailbox(
    client: &JmapClient,
    mailbox_id: &str,
    max: u32,
) -> anyhow::Result<Vec<Email>> {
    let filter = SearchFilter::default();
    let mut out = Vec::new();
    while (out.len() as u32) < max {
        let want = PAGE.min(max - out.len() as u32);
        let page = client
            .search_emails_filtered(&filter, Some(mailbox_id), want, out.len() as u32)
            .await?;
        let got = page.emails.len();
        out.extend(page.emails);
        if got < want as usize {
            break;
        }
    }
    Ok(out)
}

fn rows_for(
    embedder: &Embedder,
    cache: &mut EmbeddingCache,
    emails: &[&Email],
    hash_dim: usize,
) -> anyhow::Result<Vec<Vec<f32>>> {
    let items: Vec<(String, String)> = emails
        .iter()
        .map(|e| (e.id.clone(), email_text(e)))
        .collect();
    let vectors = cache.get_or_embed(embedder, &items)?;
    Ok(emails
        .iter()
        .zip(vectors)
        .map(|(e, v)| feature_row(&v, &hashed_features(e, hash_dim), hash_dim))
        .collect())
}

/// Train the head on already-filed mail: the mailbox is the label.
pub async fn classify_train(args: TrainArgs) -> anyhow::Result<()> {
    if args.labels_from.is_empty() {
        anyhow::bail!("Name the mailboxes to learn from with --labels-from (globs, e.g. 'Work/*')");
    }
    let model_path = match args.model {
        Some(p) => p,
        None => classify::default_model_path()?,
    };
    let embed_model = args
        .embed_model
        .unwrap_or_else(|| DEFAULT_EMBED_MODEL.to_string());

    let mut client = authenticated_client().await?;
    let mailboxes = client.list_mailboxes().await?;
    let picked = select_label_mailboxes(&mailboxes, &args.labels_from, &args.exclude);

    let mut labels: Vec<Label> = Vec::new();
    let mut skipped: Vec<serde_json::Value> = Vec::new();
    let mut emails: Vec<Email> = Vec::new();
    let mut targets: Vec<usize> = Vec::new();
    for (mailbox, path) in picked {
        let found = fetch_mailbox(&client, &mailbox.id, args.max_per_label).await?;
        if found.len() < args.min_per_label {
            skipped.push(serde_json::json!({"path": path, "examples": found.len()}));
            continue;
        }
        targets.extend(std::iter::repeat_n(labels.len(), found.len()));
        labels.push(Label {
            mailbox_id: mailbox.id.clone(),
            path,
            examples: found.len(),
        });
        emails.extend(found);
    }
    if labels.len() < 2 {
        anyhow::bail!(
            "Need at least two mailboxes with {} or more messages; found {}",
            args.min_per_label,
            labels.len()
        );
    }

    let embedder = Embedder::load(&embed_model).await?;
    let mut cache = EmbeddingCache::open(&embed_model)?;
    let refs: Vec<&Email> = emails.iter().collect();
    let rows = rows_for(&embedder, &mut cache, &refs, HASH_DIM)?;

    // Grade on the newest mail of each label, then train the saved model on all of it.
    let dated: Vec<(usize, &str)> = targets
        .iter()
        .zip(&emails)
        .map(|(t, e)| (*t, e.received_at.as_deref().unwrap_or("")))
        .collect();
    let (train_idx, hold_idx) = head::split_by_time(&dated, args.holdout);
    let pick = |idx: &[usize]| -> (Vec<Vec<f32>>, Vec<usize>) {
        idx.iter().map(|i| (rows[*i].clone(), targets[*i])).unzip()
    };
    let params = args.params;
    let (train_rows, train_targets) = pick(&train_idx);
    let (hold_rows, hold_targets) = pick(&hold_idx);
    let feat = rows[0].len();

    let (w, b) = head::train(&train_rows, &train_targets, labels.len(), &params)?;
    let graded = Head::new(w, b, feat, 1.0);
    let hold_logits: Vec<Vec<f32>> = hold_rows.iter().map(|r| graded.logits(r)).collect();
    let temperature = head::fit_temperature(&hold_logits, &hold_targets);

    let mut per_label: Vec<(usize, usize)> = vec![(0, 0); labels.len()];
    let mut confusions: HashMap<(usize, usize), usize> = HashMap::new();
    let scored: Vec<Scored> = hold_logits
        .iter()
        .zip(&hold_targets)
        .map(|(logits, truth)| {
            let probs = head::softmax(logits, temperature);
            let top = head::ranked(&probs)[0];
            per_label[*truth].1 += 1;
            if top == *truth {
                per_label[*truth].0 += 1;
            } else {
                *confusions.entry((*truth, top)).or_default() += 1;
            }
            Scored {
                confidence: probs[top],
                correct: top == *truth,
                same_top: top_level(&labels[top].path) == top_level(&labels[*truth].path),
            }
        })
        .collect();
    let correct = scored.iter().filter(|s| s.correct).count();
    let mut confusions: Vec<((usize, usize), usize)> = confusions.into_iter().collect();
    confusions.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let confusions: Vec<serde_json::Value> = confusions
        .iter()
        .take(10)
        .map(|((truth, got), n)| {
            serde_json::json!({"filedIn": labels[*truth].path, "predicted": labels[*got].path, "count": n})
        })
        .collect();

    let (w, b) = head::train(&rows, &targets, labels.len(), &params)?;
    let eval = serde_json::json!({
        "holdout": scored.len(),
        "holdoutAccuracy": if scored.is_empty() { 0.0 } else { correct as f64 / scored.len() as f64 },
        "thresholds": head::threshold_table(&scored, THRESHOLDS),
        "topConfusions": confusions,
    });
    let model = ModelFile {
        version: 1,
        embed_model,
        embed_dim: embedder.dim,
        hash_dim: HASH_DIM,
        labels: labels.clone(),
        weights: classify::encode_f32(&w),
        bias: classify::encode_f32(&b),
        temperature,
        trained_at: classify::now_rfc3339(),
        eval: eval.clone(),
    };
    model.save(&model_path)?;

    let label_report: Vec<serde_json::Value> = labels
        .iter()
        .zip(&per_label)
        .map(|(l, (ok, n))| {
            serde_json::json!({"path": l.path, "examples": l.examples, "holdout": n, "holdoutCorrect": ok})
        })
        .collect();
    Output::success(serde_json::json!({
        "model": model_path,
        "examples": emails.len(),
        "temperature": temperature,
        "eval": eval,
        "labels": label_report,
        "skippedTooFew": skipped,
    }))
    .print();
    Ok(())
}

pub struct PredictArgs {
    pub ids: Vec<String>,
    pub filter: SearchFilter,
    pub limit: u32,
    pub model: Option<PathBuf>,
    pub apply: bool,
    pub min_confidence: f32,
    pub mark: Vec<String>,
    pub mark_unclear: Vec<String>,
    pub top: usize,
    pub dry_run: bool,
    pub jsonl: bool,
}

/// Predict a mailbox for each target. Read-only unless `--apply`; with it, a
/// message moves only when the top prediction clears `--min-confidence`.
pub async fn classify_predict(args: PredictArgs) -> anyhow::Result<()> {
    let model_path = match args.model {
        Some(p) => p,
        None => classify::default_model_path()?,
    };
    let model = ModelFile::load(&model_path)?;
    let head = Head::from_model(&model)?;

    let mut client = authenticated_client().await?;
    let mailboxes = client.list_mailboxes().await?;
    let paths = mailbox_paths(&mailboxes);
    // A label whose mailbox was deleted, or became Trash/Junk, is never a destination.
    let movable: HashMap<&str, bool> = mailboxes
        .iter()
        .map(|m| (m.id.as_str(), !is_forbidden_role(m)))
        .collect();

    let targets = resolve_targets(&mut client, args.ids, &args.filter, args.limit).await?;
    if targets.is_empty() {
        if !args.jsonl {
            Output::success(serde_json::json!({"count": 0, "emails": []})).print();
        }
        return Ok(());
    }

    let embedder = Embedder::load(&model.embed_model).await?;
    let mut cache = EmbeddingCache::open(&model.embed_model)?;
    let refs: Vec<&Email> = targets.iter().collect();
    let rows = rows_for(&embedder, &mut cache, &refs, model.hash_dim)?;

    let mut results = Vec::with_capacity(targets.len());
    for (email, row) in targets.iter().zip(&rows) {
        let probs = head.probabilities(row);
        let order = head::ranked(&probs);
        let best = &model.labels[order[0]];
        let confidence = probs[order[0]];
        // The mailbox may have been renamed since training; report its current path.
        let path_of = |l: &Label| paths.get(&l.mailbox_id).unwrap_or(&l.path).clone();

        let confident = confidence >= args.min_confidence
            && movable
                .get(best.mailbox_id.as_str())
                .copied()
                .unwrap_or(false);
        let already = email.mailbox_ids.contains_key(&best.mailbox_id);
        let action = match (args.apply, args.dry_run, confident, already) {
            (false, ..) => "none",
            (true, _, true, true) => "already-there",
            (true, true, true, false) => "would-move",
            (true, true, false, _) => "would-leave",
            (true, false, true, false) => "moved",
            (true, false, false, _) => "left-unclear",
        };

        if args.apply && !args.dry_run {
            if action == "moved" {
                client.move_email(&email.id, &best.mailbox_id).await?;
            }
            let mut marks = args.mark.clone();
            if action == "left-unclear" {
                marks.extend(args.mark_unclear.iter().cloned());
            }
            let updated = compute_keyword_update(&email.keywords, &marks, false);
            if updated != email.keywords {
                client.set_keywords(&email.id, updated).await?;
            }
        }

        let ranked: Vec<serde_json::Value> = order
            .iter()
            .take(args.top)
            .map(|i| {
                serde_json::json!({
                    "mailbox": path_of(&model.labels[*i]),
                    "mailboxId": model.labels[*i].mailbox_id,
                    "confidence": probs[*i],
                })
            })
            .collect();
        results.push(serde_json::json!({
            "id": email.id,
            "subject": email.subject,
            "from": email.from,
            "receivedAt": email.received_at,
            "mailbox": path_of(best),
            "mailboxId": best.mailbox_id,
            "confidence": confidence,
            "action": action,
            "ranked": ranked,
        }));
    }

    if args.jsonl {
        for r in &results {
            println!("{r}");
        }
    } else {
        Output::success(serde_json::json!({"count": results.len(), "emails": results})).print();
    }
    Ok(())
}
