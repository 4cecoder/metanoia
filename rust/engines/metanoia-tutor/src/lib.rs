//! Offline, verse-grounded Koine Greek & Scripture live voice tutor.
//!
//! Strictly isolated to the active passage (`TutorContext`: verse text, Greek interlinear words,
//! Strong's numbers, morphology tags, and lexicon definitions). Works 100% offline out of the box
//! via deterministic Greek parsing + pronunciation + quiz synthesis, and optionally upgrades to
//! any local OpenAI-compatible / edge LLM via `metanoia-llm` when configured.

pub mod edge_llm;
pub mod qwen4_adapter;
pub mod realtime;

use metanoia_llm::LlmClient;
use serde::{Deserialize, Serialize};

/// One Greek/Hebrew interlinear word from the active verse.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TutorWord {
    pub original: String,
    pub transliteration: String,
    pub lemma: String,
    pub strongs: String,
    pub morph: String,
    pub gloss: String,
    pub definition: String,
}

/// Complete, isolated Scripture context for the active live call.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TutorContext {
    pub reference: String,
    pub verse_text: String,
    pub words: Vec<TutorWord>,
}

/// One turn in the live voice call transcript.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CallTurn {
    pub speaker: CallSpeaker,
    pub text: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum CallSpeaker {
    User,
    Tutor,
}

/// Builds a strict, verse-isolated system prompt for an optional local LLM so it stays
/// grounded in the active passage and teaches Koine Greek concisely for spoken audio.
pub fn build_greek_system_prompt(ctx: &TutorContext) -> String {
    let mut s = format!(
        "You are a warm, scholarly Koine Greek and Scripture voice tutor on a live voice call. \
         Stay STRICTLY within the active passage below. Never invent facts outside this verse and its Greek lexicon. \
         Keep every reply concise (2 to 4 crisp, natural spoken sentences) so it sounds great read aloud. \
         When teaching Greek, include simple phonetic pronunciation and explain why the grammar matters.\n\n\
         Active Passage: {}\nText: {}\n",
        ctx.reference, ctx.verse_text
    );
    if !ctx.words.is_empty() {
        s.push_str("Greek Interlinear:\n");
        for w in ctx.words.iter().take(24) {
            s.push_str(&format!(
                "- {} (lemma: {}, Strong's {}, morph: {}, gloss: '{}')",
                w.original, w.lemma, w.strongs, w.morph, w.gloss
            ));
            if !w.definition.is_empty() {
                s.push_str(&format!(" — {}", w.definition));
            }
            s.push('\n');
        }
    }
    s
}

/// Answers a spoken or tapped user question strictly from `ctx`.
/// Uses `llm` if configured and reachable; otherwise falls back seamlessly to the built-in
/// 100% offline Greek interlinear, morphology, pronunciation, and quiz engine.
pub fn answer_turn(ctx: &TutorContext, user_question: &str, llm: Option<&LlmClient>) -> String {
    let q = user_question.trim();
    if let Some(client) = llm {
        let sys = build_greek_system_prompt(ctx);
        if let Ok(reply) = client.chat(&sys, q) {
            if !reply.trim().is_empty() {
                return reply.trim().to_owned();
            }
        }
    }
    offline_greek_reply(ctx, q)
}

/// Built-in 100% offline Koine Greek tutor response generator (0 ms latency, zero extra models).
pub fn offline_greek_reply(ctx: &TutorContext, question: &str) -> String {
    if ctx.reference.is_empty() && ctx.words.is_empty() {
        return "Open any New Testament verse with Greek interlinear data, and I will walk you through the Greek words, pronunciation, and grammar.".to_owned();
    }
    let q = question.to_ascii_lowercase();

    // 1. Check if the user asked about a specific word by gloss, transliteration, or Strong's
    if let Some(w) = find_mentioned_word(ctx, &q) {
        return explain_word(ctx, w);
    }

    // 2. Intent routing for spoken / quick-pill Greek study requests
    if q.contains("pronounc")
        || q.contains("say")
        || q.contains("read the greek")
        || q.contains("sound")
    {
        return pronounce_verse(ctx);
    }
    if q.contains("quiz") || q.contains("test me") || q.contains("practice") {
        return quiz_verse(ctx);
    }
    if q.contains("verb")
        || q.contains("grammar")
        || q.contains("tense")
        || q.contains("morph")
        || q.contains("parse")
    {
        return explain_grammar(ctx);
    }
    if q.contains("key word") || q.contains("meaning") || q.contains("vocab") || q.contains("word")
    {
        if let Some(key) = pick_key_word(ctx) {
            return explain_word(ctx, key);
        }
    }

    // 3. Default warm guided walkthrough of the active verse + its standout Greek word
    if let Some(key) = pick_key_word(ctx) {
        let pron = speakable_phonetic(&key.original, &key.transliteration);
        let meaning = best_human_meaning(key);
        let morph = decode_morph(&key.morph);
        if !morph.is_empty() {
            format!(
                "In {}, listen for the Greek word {}, which means {}. Here it shows up as {}.",
                ctx.reference, pron, meaning, morph
            )
        } else {
            format!(
                "In {}, a key Greek word to notice is {}, which means {}.",
                ctx.reference, pron, meaning
            )
        }
    } else {
        format!(
            "We are looking at {}. Pick any verse with Greek words loaded and I will walk you through it.",
            ctx.reference
        )
    }
}

