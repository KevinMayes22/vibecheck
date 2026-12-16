//! Text tokenisation with the model's own `tokenizer.json` (`tools/FEATURES.md` section 4).
//!
//! * Byte-level BPE (RoBERTa), `<s>`=0 ... `</s>`=2 added by the RoBERTa post-processor, case-sensitive.
//! * **Padding is switched off.** Both shipped `tokenizer.json` files enable `BatchLongest` padding with `<pad>`=1,
//!   but the ONNX text graph has no `attention_mask` input: pad tokens would silently change the embedding of every
//!   shorter text in a batch. Each text is encoded on its own, and texts are only batched with equal lengths
//!   ([`group_by_len`]).
//! * **Length limit enforced here.** The files set no truncation; the graph's position embeddings stop at 512 tokens
//!   including the two specials (513 fails inside onnxruntime). Longer texts are rejected with
//!   [`ModelError::TextTooLong`] rather than truncated, so a query is never silently changed.

use std::path::Path;

use super::error::ModelError;

/// Longest token sequence the text encoder accepts, including `<s>` and `</s>` (`max_position_embeddings` 514 minus
/// the RoBERTa padding offset of 2).
pub const MAX_TEXT_TOKENS: usize = 512;

/// The model's tokenizer with padding and truncation disabled.
pub struct TextTokenizer {
    inner: tokenizers::Tokenizer,
}

impl std::fmt::Debug for TextTokenizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextTokenizer").finish_non_exhaustive()
    }
}

impl TextTokenizer {
    /// Loads `tokenizer.json`.
    pub fn from_file(path: &Path) -> Result<Self, ModelError> {
        if !path.is_file() {
            return Err(ModelError::Missing(path.to_path_buf()));
        }
        let bytes = std::fs::read(path).map_err(|source| ModelError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_bytes(&bytes)
    }

    /// Loads a `tokenizer.json` from memory.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ModelError> {
        let mut inner = tokenizers::Tokenizer::from_bytes(bytes)
            .map_err(|e| ModelError::Tokenizer(e.to_string()))?;
        inner.with_padding(None);
        inner
            .with_truncation(None)
            .map_err(|e| ModelError::Tokenizer(e.to_string()))?;
        Ok(Self { inner })
    }

    /// Token ids of `text` with the special tokens, ready for `input_ids`. Fails if longer than
    /// [`MAX_TEXT_TOKENS`].
    pub fn encode(&self, text: &str) -> Result<Vec<i64>, ModelError> {
        let enc = self
            .inner
            .encode(text, true)
            .map_err(|e| ModelError::Tokenizer(e.to_string()))?;
        let ids = enc.get_ids();
        if ids.len() > MAX_TEXT_TOKENS {
            return Err(ModelError::TextTooLong {
                tokens: ids.len(),
                limit: MAX_TEXT_TOKENS,
            });
        }
        Ok(ids.iter().map(|&i| i64::from(i)).collect())
    }
}

/// Groups sequence indices by length (ascending), so each group can run as one unpadded batch.
pub fn group_by_len(seqs: &[Vec<i64>]) -> Vec<(usize, Vec<usize>)> {
    let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
    for (i, s) in seqs.iter().enumerate() {
        groups.entry(s.len()).or_default().push(i);
    }
    groups.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_equal_lengths_only() {
        let seqs = vec![vec![0, 5, 2], vec![0, 2], vec![0, 7, 2], vec![0, 1, 1, 2]];
        assert_eq!(
            group_by_len(&seqs),
            vec![(2, vec![1]), (3, vec![0, 2]), (4, vec![3])]
        );
        assert!(group_by_len(&[]).is_empty());
    }

    #[test]
    fn bad_tokenizer_file_is_an_error() {
        assert!(matches!(
            TextTokenizer::from_bytes(b"{not json"),
            Err(ModelError::Tokenizer(_))
        ));
        assert!(matches!(
            TextTokenizer::from_file(Path::new("definitely/not/here/tokenizer.json")),
            Err(ModelError::Missing(_))
        ));
    }
}
