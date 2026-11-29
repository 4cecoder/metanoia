package com.bytecats.metanoia.core

import android.content.Context
import org.json.JSONObject

/**
 * Pack versions that were found and accepted. Null when a pack is missing or
 * every candidate was rejected.
 *
 * @property contentOrthodox Version of the `content-orthodox` layer pack (`core.db`, witnesses, `index.db`).
 * @property lexicon Version of the `lexicon` layer pack (`lexicon-*.db`).
 * @property models Version of the `models` OBB pack.
 * @property layers All accepted content layer pack versions keyed by `pack_id`.
 */
data class PackVersions(
    val contentOrthodox: Int? = null,
    val lexicon: Int? = null,
    val models: Int? = null,
    val layers: Map<String, Int> = emptyMap(),
)

/**
 * Outcome of pack resolution.
 *
 * @property contentDir Path to the extracted, verified sharded content directory (`files/content`).
 *   Null when `content-orthodox` is not installed.
 * @property modelsDir Directory holding the chosen models OBB. Models are read in place, never extracted.
 * @property errors One message per rejected or failed candidate. Shown in settings, not fatal.
 */
data class PackResolution(
    val contentDir: String?,
    val modelsDir: String?,
    val versions: PackVersions,
    val errors: List<String>,
) {
    val hasContent: Boolean get() = contentDir != null
    val hasLexicon: Boolean get() = versions.lexicon != null

    companion object {
        fun unavailable(reason: String) = PackResolution(
            contentDir = null,
            modelsDir = null,
            versions = PackVersions(),
            errors = listOf(reason),
        )
    }
}

/**
 * Resolves the content layer packs (`content-orthodox`, `lexicon`, ...) and models pack
 * for this app (`context.obbDir`). The Rust side verifies and extracts `.db` shards into
 * `files/content`; this object locates the directories and parses the result. It never
 * throws for a bad pack.
 */
object AssetPacks {
    const val PACK_CONTENT_ORTHODOX = "content-orthodox"
    const val PACK_LEXICON = "lexicon"

    /** Resolves packs. Call on a background thread: content shards may be extracted. */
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

    /**
     * Parses the JSON contract:
     * `{content_dir, models_dir, versions: {"content-orthodox", "lexicon", "models", ...}, errors}`.
     */
    fun parse(json: String): PackResolution {
        val o = JSONObject(json)
        val versions = o.getJSONObject("versions")
        val errors = o.getJSONArray("errors")
        val layers = buildMap {
            val keys = versions.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                if (key == "models") continue
                versions.optIntOrNull(key)?.let { put(key, it) }
            }
        }
        return PackResolution(
            contentDir = o.optStringOrNull("content_dir"),
            modelsDir = o.optStringOrNull("models_dir"),
            versions = PackVersions(
                contentOrthodox = versions.optIntOrNull(PACK_CONTENT_ORTHODOX),
                lexicon = versions.optIntOrNull(PACK_LEXICON),
                models = versions.optIntOrNull("models"),
                layers = layers,
            ),
            errors = List(errors.length()) { errors.getString(it) },
        )
    }
}

private fun JSONObject.optStringOrNull(key: String): String? = if (isNull(key)) null else getString(key)

private fun JSONObject.optIntOrNull(key: String): Int? = if (isNull(key)) null else getInt(key)
