//! The linear head: softmax regression over `[embedding ; hashed buckets]`,
//! with a temperature fitted on held-out mail so confidences can be thresholded.

use super::{ModelFile, decode_f32};
use candle_core::{DType, Device, Tensor, Var};
use candle_nn::{AdamW, Optimizer, ParamsAdamW};

pub struct Head {
    /// Row-major `[feat, k]`.
    weights: Vec<f32>,
    bias: Vec<f32>,
    feat: usize,
    k: usize,
    temperature: f32,
}

impl Head {
    pub fn new(weights: Vec<f32>, bias: Vec<f32>, feat: usize, temperature: f32) -> Self {
        let k = bias.len();
        assert_eq!(weights.len(), feat * k, "weight matrix shape");
        Self {
            weights,
            bias,
            feat,
            k,
            temperature,
        }
    }

    pub fn from_model(model: &ModelFile) -> anyhow::Result<Self> {
        let weights = decode_f32(&model.weights)?;
        let bias = decode_f32(&model.bias)?;
        if bias.len() != model.labels.len() || weights.len() != model.feature_dim() * bias.len() {
            anyhow::bail!("Classifier model is corrupt: weight shape does not match its labels");
        }
        Ok(Self::new(
            weights,
            bias,
            model.feature_dim(),
            model.temperature,
        ))
    }

    pub fn logits(&self, row: &[f32]) -> Vec<f32> {
        debug_assert_eq!(row.len(), self.feat);
        let mut out = self.bias.clone();
        for (i, x) in row.iter().enumerate() {
            // Most of the row is empty hash buckets.
            if *x == 0.0 {
                continue;
            }
            let w = &self.weights[i * self.k..(i + 1) * self.k];
            for (o, w) in out.iter_mut().zip(w) {
                *o += x * w;
            }
        }
        out
    }

    pub fn probabilities(&self, row: &[f32]) -> Vec<f32> {
        softmax(&self.logits(row), self.temperature)
    }
}

pub fn softmax(logits: &[f32], temperature: f32) -> Vec<f32> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let exps: Vec<f32> = logits
        .iter()
        .map(|l| ((l - max) / temperature).exp())
        .collect();
    let sum: f32 = exps.iter().sum();
    exps.into_iter().map(|e| e / sum).collect()
}

/// Indices sorted by probability, highest first.
pub fn ranked(probs: &[f32]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..probs.len()).collect();
    idx.sort_by(|a, b| probs[*b].total_cmp(&probs[*a]));
    idx
}

pub struct TrainParams {
    pub epochs: usize,
    pub learning_rate: f64,
    /// Weight of the squared-weights penalty added to the loss.
    pub l2: f64,
}

impl Default for TrainParams {
    fn default() -> Self {
        Self {
            epochs: 1000,
            learning_rate: 0.05,
            l2: 1e-4,
        }
    }
}

/// Full-batch Adam on cross-entropy plus an L2 penalty. Returns `(weights [feat, k], bias [k])`.
pub fn train(
    rows: &[Vec<f32>],
    labels: &[usize],
    k: usize,
    params: &TrainParams,
) -> anyhow::Result<(Vec<f32>, Vec<f32>)> {
    anyhow::ensure!(!rows.is_empty(), "No training examples");
    anyhow::ensure!(rows.len() == labels.len(), "rows/labels length mismatch");
    let feat = rows[0].len();
    let dev = Device::Cpu;

    let flat: Vec<f32> = rows.iter().flatten().copied().collect();
    let x = Tensor::from_vec(flat, (rows.len(), feat), &dev)?;
    let y: Vec<u32> = labels.iter().map(|l| *l as u32).collect();
    let y = Tensor::from_vec(y, rows.len(), &dev)?;

    let w = Var::zeros((feat, k), DType::F32, &dev)?;
    let b = Var::zeros(k, DType::F32, &dev)?;
    let mut opt = AdamW::new(
        vec![w.clone(), b.clone()],
        ParamsAdamW {
            lr: params.learning_rate,
            weight_decay: 0.0,
            ..Default::default()
        },
    )?;

    for _ in 0..params.epochs {
        let logits = x.matmul(&w)?.broadcast_add(&b)?;
        let loss = candle_nn::loss::cross_entropy(&logits, &y)?;
        // L2 in the loss, not AdamW's decoupled decay: Adam's per-weight step
        // sizes let the rarely-seen sender buckets grow fast, and decay applied
        // outside the gradient does little to hold them back.
        let loss = (loss + (w.as_tensor().sqr()?.sum_all()? * params.l2)?)?;
        opt.backward_step(&loss)?;
    }

    Ok((
        w.as_tensor().flatten_all()?.to_vec1::<f32>()?,
        b.as_tensor().to_vec1::<f32>()?,
    ))
}

/// Temperature that minimises negative log-likelihood on held-out logits.
/// One parameter, so a grid is enough.
pub fn fit_temperature(logits: &[Vec<f32>], labels: &[usize]) -> f32 {
    if logits.is_empty() {
        return 1.0;
    }
    let nll = |t: f32| -> f32 {
        logits
            .iter()
            .zip(labels)
            .map(|(l, y)| -softmax(l, t)[*y].max(1e-12).ln())
            .sum::<f32>()
    };
    let mut best = (1.0f32, nll(1.0));
    // 0.2 .. ~20, geometric steps of 5%.
    let mut t = 0.2f32;
    while t < 20.0 {
        let loss = nll(t);
        if loss < best.1 {
            best = (t, loss);
        }
        t *= 1.05;
    }
    best.0
}