const GREEK_STOP_STRONGS: &[&str] = &[
    "G3588", "G2532", "G1161", "G3361", "G3756", "G1722", "G1519", "G1537", "G1063", "G3754",
    "G846", "G3778", "G3739", "G4771", "G1473", "G1437", "G1487", "G2443", "G1909", "G4314",
    "G5259", "G1223", "G3326", "G575", "G2596", "G4012", "G2228", "G5613", "G3767", "G235",
    "G5037", "G3761", "G3366", "G1510", "G3779", "G3568", "G5101", "G5100",
];

fn is_stop_word(w: &TutorWord) -> bool {
    let s = w.strongs.trim().to_ascii_uppercase();
    if GREEK_STOP_STRONGS.contains(&s.as_str()) {
        return true;
    }
    if w.morph.starts_with("T-")
        || w.morph.starts_with("CONJ")
        || w.morph.starts_with("PREP")
        || w.morph.starts_with("PRT")
    {
        return true;
    }
    w.original.chars().count() < 4
}

fn find_mentioned_word<'a>(ctx: &'a TutorContext, q_lower: &str) -> Option<&'a TutorWord> {
    ctx.words.iter().find(|w| {
        (!w.strongs.is_empty() && q_lower.contains(&w.strongs.to_ascii_lowercase()))
            || (!w.transliteration.is_empty()
                && w.transliteration.len() >= 3
                && q_lower.contains(&w.transliteration.to_ascii_lowercase()))
            || (!w.gloss.is_empty()
                && w.gloss.len() >= 4
                && q_lower.contains(&w.gloss.to_ascii_lowercase()))
    })
}

fn pick_key_word(ctx: &TutorContext) -> Option<&TutorWord> {
    // Prefer meaningful verbs/nouns with clean human meanings, skipping articles and particles.
    let meaningful = |w: &&TutorWord| !is_stop_word(w) && !best_human_meaning(w).is_empty();
    ctx.words
        .iter()
        .find(|w| meaningful(w) && w.morph.starts_with('V'))
        .or_else(|| {
            ctx.words
                .iter()
                .find(|w| meaningful(w) && w.morph.starts_with('N'))
        })
        .or_else(|| ctx.words.iter().find(meaningful))
        .or_else(|| ctx.words.iter().find(|w| !is_stop_word(w)))
        .or_else(|| ctx.words.first())
}

fn explain_word(ctx: &TutorContext, w: &TutorWord) -> String {
    let pron = speakable_phonetic(&w.original, &w.transliteration);
    let meaning = best_human_meaning(w);
    let morph = decode_morph(&w.morph);
    let mut out = format!("In {}, {} means {}.", ctx.reference, pron, meaning);
    if !morph.is_empty() {
        out.push_str(&format!(" Grammatically, it is {morph}."));
    }
    out
}

