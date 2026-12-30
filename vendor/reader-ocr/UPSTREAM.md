# reader-ocr

Source: https://github.com/anomalyco/darkline/tree/3ae4ff7ee2cbb5ddaadd4283a3cd4f260ec99799/crates/ocr (v1.5.17).
The editor uses the MIT option. Both original licenses are included.
Rust sources are unchanged. Cargo.toml inlines three workspace fields.
Examples and scripts are omitted. The editor enables only the paddle feature.

The standard model files under models/standard are unmodified PaddlePaddle
exports (Apache-2.0). See that directory's LICENSE and NOTICE.txt.
The six hashes in assets/paddle-standard.sha256 match the upstream entries
in models/ocr/manifest.tsv at the commit above (ocr-models-source-1.0.0).
No download from that project is needed.
