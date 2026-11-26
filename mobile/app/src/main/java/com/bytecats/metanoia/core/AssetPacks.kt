package com.bytecats.metanoia.core

import android.content.Context
import org.json.JSONObject

/** Pack versions that were found and accepted. Null when a tier is missing or every candidate was rejected. */
data class PackVersions(val content: Int?, val models: Int?)

/**
 * Outcome of pack resolution.
 *
 * @property contentDb Path to the extracted, verified content DB (`files/content.db`). Null when not installed.
 * @property modelsDir Directory holding the chosen models OBB. Models are read in place, never extracted.
 * @property errors One message per rejected or failed candidate. Shown in settings, not fatal.
 */
data class PackResolution(
    val contentDb: String?,
    val modelsDir: String?,
    val versions: PackVersions,
    val errors: List<String>,
) {
    val hasContent: Boolean get() = contentDb != null

    companion object {
        fun unavailable(reason: String) = PackResolution(
            contentDb = null,
            modelsDir = null,
            versions = PackVersions(null, null),
            errors = listOf(reason),
        )
    }
}

/**
 * Resolves the content and models packs for this app (`context.obbDir`). The Rust
 * side does the file work; this object locates the directories and parses the
 * result. It never throws for a bad pack.
 */
object AssetPacks {

    /** Resolves packs. Call on a background thread: the content DB may be copied. */
    fun resolve(context: Context): PackResolution {
        val obbDir = context.obbDir?.absolutePath
            ?: return PackResolution.unavailable("no OBB directory on this device")
        val json = NativeCore.resolvePacks(
            obbDir = obbDir,
            filesDir = context.filesDir.absolutePath,
            packageName = context.packageName,
        )
        return parse(json)
    }

    /** Parses the JSON contract: `{content_db, models_dir, versions: {content, models}, errors}`. */
    fun parse(json: String): PackResolution {
        val o = JSONObject(json)
        val versions = o.getJSONObject("versions")
        val errors = o.getJSONArray("errors")
        return PackResolution(
            contentDb = o.optStringOrNull("content_db"),
            modelsDir = o.optStringOrNull("models_dir"),
            versions = PackVersions(
                content = versions.optIntOrNull("content"),
                models = versions.optIntOrNull("models"),
            ),
            errors = List(errors.length()) { errors.getString(it) },
        )
    }
}

private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else getString(key)

private fun JSONObject.optIntOrNull(key: String): Int? = if (isNull(key)) null else getInt(key)