fn pronounce_verse(ctx: &TutorContext) -> String {
    if ctx.words.is_empty() {
        return format!("No Greek words are loaded for {} yet.", ctx.reference);
    }
    let sample: Vec<String> = ctx
        .words
        .iter()
        .filter(|w| !is_stop_word(w))
        .take(4)
        .map(|w| {
            let p = speakable_phonetic(&w.original, &w.transliteration);
            let m = best_human_meaning(w);
            if m.is_empty() {
                p
            } else {
                format!("{p}, meaning {m}")
            }
        })
        .collect();
    if sample.is_empty() {
        return format!(
            "Here is the opening Greek of {}: {}.",
            ctx.reference,
            ctx.words
                .iter()
                .take(5)
                .map(|w| speakable_phonetic(&w.original, &w.transliteration))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    format!(
        "Here are the key Greek words in {}: {}.",
        ctx.reference,
        sample.join("; ")
    )
}

fn explain_grammar(ctx: &TutorContext) -> String {
    let verbs: Vec<&TutorWord> = ctx
        .words
        .iter()
        .filter(|w| w.morph.starts_with('V'))
        .take(2)
        .collect();
    if verbs.is_empty() {
        if let Some(first) = pick_key_word(ctx) {
            return explain_word(ctx, first);
        }
        return format!(
            "No Greek morphology tags are available for {}.",
            ctx.reference
        );
    }
    let parts: Vec<String> = verbs
        .into_iter()
        .map(|v| {
            let pron = speakable_phonetic(&v.original, &v.transliteration);
            let morph = decode_morph(&v.morph);
            let meaning = best_human_meaning(v);
            format!("{pron}, meaning {meaning}, is {morph}")
        })
        .collect();
    format!("In {}, {}.", ctx.reference, parts.join(", and "))
}

fn quiz_verse(ctx: &TutorContext) -> String {
    if let Some(w) = pick_key_word(ctx) {
        let pron = speakable_phonetic(&w.original, &w.transliteration);
        format!(
            "Quick Greek quiz from {}. What does the Greek word {} mean? Take a guess, or say tell me.",
            ctx.reference, pron
        )
    } else {
        "Open a verse with Greek words loaded to start a vocabulary quiz.".to_owned()
    }
}

/// Decodes common Robinson / OpenGNT Greek morphology codes (e.g. `V-AAI-3S`, `N-NSM`) into clear spoken English.
pub fn decode_morph(code: &str) -> String {
    let c = code.trim().to_ascii_uppercase();
    if c.is_empty() {
        return String::new();
    }
    let parts: Vec<&str> = c.split('-').collect();
    match parts.first().copied().unwrap_or("") {
        "V" => {
            let tvm = parts.get(1).copied().unwrap_or("");
            let mut desc = Vec::new();
            let mut chars = tvm.chars();
            if let Some(t) = chars.next() {
                desc.push(match t {
                    'P' => "present",
                    'I' => "imperfect",
                    'F' => "future",
                    'A' => "aorist",
                    'R' => "perfect",
                    'L' => "pluperfect",
                    _ => "",
                });
            }
            if let Some(v) = chars.next() {
                desc.push(match v {
                    'A' => "active",
                    'M' => "middle",
                    'P' => "passive",
                    'E' | 'D' => "middle/passive",
                    _ => "",
                });
            }
            if let Some(m) = chars.next() {
                desc.push(match m {
                    'I' => "indicative",
                    'S' => "subjunctive",
                    'O' => "optative",
                    'M' => "imperative",
                    'N' => "infinitive",
                    'P' => "participle",
                    _ => "",
                });
            }
            let joined: Vec<&str> = desc.into_iter().filter(|s| !s.is_empty()).collect();
            if joined.is_empty() {
                "a verb".to_owned()
            } else {
                format!("a {} verb", joined.join(" "))
            }
        }
        "N" => {
            let cgn = parts.get(1).copied().unwrap_or("");
            let case = match cgn.chars().next() {
                Some('N') => "nominative ",
                Some('G') => "genitive ",
                Some('D') => "dative ",
                Some('A') => "accusative ",
                Some('V') => "vocative ",
                _ => "",
            };
            format!("a {case}noun")
        }
        "A" => "an adjective".to_owned(),
        "PREP" => "a preposition".to_owned(),
        "CONJ" => "a conjunction".to_owned(),
        "T" => "a definite article".to_owned(),
        _ => String::new(),
    }
}

/// Simple Erasmian-friendly phonetic transliteration fallback when no explicit transliteration is stored.
pub fn phonetic_greek(greek: &str, existing_translit: &str) -> String {
    if !existing_translit.trim().is_empty() {
        return existing_translit.trim().to_owned();
    }
    let mut out = String::new();
    for ch in greek.chars() {
        match ch {
            'α' | 'ά' | 'ἀ' | 'ἁ' | 'ὰ' | 'ᾶ' | 'Α' => out.push('a'),
            'β' | 'Β' => out.push('b'),
            'γ' | 'Γ' => out.push('g'),
            'δ' | 'Δ' => out.push('d'),
            'ε' | 'έ' | 'ἐ' | 'ἑ' | 'ὲ' | 'Ε' => out.push('e'),
            'ζ' | 'Ζ' => out.push('z'),
            'η' | 'ή' | 'ἠ' | 'ἡ' | 'ὴ' | 'ῆ' | 'Η' => out.push_str("ay"),
            'θ' | 'Θ' => out.push_str("th"),
            'ι' | 'ί' | 'ἰ' | 'ἱ' | 'ὶ' | 'ῖ' | 'Ι' => out.push('i'),
            'κ' | 'Κ' => out.push('k'),
            'λ' | 'Λ' => out.push('l'),
            'μ' | 'Μ' => out.push('m'),
            'ν' | 'Ν' => out.push('n'),
            'ξ' | 'Ξ' => out.push('x'),
            'ο' | 'ό' | 'ὀ' | 'ὁ' | 'ὸ' | 'Ο' => out.push('o'),
            'π' | 'Π' => out.push('p'),
            'ρ' | 'ῥ' | 'Ρ' => out.push('r'),
            'σ' | 'ς' | 'Σ' => out.push('s'),
            'τ' | 'Τ' => out.push('t'),
            'υ' | 'ύ' | 'ὐ' | 'ὑ' | 'ὺ' | 'ῦ' | 'Υ' => out.push('u'),
            'φ' | 'Φ' => out.push_str("ph"),
            'χ' | 'Χ' => out.push_str("ch"),
            'ψ' | 'Ψ' => out.push_str("ps"),
            'ω' | 'ώ' | 'ὠ' | 'ὡ' | 'ὼ' | 'ῶ' | 'Ω' => out.push('o'),
            c if c.is_ascii_alphanumeric() || c == ' ' => out.push(c),
            _ => {}
        }
    }
    if out.is_empty() {
        greek.to_owned()
    } else {
        out
    }
}

/// Converts accented Latin transliterations (like `mḗ`, `paideía`) into clean plain-English
/// phonetics that English-cloned TTS voices pronounce naturally.
pub fn speakable_phonetic(greek: &str, existing_translit: &str) -> String {
    let raw = phonetic_greek(greek, existing_translit);
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            'á' | 'à' | 'â' | 'ā' | 'ă' | 'Á' => out.push('a'),
            'é' | 'è' | 'ê' | 'ě' | 'É' => out.push('e'),
            'ḗ' | 'ē' | 'Ē' => out.push_str("ay"),
            'í' | 'ì' | 'î' | 'ī' | 'Í' => out.push('i'),
            'ó' | 'ò' | 'ô' | 'ō' | 'ṓ' | 'Ó' => out.push('o'),
            'ú' | 'ù' | 'û' | 'ū' | 'Ú' => out.push('u'),
            c if c.is_ascii_alphanumeric() || c == ' ' || c == '-' => out.push(c),
            _ => {}
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        raw
    } else {
        trimmed.to_owned()
    }
}

/// Strips Strong's dictionary markup (nested parentheticals, Strong's IDs, raw Greek Unicode,
/// abbreviations like `i.e.` / `fig.`) into a concise, natural spoken English meaning.
pub fn humanize_definition(raw: &str) -> String {
    // 1. Strip all nested parentheticals (...)
    let mut no_parens = String::with_capacity(raw.len());
    let mut depth = 0u32;
    for ch in raw.chars() {
        match ch {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => no_parens.push(ch),
            _ => {}
        }
    }

    // 2. Remove Strong's codes (G1234 / H1234), raw Greek script, and dictionary tokens
    let mut words = Vec::new();
    for tok in no_parens.split_whitespace() {
        let stripped = tok.trim_matches(|c: char| matches!(c, '"' | '\'' | ':' | ';' | ',' | '.'));
        if stripped.is_empty() {
            continue;
        }
        let is_strongs = stripped.len() >= 2
            && matches!(stripped.as_bytes()[0], b'G' | b'H' | b'g' | b'h')
            && stripped[1..].bytes().all(|b| b.is_ascii_digit());
        if is_strongs {
            continue;
        }
        if stripped.chars().any(|c| {
            ('\u{0370}'..='\u{03FF}').contains(&c) || ('\u{1F00}'..='\u{1FFF}').contains(&c)
        }) {
            continue;
        }
        let lower = stripped.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "i.e" | "e.g" | "fig" | "lit" | "etc" | "x" | "adverb" | "conjunction" | "properly"
        ) {
            continue;
        }
        words.push(tok);
    }

    let joined = words.join(" ");
    // Take first concise natural clause before `;` or `.`
    let clause = joined
        .split(';')
        .next()
        .unwrap_or(&joined)
        .split('.')
        .next()
        .unwrap_or(&joined)
        .trim()
        .trim_matches(|c: char| matches!(c, ',' | ':' | ';' | '-' | '"' | '\''))
        .trim();

    if clause.len() > 95 {
        clause
            .chars()
            .take(95)
            .collect::<String>()
            .trim_end()
            .to_owned()
    } else {
        clause.to_owned()
    }
}

