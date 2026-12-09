package com.bytecats.metanoia.core

import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DownloadModelsTest {

    @Test
    fun parsesModelPresetsAndResumablePartials() {
        val json = """
            [
              {
                "id": "whisper_tiny_gguf",
                "label": "Whisper Tiny Verifier (Q8_0 GGUF)",
                "file_name": "model-tiny-q80.gguf",
                "url": "https://huggingface.co/lmz/candle-whisper/resolve/main/model-tiny-q80.gguf",
                "sha256": "abc",
                "size_bytes": 41841632,
                "installed": false,
                "installed_bytes": 0,
                "partial_bytes": 4194304
              }
            ]
        """.trimIndent()
        val list = ModelPreset.listFromJson(json)
        assertEquals(1, list.size)
        assertFalse(list[0].installed)
        assertEquals(4_194_304L, list[0].partialBytes)
    }

    @Test
    fun parsesMediaGrabDownloadJobWithWaveformMetadata() {
        val json = """
            [
              {
                "id": "dl-1",
                "kind": "mediagrab",
                "title": "Sample Sermon",
                "url": "https://youtu.be/abc12345678",
                "stage": "Ready to trim",
                "status": "completed",
                "bytes_done": 0,
                "bytes_total": 0,
                "output_path": "/cache/clip.wav",
                "error": null,
                "metadata": {
                  "wav_path": "/cache/clip.wav",
                  "title": "Sample Sermon",
                  "author": "Speaker",
                  "duration_secs": 30.0,
                  "suggested_start": 4.5,
                  "suggested_end": 19.5,
                  "peaks": [0.1, 0.5, 0.8, 0.3]
                }
              }
            ]
        """.trimIndent()
        val jobs = DownloadJob.listFromJson(json)
        assertEquals(1, jobs.size)
        assertFalse(jobs[0].isActive)
        val a = jobs[0].analysis
        assertNotNull(a)
        assertEquals(30.0f, a!!.durationSecs, 0.01f)
        assertEquals(4.5f, a.suggestedStart, 0.01f)
        assertEquals(19.5f, a.suggestedEnd, 0.01f)
        assertEquals(4, a.peaks.size)
    }

    @Test
    fun singleVersePlaybackAndVoiceTestActionsMatchRustWireContract() {
        val speak = JSONObject(CoreAction.ttsSpeakVerse(16))
        assertEquals("tts_speak_verse", speak.getString("type"))
        assertEquals(16, speak.getInt("number"))

        val testVoice = JSONObject(CoreAction.ttsTestVoice())
        assertEquals("tts_test_voice", testVoice.getString("type"))

        val speakText = JSONObject(CoreAction.ttsSpeakText("In the beginning"))
        assertEquals("tts_speak_text", speakText.getString("type"))
        assertEquals("In the beginning", speakText.getString("text"))
        assertTrue(CoreAction.ttsPlayFrom(1).contains("\"tts_play_from\""))
    }
}
