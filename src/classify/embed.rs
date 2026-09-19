//! Text embeddings from a BERT-family model, run on CPU with candle. Model files
//! come from Hugging Face on first use; vectors are cached by email id.

use super::{cache_dir, decode_f32, encode_f32};
use candle_core::{DType, Device, Tensor};
use candle_nn::VarBuilder;
use candle_transformers::models::bert::{BertModel, Config};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use tokenizers::{PaddingParams, Tokenizer, TruncationParams};

const MODEL_FILES: &[&str] = &["config.json", "tokenizer.json", "model.safetensors"];
/// Sender, subject and a 256-character preview fit well inside this.
const MAX_TOKENS: usize = 256;
const BATCH: usize = 16;

pub struct Embedder {
    model: BertModel,
    tokenizer: Tokenizer,
    pub dim: usize,
}

fn slug(repo: &str) -> String {
    repo.replace('/', "--")
}

/// Download any of the model's files not already on disk; returns their dir.
async fn ensure_model_files(repo: &str) -> anyhow::Result<PathBuf> {
    let dir = cache_dir()?.join("models").join(slug(repo));
    std::fs::create_dir_all(&dir)?;
    for file in MODEL_FILES {
        let dest = dir.join(file);
        if dest.exists() {
            continue;
        }
        let url = format!("https://huggingface.co/{repo}/resolve/main/{file}");
        eprintln!("Downloading {url}");
        let resp = reqwest::get(&url).await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        let tmp = dest.with_extension("part");
        std::fs::write(&tmp, &bytes)?;
        std::fs::rename(&tmp, &dest)?;
    }
    Ok(dir)
}

impl Embedder {
    pub async fn load(repo: &str) -> anyhow::Result<Self> {
        let dir = ensure_model_files(repo).await?;
        let config: Config = serde_json::from_slice(&std::fs::read(dir.join("config.json"))?)?;
        let dim = config.hidden_size;

        let mut tokenizer = Tokenizer::from_file(dir.join("tokenizer.json"))
            .map_err(|e| anyhow::anyhow!("Cannot load tokenizer: {e}"))?;
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: MAX_TOKENS,
                ..Default::default()
            }))
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        tokenizer.with_padding(Some(PaddingParams::default()));

        let weights = std::fs::read(dir.join("model.safetensors"))?;
        let vb = VarBuilder::from_buffered_safetensors(weights, DType::F32, &Device::Cpu)?;
        let model = BertModel::load(vb, &config)?;
        Ok(Self {
            model,
            tokenizer,
            dim,
        })
    }

    /// L2-normalised [CLS] vectors, one per input text.
    pub fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(texts.len());
        for chunk in texts.chunks(BATCH) {
            let encodings = self
                .tokenizer
                .encode_batch(chunk.to_vec(), true)
                .map_err(|e| anyhow::anyhow!("Tokenizer failed: {e}"))?;
            let len = encodings.first().map_or(0, |e| e.get_ids().len());
            let ids: Vec<u32> = encodings
                .iter()
                .flat_map(|e| e.get_ids().to_vec())
                .collect();
            let mask: Vec<u32> = encodings
                .iter()
                .flat_map(|e| e.get_attention_mask().to_vec())
                .collect();
            let shape = (chunk.len(), len);
            let ids = Tensor::from_vec(ids, shape, &Device::Cpu)?;
            let mask = Tensor::from_vec(mask, shape, &Device::Cpu)?;
            let types = ids.zeros_like()?;

            let hidden = self.model.forward(&ids, &types, Some(&mask))?;
            let cls = hidden.narrow(1, 0, 1)?.squeeze(1)?;
            let norm = cls.sqr()?.sum_keepdim(1)?.sqrt()?;
            let cls = cls.broadcast_div(&norm)?;
            out.extend(cls.to_vec2::<f32>()?);
        }
        Ok(out)
    }
}

/// Embeddings by email id, kept between runs so retraining only embeds new
/// mail. Embeddings can be partly inverted back into text: this file belongs
/// on the machine that made it, not in a repository.
pub struct EmbeddingCache {
    path: PathBuf,
    vectors: HashMap<String, Vec<f32>>,
}

impl EmbeddingCache {
    pub fn open(repo: &str) -> anyhow::Result<Self> {
        let path = cache_dir()?.join(format!("embeddings-{}.jsonl", slug(repo)));
        Self::open_at(&path)
    }

    fn open_at(path: &Path) -> anyhow::Result<Self> {
        let mut vectors = HashMap::new();
        if let Ok(file) = std::fs::File::open(path) {
            for line in std::io::BufReader::new(file).lines() {
                // A torn last line (killed mid-write) costs one re-embed.
                let Ok((id, v)) = serde_json::from_str::<(String, String)>(&line?) else {
                    continue;
                };
                if let Ok(v) = decode_f32(&v) {
                    vectors.insert(id, v);
                }
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            vectors,
        })
    }

    /// Embeddings for `(id, text)` pairs, in order. Embeds and stores the misses.
    pub fn get_or_embed(
        &mut self,
        embedder: &Embedder,
        items: &[(String, String)],
    ) -> anyhow::Result<Vec<Vec<f32>>> {
        let missing: Vec<&(String, String)> = items
            .iter()
            .filter(|(id, _)| !self.vectors.contains_key(id))
            .collect();
        if !missing.is_empty() {
            if missing.len() > BATCH {
                eprintln!("Embedding {} message(s)…", missing.len());
            }
            if let Some(dir) = self.path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.path)?;
            // Embed and append in slices so an interrupted run keeps its work.
            for part in missing.chunks(BATCH * 8) {
                let texts: Vec<String> = part.iter().map(|(_, t)| t.clone()).collect();
                let vectors = embedder.embed(&texts)?;
                for ((id, _), v) in part.iter().zip(vectors) {
                    writeln!(file, "{}", serde_json::to_string(&(id, encode_f32(&v)))?)?;
                    self.vectors.insert(id.clone(), v);
                }
            }
        }
        Ok(items
            .iter()
            .map(|(id, _)| self.vectors[id].clone())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_reads_back_and_skips_torn_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache.jsonl");
        let good = serde_json::to_string(&("m1", encode_f32(&[1.0, 2.0]))).unwrap();
        std::fs::write(&path, format!("{good}\n[\"m2\",\"AA")).unwrap();
        let cache = EmbeddingCache::open_at(&path).unwrap();
        assert_eq!(cache.vectors["m1"], [1.0, 2.0]);
        assert!(!cache.vectors.contains_key("m2"));
    }
}
