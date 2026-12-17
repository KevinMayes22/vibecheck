# Tokenizer fixture

`tokenizer.json` is committed so the token-id parity tests (`token_ids_match_golden_exactly`,
`over_long_text_is_rejected_not_truncated`, `token_ids_are_checked_against_the_vocabulary` in
`crates/vc-core/tests/model_parity.rs`) run in CI, where the models directory is absent. It is byte-identical to the
`tokenizer.json` both shipped models use (`Xenova/clap-htsat-unfused` and our `laion/larger_clap_general` export); the
tests assert its SHA-256 and, when the models are present, that both models' files equal it.

| File | Source | Revision | SHA-256 | Size |
|---|---|---|---|---|
| `tokenizer.json` | https://huggingface.co/Xenova/clap-htsat-unfused/resolve/c28f2883575e590e04d3146ff0713c2448d691ba/tokenizer.json | `c28f2883575e590e04d3146ff0713c2448d691ba` | `dc239041d98de27ffc3975473a1a23e3db4c937b23c138c38bbc66588bd247e5` | 2 108 774 bytes |

Licence: Xenova's conversion of `laion/clap-htsat-unfused` (Apache-2.0), wrapping the RoBERTa byte-level BPE
vocabulary and merges (MIT). Copied unchanged from the models directory (`tools/fetch_xenova.py`, which checks the same
SHA-256) on 2026-12-17.

`.gitattributes` marks the file `binary`, so `* text=auto eol=lf` never rewrites it; any change to its bytes fails the
SHA-256 assertion in `crates/vc-core/tests/golden/mod.rs` (`tokenizer_fixture`).