/// One held-out prediction, for the threshold table.
pub struct Scored {
    pub confidence: f32,
    pub correct: bool,
    /// Predicted and true labels share a top-level mailbox.
    pub same_top: bool,
}

/// For each threshold: how much mail clears it, and how much of that is wrong.
pub fn threshold_table(scored: &[Scored], thresholds: &[f64]) -> Vec<serde_json::Value> {
    thresholds
        .iter()
        .map(|t| {
            let kept: Vec<&Scored> = scored
                .iter()
                .filter(|s| f64::from(s.confidence) >= *t)
                .collect();
            let wrong = kept.iter().filter(|s| !s.correct).count();
            let wrong_top = kept.iter().filter(|s| !s.same_top).count();
            let pct = |n: usize, d: usize| {
                if d == 0 {
                    0.0
                } else {
                    (1000.0 * n as f64 / d as f64).round() / 10.0
                }
            };
            serde_json::json!({
                "minConfidence": t,
                "filedPct": pct(kept.len(), scored.len()),
                "filed": kept.len(),
                "wrong": wrong,
                "wrongPct": pct(wrong, kept.len()),
                "wrongTopLevel": wrong_top,
            })
        })
        .collect()
}

/// Newest `fraction` of each label's examples go to the holdout. Splitting by
/// time, not at random, keeps a sender's later mail from grading its earlier
/// mail: that is the situation the classifier faces in use.
///
/// `examples` holds `(label, received_at)`; returns `(train, holdout)` indices.
pub fn split_by_time(examples: &[(usize, &str)], fraction: f64) -> (Vec<usize>, Vec<usize>) {
    let mut by_label: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for (i, (label, _)) in examples.iter().enumerate() {
        by_label.entry(*label).or_default().push(i);
    }
    let (mut train, mut holdout) = (Vec::new(), Vec::new());
    for (_, mut idx) in by_label {
        idx.sort_by(|a, b| examples[*a].1.cmp(examples[*b].1));
        let n_hold = ((idx.len() as f64) * fraction).round() as usize;
        // Keep at least one training example per label.
        let n_hold = n_hold.min(idx.len().saturating_sub(1));
        let cut = idx.len() - n_hold;
        train.extend_from_slice(&idx[..cut]);
        holdout.extend_from_slice(&idx[cut..]);
    }
    (train, holdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn softmax_sums_to_one_and_sharpens_with_low_temperature() {
        let p = softmax(&[1.0, 2.0, 3.0], 1.0);
        assert!((p.iter().sum::<f32>() - 1.0).abs() < 1e-6);
        let sharp = softmax(&[1.0, 2.0, 3.0], 0.25);
        assert!(sharp[2] > p[2]);
        assert_eq!(ranked(&p), [2, 1, 0]);
    }

    #[test]
    fn learns_a_separable_problem() {
        // Two classes, each marked by its own feature.
        let rows = vec![
            vec![1.0, 0.0],
            vec![0.9, 0.1],
            vec![0.0, 1.0],
            vec![0.1, 0.9],
        ];
        let labels = vec![0, 0, 1, 1];
        let (w, b) = train(&rows, &labels, 2, &TrainParams::default()).unwrap();
        let head = Head::new(w, b, 2, 1.0);
        assert_eq!(ranked(&head.probabilities(&[1.0, 0.0]))[0], 0);
        assert_eq!(ranked(&head.probabilities(&[0.0, 1.0]))[0], 1);
    }

    #[test]
    fn temperature_softens_overconfident_logits() {
        // Confident and wrong half the time: the fit must raise the temperature.
        let logits = vec![vec![10.0, 0.0]; 4];
        let labels = vec![0, 1, 0, 1];
        assert!(fit_temperature(&logits, &labels) > 5.0);
    }

    #[test]
    fn split_holds_out_newest_per_label() {
        let ex = [
            (0, "2026-01-01"),
            (0, "2026-01-05"),
            (0, "2026-01-03"),
            (0, "2026-01-02"),
            (0, "2026-01-04"),
            (1, "2026-02-01"),
        ];
        let (train, holdout) = split_by_time(&ex, 0.2);
        assert_eq!(holdout, [1]); // newest of label 0
        assert!(train.contains(&5)); // a lone example stays in training
    }

    #[test]
    fn threshold_table_counts() {
        let scored = [
            Scored {
                confidence: 0.95,
                correct: true,
                same_top: true,
            },
            Scored {
                confidence: 0.92,
                correct: false,
                same_top: true,
            },
            Scored {
                confidence: 0.40,
                correct: false,
                same_top: false,
            },
        ];
        let rows = threshold_table(&scored, &[0.9]);
        assert_eq!(rows[0]["filed"], 2);
        assert_eq!(rows[0]["wrong"], 1);
        assert_eq!(rows[0]["wrongTopLevel"], 0);
    }
}
