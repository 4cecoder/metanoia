#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout
)]

//! Tensor-name translation for candle's Hugging Face-layout quantized Whisper GGUFs.

use metanoia_asr::model::hf_alias;

#[test]
fn byte_level_vocab_decodes_greek_and_groups_words() {
    use metanoia_asr::{SpecialTokens, Vocab};
    // "αβ γ" = CE B1 | CE B2 | space CE B3 in GPT-2 byte-level glyphs.
    let json = r#"{"added_tokens":[],"model":{"vocab":{
        "Î±":0, "Î²":1, "ĠÎ³":2}}}"#;
    let (vocab, langs) = Vocab::from_tokenizer_json(json, 3).unwrap();
    assert!(langs.is_empty());
    let special = SpecialTokens::whisper_multilingual();
    assert_eq!(vocab.decode_tokens(&[0, 1, 2], &special), "αβ γ");
    let words = vocab.group_words(&[0, 1, 2], &[1.0, 1.0, 0.5], &special);
    assert_eq!(words.len(), 2);
    assert_eq!(words[0].0, "αβ");
    assert_eq!(words[0].1, vec![0, 1]);
    assert_eq!(words[1].0, "γ");
}

#[test]
fn canonical_names_map_to_hf_layout() {
    let table = [
        ("encoder.conv1.weight", "model.encoder.conv1.weight"),
        (
            "encoder.positional_embedding",
            "model.encoder.embed_positions.weight",
        ),
        (
            "decoder.token_embedding.weight",
            "model.decoder.embed_tokens.weight",
        ),
        ("encoder.ln_post.bias", "model.encoder.layer_norm.bias"),
        ("decoder.ln.weight", "model.decoder.layer_norm.weight"),
        (
            "encoder.blocks.3.attn.query.weight",
            "model.encoder.layers.3.self_attn.q_proj.weight",
        ),
        (
            "decoder.blocks.1.attn.out.bias",
            "model.decoder.layers.1.self_attn.out_proj.bias",
        ),
        (
            "decoder.blocks.0.cross_attn.key.weight",
            "model.decoder.layers.0.encoder_attn.k_proj.weight",
        ),
        (
            "decoder.blocks.2.cross_attn_ln.weight",
            "model.decoder.layers.2.encoder_attn_layer_norm.weight",
        ),
        (
            "encoder.blocks.0.attn_ln.bias",
            "model.encoder.layers.0.self_attn_layer_norm.bias",
        ),
        (
            "encoder.blocks.0.mlp.0.weight",
            "model.encoder.layers.0.fc1.weight",
        ),
        (
            "decoder.blocks.3.mlp.2.bias",
            "model.decoder.layers.3.fc2.bias",
        ),
        (
            "decoder.blocks.3.mlp_ln.weight",
            "model.decoder.layers.3.final_layer_norm.weight",
        ),
    ];
    for (canonical, hf) in table {
        assert_eq!(hf_alias(canonical), hf, "{canonical}");
    }
}
