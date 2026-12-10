//! Offline, verse-grounded Koine Greek & Scripture live voice tutor.
//!
//! Strictly isolated to the active passage (`TutorContext`: verse text, Greek interlinear words,
//! Strong's numbers, morphology tags, and lexicon definitions). Works 100% offline out of the box
//! via deterministic Greek parsing + pronunciation + quiz synthesis, and optionally upgrades to
//! any local OpenAI-compatible / edge LLM via `metanoia-llm` when configured.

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
        let pron = phonetic_greek(&key.original, &key.transliteration);
        let morph = decode_morph(&key.morph);
        let morph_part = if morph.is_empty() {
            String::new()
        } else {
            format!(" It appears here as {morph}.")
        };
        let def_part = if key.definition.is_empty() {
            String::new()
        } else {
            format!(
                " In Koine Greek, it carries the sense of {}.",
                clean_def(&key.definition)
            )
        };
        format!(
            "In {}, a standout Greek word is {}, pronounced {}. It translates as '{}'.{}{} Ask me to pronounce the full Greek line, parse the verbs, or quiz you!",
            ctx.reference, key.original, pron, key.gloss, morph_part, def_part
        )
    } else {
        format!(
            "We are studying {}: \"{}\". Select a New Testament verse with Greek words loaded to unpack its original Greek lemma, pronunciation, and grammar.",
            ctx.reference, ctx.verse_text
        )
    }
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
    // Prefer verbs or nouns with rich definitions over articles/conjunctions.
    ctx.words
        .iter()
        .find(|w| w.morph.starts_with('V') && !w.definition.is_empty())
        .or_else(|| {
            ctx.words
                .iter()
                .find(|w| w.morph.starts_with('N') && !w.definition.is_empty())
        })
        .or_else(|| ctx.words.iter().find(|w| !w.definition.is_empty()))
        .or_else(|| ctx.words.first())
}

fn explain_word(ctx: &TutorContext, w: &TutorWord) -> String {
    let pron = phonetic_greek(&w.original, &w.transliteration);
    let morph = decode_morph(&w.morph);
    let mut out = format!(
        "In {}, {} is pronounced {}, from the root lemma {} ({}). It is translated '{}'.",
        ctx.reference,
        w.original,
        pron,
        if w.lemma.is_empty() {
            &w.original
        } else {
            &w.lemma
        },
        if w.strongs.is_empty() {
            "Greek"
        } else {
            &w.strongs
        },
        w.gloss
    );
    if !morph.is_empty() {
        out.push_str(&format!(" Grammatically, it is {morph}."));
    }
    if !w.definition.is_empty() {
        out.push_str(&format!(
            " Its core meaning is {}.",
            clean_def(&w.definition)
        ));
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
        .take(6)
        .map(|w| {
            let p = phonetic_greek(&w.original, &w.transliteration);
            format!("{p} ({})", w.gloss)
        })
        .collect();
    format!(
        "Here is how the opening Greek of {} sounds, word by word: {}. Try repeating those aloud, then ask me to parse the main verb!",
        ctx.reference,
        sample.join(", ")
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
            let pron = phonetic_greek(&v.original, &v.transliteration);
            let morph = decode_morph(&v.morph);
            format!(
                "{} (pronounced {}, '{}') is {}",
                v.original, pron, v.gloss, morph
            )
        })
        .collect();
    format!(
        "Looking at the Greek grammar in {}: {}. Notice how the tense and voice shape the action of the verse.",
        ctx.reference,
        parts.join("; while ")
    )
}

fn quiz_verse(ctx: &TutorContext) -> String {
    if let Some(w) = pick_key_word(ctx) {
        let pron = phonetic_greek(&w.original, &w.transliteration);
        format!(
            "Quick Greek quiz from {}! What does the Greek word {}, pronounced {}, mean in this verse? Take a guess out loud, or say 'tell me' for the answer.",
            ctx.reference, w.original, pron
        )
    } else {
        format!(
            "Open a verse with Greek interlinear words in {} to start a quick vocabulary quiz.",
            ctx.reference
        )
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

fn clean_def(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_owned()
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
        assert!(specific.contains("G2889"), "{specific}");
        assert!(specific.contains("accusative noun"), "{specific}");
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