fn best_human_meaning(w: &TutorWord) -> String {
    let g = humanize_definition(&w.gloss);
    if !g.is_empty() {
        return g;
    }
    let d = humanize_definition(&w.definition);
    if !d.is_empty() {
        return d;
    }
    "a key biblical term".to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn john_3_16_ctx() -> TutorContext {
        TutorContext {
            reference: "John 3:16".into(),
            verse_text: "For God so loved the world, that he gave his only begotten Son.".into(),
            words: vec![
                TutorWord {
                    original: "ἠγάπησεν".into(),
                    transliteration: "egapesen".into(),
                    lemma: "ἀγαπάω".into(),
                    strongs: "G25".into(),
                    morph: "V-AAI-3S".into(),
                    gloss: "loved".into(),
                    definition: "to love with steadfast, self-giving devotion".into(),
                },
                TutorWord {
                    original: "κόσμον".into(),
                    transliteration: "kosmon".into(),
                    lemma: "κόσμος".into(),
                    strongs: "G2889".into(),
                    morph: "N-ASM".into(),
                    gloss: "world".into(),
                    definition: "the ordered universe or humanity".into(),
                },
            ],
        }
    }

    #[test]
    fn decodes_robinson_greek_morphology_codes() {
        assert_eq!(decode_morph("V-AAI-3S"), "a aorist active indicative verb");
        assert_eq!(
            decode_morph("V-PAP-NSM"),
            "a present active participle verb"
        );
        assert_eq!(decode_morph("N-ASM"), "a accusative noun");
    }

    #[test]
    fn offline_tutor_explains_grammar_pronunciation_and_quiz() {
        let ctx = john_3_16_ctx();
        let gram = answer_turn(&ctx, "Break down the grammar", None);
        assert!(gram.contains("aorist active indicative"), "{gram}");
        assert!(gram.contains("egapesen"), "{gram}");

        let pron = answer_turn(&ctx, "Pronounce the Greek", None);
        assert!(pron.contains("egapesen"), "{pron}");
        assert!(pron.contains("kosmon"), "{pron}");

        let quiz = answer_turn(&ctx, "Quiz me on this verse", None);
        assert!(quiz.contains("Quick Greek quiz"), "{quiz}");

        let specific = answer_turn(&ctx, "What does kosmon mean?", None);
        assert!(specific.contains("kosmon"), "{specific}");
        assert!(specific.contains("accusative noun"), "{specific}");
    }

    #[test]
    fn humanizes_strongs_markup_and_skips_particles_in_proverbs() {
        let ctx = TutorContext {
            reference: "Proverbs 23:4".into(),
            verse_text: "Do not wear yourself out to get rich.".into(),
            words: vec![
                TutorWord {
                    original: "μὴ".into(),
                    transliteration: "mḗ".into(),
                    lemma: "μή".into(),
                    strongs: "G3361".into(),
                    morph: String::new(),
                    gloss: "(adverb) not, (conjunction) lest".into(),
                    definition: "(adverb) not, (conjunction) lest; also (as an interrogative implying a negative answer (whereas G3756 (οὐ) expects an affirmative one)) whether.".into(),
                },
                TutorWord {
                    original: "πλουσίῳ".into(),
                    transliteration: "plousíos".into(),
                    lemma: "πλούσιος".into(),
                    strongs: "G4145".into(),
                    morph: String::new(),
                    gloss: "wealthy (literally or figuratively)".into(),
                    definition: "wealthy; abounding with".into(),
                },
            ],
        };
        let quiz = offline_greek_reply(&ctx, "Quiz me on a Greek word");
        assert!(quiz.contains("plousios"), "should skip particle μὴ: {quiz}");
        assert!(
            !quiz.contains("μὴ"),
            "should not emit raw Greek in spoken reply: {quiz}"
        );

        let answer = offline_greek_reply(&ctx, "tell me");
        assert!(answer.contains("wealthy"), "{answer}");
        assert!(
            !answer.contains('('),
            "should strip parentheticals: {answer}"
        );
        assert!(
            !answer.contains("G3756"),
            "should strip Strong's codes: {answer}"
        );
    }

    #[test]
    fn system_prompt_isolates_to_active_passage_and_greek_words() {
        let ctx = john_3_16_ctx();
        let prompt = build_greek_system_prompt(&ctx);
        assert!(prompt.contains("STRICTLY within the active passage"));
        assert!(prompt.contains("John 3:16"));
        assert!(prompt.contains("G25"));
    }
}
