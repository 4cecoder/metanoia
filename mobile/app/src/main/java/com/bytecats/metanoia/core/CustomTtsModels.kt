package com.bytecats.metanoia.core

import org.json.JSONObject

/** Live custom Qwen3 narration telemetry reported by `CoreHandle.ttsProgressJson()`. */
data class TtsProgress(
    val active: Boolean = false,
    val voice: String = "",
    val stage: String = "",
    val detail: String = "",
    val verseNumber: Int = 0,
    val verseIndex: Int = 0,
    val verseTotal: Int = 0,
    val audioSecs: Float = 0f,
    val elapsedSecs: Float = 0f,
    val cached: Boolean = false,
    val chunks: Int = 0,
    val error: String? = null,
) {
    companion object {
        fun fromJson(json: String): TtsProgress {
            val o = JSONObject(json)
            return TtsProgress(
                active = o.optBoolean("active", false),
                voice = o.optString("voice", ""),
                stage = o.optString("stage", ""),
                detail = o.optString("detail", ""),
                verseNumber = o.optInt("verse_number", 0),
                verseIndex = o.optInt("verse_index", 0),
                verseTotal = o.optInt("verse_total", 0),
                audioSecs = o.optDouble("audio_secs", 0.0).toFloat(),
                elapsedSecs = o.optDouble("elapsed_secs", 0.0).toFloat(),
                cached = o.optBoolean("cached", false),
                chunks = o.optInt("chunks", 0),
                error = o.optString("error").takeIf { it.isNotBlank() && it != "null" },
            )
        }
    }
}

/** Hardware & Tensor G4 profile reported by `NativeCore.hardwareInfoJson()`. */
data class HardwareInfo(
    val soc: String,
    val arch: String,
    val totalCores: Int,
    val perfCores: Int,
    val perfCoreIds: List<Int>,
    val neonDotprod: Boolean,
    val neonI8mm: Boolean,
    val neonFp16: Boolean,
    val affinitySupported: Boolean,
    val backend: String,
    val tpuNote: String,
) {
    companion object {
        fun fromJson(json: String): HardwareInfo {
            val o = JSONObject(json)
            val ids = o.optJSONArray("perf_core_ids")?.let { a ->
                List(a.length()) { a.getInt(it) }
            }.orEmpty()
            return HardwareInfo(
                soc = o.optString("soc", "unknown"),
                arch = o.optString("arch", "aarch64"),
                totalCores = o.optInt("total_cores", 1),
                perfCores = o.optInt("perf_cores", 1),
                perfCoreIds = ids,
                neonDotprod = o.optBoolean("neon_dotprod", false),
                neonI8mm = o.optBoolean("neon_i8mm", false),
                neonFp16 = o.optBoolean("neon_fp16", false),
                affinitySupported = o.optBoolean("affinity_supported", false),
                backend = o.optString("backend", "Rust Q8_0"),
                tpuNote = o.optString("tpu_note", ""),
            )
        }
    }
}

/** Registering a voice invalidates its prepared clone and every cached verse. */
internal data class VoiceTranscript(val original: String) {
    fun changed(text: String): Boolean = text.trim() != original

    companion object {
        fun fromRegistry(json: String, name: String): VoiceTranscript {
            val entry = JSONObject(json).getJSONObject(name)
            return VoiceTranscript(if (entry.isNull("text")) "" else entry.getString("text").trim())
        }
    }
}

data class CustomVoiceEntry(
    val name: String,
    val clone: Boolean,
    val hasTranscript: Boolean,
    val prepCached: Boolean,
)

/** Model and custom voice status reported by `NativeCore.ttsStatusJson()`. */
data class CustomTtsStatus(
    val modelsDir: String,
    val voicesDir: String,
    val talkerFile: String,
    val codecFile: String,
    val talkerPresent: Boolean,
    val talkerBytes: Long,
    val codecPresent: Boolean,
    val codecBytes: Long,
    val ready: Boolean,
    val voices: List<CustomVoiceEntry>,
) {
    companion object {
        fun fromJson(json: String): CustomTtsStatus {
            val o = JSONObject(json)
            val arr = o.optJSONArray("voices")
            val voices = if (arr == null) {
                emptyList()
            } else {
                List(arr.length()) { i ->
                    val v = arr.getJSONObject(i)
                    CustomVoiceEntry(
                        name = v.getString("name"),
                        clone = v.optBoolean("clone", false),
                        hasTranscript = v.optBoolean("has_transcript", false),
                        prepCached = v.optBoolean("prep_cached", false),
                    )
                }
            }
            return CustomTtsStatus(
                modelsDir = o.optString("models_dir", ""),
                voicesDir = o.optString("voices_dir", ""),
                talkerFile = o.optString("talker_file", ""),
                codecFile = o.optString("codec_file", ""),
                talkerPresent = o.optBoolean("talker_present", false),
                talkerBytes = o.optLong("talker_bytes", 0L),
                codecPresent = o.optBoolean("codec_present", false),
                codecBytes = o.optLong("codec_bytes", 0L),
                ready = o.optBoolean("ready", false),
                voices = voices,
            )
        }
    }
}
