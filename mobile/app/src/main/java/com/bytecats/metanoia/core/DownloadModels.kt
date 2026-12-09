package com.bytecats.metanoia.core

import org.json.JSONArray
import org.json.JSONObject

data class ModelPreset(
    val id: String,
    val label: String,
    val fileName: String,
    val url: String,
    val sha256: String,
    val sizeBytes: Long,
    val installed: Boolean,
    val installedBytes: Long,
    val partialBytes: Long,
) {
    companion object {
        fun listFromJson(json: String): List<ModelPreset> {
            val arr = JSONArray(json)
            return List(arr.length()) { i ->
                val o = arr.getJSONObject(i)
                ModelPreset(
                    id = o.optString("id"),
                    label = o.optString("label"),
                    fileName = o.optString("file_name"),
                    url = o.optString("url"),
                    sha256 = o.optString("sha256"),
                    sizeBytes = o.optLong("size_bytes", 0L),
                    installed = o.optBoolean("installed", false),
                    installedBytes = o.optLong("installed_bytes", 0L),
                    partialBytes = o.optLong("partial_bytes", 0L),
                )
            }
        }
    }
}

data class WavAnalysis(
    val wavPath: String,
    val durationSecs: Float,
    val suggestedStart: Float,
    val suggestedEnd: Float,
    val peaks: List<Float>,
    val title: String? = null,
    val author: String? = null,
) {
    companion object {
        fun fromJsonObject(o: JSONObject): WavAnalysis {
            val p = o.optJSONArray("peaks")
            val peaks = if (p == null) {
                emptyList()
            } else {
                List(p.length()) { p.getDouble(it).toFloat() }
            }
            return WavAnalysis(
                wavPath = o.optString("wav_path"),
                durationSecs = o.optDouble("duration_secs", 0.0).toFloat(),
                suggestedStart = o.optDouble("suggested_start", 0.0).toFloat(),
                suggestedEnd = o.optDouble("suggested_end", 0.0).toFloat(),
                peaks = peaks,
                title = o.optString("title").takeIf { it.isNotBlank() && it != "null" },
                author = o.optString("author").takeIf { it.isNotBlank() && it != "null" },
            )
        }

        fun fromJson(json: String): WavAnalysis = fromJsonObject(JSONObject(json))
    }
}

data class DownloadJob(
    val id: String,
    val kind: String,
    val title: String,
    val url: String,
    val stage: String,
    val status: String,
    val bytesDone: Long,
    val bytesTotal: Long,
    val outputPath: String?,
    val error: String?,
    val analysis: WavAnalysis?,
) {
    val isActive: Boolean get() = status == "queued" || status == "running"

    companion object {
        fun listFromJson(json: String): List<DownloadJob> {
            val arr = JSONArray(json)
            return List(arr.length()) { i ->
                val o = arr.getJSONObject(i)
                val meta = o.optJSONObject("metadata")
                val analysis = meta?.takeIf { it.has("wav_path") }?.let { WavAnalysis.fromJsonObject(it) }
                DownloadJob(
                    id = o.optString("id"),
                    kind = o.optString("kind"),
                    title = o.optString("title"),
                    url = o.optString("url"),
                    stage = o.optString("stage"),
                    status = o.optString("status"),
                    bytesDone = o.optLong("bytes_done", 0L),
                    bytesTotal = o.optLong("bytes_total", 0L),
                    outputPath = o.optString("output_path").takeIf { it.isNotBlank() && it != "null" },
                    error = o.optString("error").takeIf { it.isNotBlank() && it != "null" },
                    analysis = analysis,
                )
            }
        }
    }
}
