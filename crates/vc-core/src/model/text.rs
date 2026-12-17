//! Text tokenisation with the model's own `tokenizer.json` (`tools/FEATURES.md` section 4).
//!
//! * Byte-level BPE (RoBERTa), `<s>`=0 ... `</s>`=2 added by the RoBERTa post-processor, case-sensitive.
//! * **Padding is switched off.** Both shipped `tokenizer.json` files enable `BatchLongest` padding with `<pad>`=1,
//!   but the ONNX text graph has no `attention_mask` input: pad tokens would silently change the embedding of every
//!   shorter text in a batch. Each text is encoded on its own, and texts are only batched with equal lengths
//!   ([`group_by_len`]).
//! * **Length limit enforced here.** The files set no truncation; the graph's position embeddings stop at 512 tokens
//!   including the two specials (513 fails inside onnxruntime). Longer texts are rejected with
//!   [`ModelError::TextTooLong`] rather than truncated, so a query is never silently changed. Texts over
//!   [`MAX_TEXT_CHARS`] characters are rejected before tokenising, so a pasted megabyte is never tokenised.
//! * **Ids are checked against the vocabulary** before a run ([`TextTokenizer::check_ids`]): an id past the embedding
//!   table would otherwise fail inside onnxruntime, on DirectML as an error that looks like a device failure.

use std::path::Path;

use super::error::{ModelError, TextUnit};

/// Longest token sequence the text encoder accepts, including `<s>` and `</s>` (`max_position_embeddings` 514 minus
/// the RoBERTa padding offset of 2).
pub const MAX_TEXT_TOKENS: usize = 512;

/// Longest text, in characters, that is tokenised at all. 512 tokens of ordinary text fit well within it
/// (`"a" + " a" x 509` is 1,019 characters), so it only stops absurd input early.
pub const MAX_TEXT_CHARS: usize = 2_000;

/// The model's tokenizer with padding and truncation disabled.
pub struct TextTokenizer {
    inner: tokenizers::Tokenizer,
    vocab_size: usize,
}

impl std::fmt::Debug for TextTokenizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextTokenizer")
            .field("vocab_size", &self.vocab_size)
            .finish_non_exhaustive()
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
        let vocab_size = inner.get_vocab_size(true);
        Ok(Self { inner, vocab_size })
    }

    /// Vocabulary size including added tokens (50 265 for CLAP's RoBERTa); valid ids are `0..vocab_size`.
    pub fn vocab_size(&self) -> usize {
        self.vocab_size
    }

    /// Fails with [`ModelError::TokenOutOfRange`] on the first id outside `0..vocab_size`.
    pub fn check_ids(&self, ids: &[i64]) -> Result<(), ModelError> {
        let bad = ids
            .iter()
            .find(|&&id| usize::try_from(id).map_or(true, |i| i >= self.vocab_size));
        match bad {
            Some(&id) => Err(ModelError::TokenOutOfRange {
                id,
                vocab_size: self.vocab_size,
            }),
            None => Ok(()),
        }
    }

    /// Token ids of `text` with the special tokens, ready for `input_ids`. Fails if longer than
    /// [`MAX_TEXT_CHARS`] characters (checked before tokenising) or [`MAX_TEXT_TOKENS`] tokens.
    pub fn encode(&self, text: &str) -> Result<Vec<i64>, ModelError> {
        check_char_len(text)?;
        let enc = self
            .inner
            .encode(text, true)
            .map_err(|e| ModelError::Tokenizer(e.to_string()))?;
        let ids = enc.get_ids();
        if ids.len() > MAX_TEXT_TOKENS {
            return Err(ModelError::TextTooLong {
                len: ids.len(),
                limit: MAX_TEXT_TOKENS,
                unit: TextUnit::Tokens,
            });
        }
        Ok(ids.iter().map(|&i| i64::from(i)).collect())
    }
}

/// Rejects texts over [`MAX_TEXT_CHARS`] characters, looking at no more than the first `MAX_TEXT_CHARS + 1`.
fn check_char_len(text: &str) -> Result<(), ModelError> {
    // A char is at least one byte, so a short byte length needs no counting.
    if text.len() <= MAX_TEXT_CHARS {
        return Ok(());
    }
    let len = text.chars().take(MAX_TEXT_CHARS + 1).count();
    if len > MAX_TEXT_CHARS {
        return Err(ModelError::TextTooLong {
            len,
            limit: MAX_TEXT_CHARS,
            unit: TextUnit::Chars,
        });
    }
    Ok(())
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
    fn char_cap_counts_characters_not_bytes() {
        assert!(check_char_len(&"a".repeat(MAX_TEXT_CHARS)).is_ok());
        // 2,000 two-byte characters are 4,000 bytes but within the cap.
        assert!(check_char_len(&"\u{e9}".repeat(MAX_TEXT_CHARS)).is_ok());
        assert!(matches!(
            check_char_len(&"a".repeat(1_000_000)),
            Err(ModelError::TextTooLong {
                len: 2_001,
                limit: MAX_TEXT_CHARS,
                unit: TextUnit::Chars
            })
        ));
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
