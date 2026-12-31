package com.bytecats.metanoia.core

import com.bytecats.metanoia.reader.VoiceRecorder
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CustomTtsModelsTest {
    @Test
    fun unchangedTranscriptPreservesPreparedVoiceAndVerseCache() {
        val registry = """{"one":{"text":" Hello "},"two":{"text":null},"three":{}}"""
        val saved = VoiceTranscript.fromRegistry(registry, "one")
        assertEquals("Hello", saved.original)
        assertFalse(saved.changed("Hello  "))
        assertTrue(saved.changed("hello"))
        assertTrue(saved.changed(""))
        for (name in listOf("two", "three")) {
            val blank = VoiceTranscript.fromRegistry(registry, name)
            assertFalse(blank.changed("  "))
            assertTrue(blank.changed("Hello"))
        }
    }


    @Test
    fun parsesTensorG4HardwareInfo() {
        val json = """
            {
              "soc": "Google Tensor G4",
              "arch": "aarch64",
              "total_cores": 8,
              "perf_cores": 4,
              "perf_core_ids": [4, 5, 6, 7],
              "neon_dotprod": true,
              "neon_i8mm": true,
              "neon_fp16": true,
              "affinity_supported": true,
              "backend": "Rust Q8_0 (NEON dotprod+i8mm, 4/8 P-cores pinned)",
              "tpu_note": "Tensor TPU only accepts AOT LiteRT graphs."
            }
        """.trimIndent()
        val hw = HardwareInfo.fromJson(json)
        assertEquals("Google Tensor G4", hw.soc)
        assertEquals(8, hw.totalCores)
        assertEquals(4, hw.perfCores)
        assertEquals(listOf(4, 5, 6, 7), hw.perfCoreIds)
        assertTrue(hw.neonDotprod)
        assertTrue(hw.neonI8mm)
        assertTrue(hw.affinitySupported)
    }

    @Test
    fun parsesCustomTtsStatus() {
        val json = """
            {
              "models_dir": "/data/user/0/com.bytecats.metanoia/files/models",
              "voices_dir": "/data/user/0/com.bytecats.metanoia/files/voices",
              "talker_file": "qwen-talker-0.6b-base-Q8_0.gguf",
              "codec_file": "qwen-tokenizer-12hz-Q8_0.gguf",
              "talker_present": true,
              "talker_bytes": 680000000,
              "codec_present": false,
              "codec_bytes": 0,
              "ready": false,
              "voices": [
                {"name": "default", "clone": false, "has_transcript": false, "prep_cached": true},
                {"name": "fr_seraphim", "clone": true, "has_transcript": true, "prep_cached": false}
              ]
            }
        """.trimIndent()
        val st = CustomTtsStatus.fromJson(json)
        assertFalse(st.ready)
        assertTrue(st.talkerPresent)
        assertFalse(st.codecPresent)
        assertEquals(2, st.voices.size)
        assertEquals("fr_seraphim", st.voices[1].name)
        assertTrue(st.voices[1].clone)
        assertTrue(st.voices[1].hasTranscript)
        assertFalse(st.voices[1].prepCached)
    }

    @Test
    fun writesValidRiffWavHeader() {
        val tmp = File.createTempFile("metanoia_wav_test_", ".wav")
        try {
            val pcm = ByteArray(480) // 10 ms at 24 kHz 16-bit mono
            VoiceRecorder.writeWav(pcm, VoiceRecorder.SAMPLE_RATE, tmp)
            val bytes = tmp.readBytes()
            assertEquals(44 + pcm.size, bytes.size)
            assertEquals("RIFF", String(bytes, 0, 4, Charsets.US_ASCII))
            assertEquals("WAVE", String(bytes, 8, 4, Charsets.US_ASCII))
            assertEquals("data", String(bytes, 36, 4, Charsets.US_ASCII))
        } finally {
            tmp.delete()
        }
    }

    @Test
    fun parsesLiveTtsProgressTelemetry() {
        val json = """
            {
              "active": true,
              "voice": "scourby",
              "stage": "Streaming voice",
              "detail": "3.4s audio · 1.1x RTF · chunk 4",
              "verse_number": 16,
              "verse_index": 2,
              "verse_total": 10,
              "audio_secs": 3.4,
              "elapsed_secs": 3.7,
              "cached": false,
              "chunks": 4,
              "error": null
            }
        """.trimIndent()
        val p = TtsProgress.fromJson(json)
        assertTrue(p.active)
        assertEquals("scourby", p.voice)
        assertEquals("Streaming voice", p.stage)
        assertEquals(16, p.verseNumber)
        assertEquals(2, p.verseIndex)
        assertEquals(10, p.verseTotal)
        assertEquals(4, p.chunks)
        assertFalse(p.cached)
    }
}
