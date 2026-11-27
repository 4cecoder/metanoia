package com.bytecats.metanoia.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AssetPacksTest {

    @Test
    fun parsesResolvedLayerPacksAndModels() {
        val r = AssetPacks.parse(
            """{"content_dir":"/data/files/content","models_dir":"/obb","versions":{"content-orthodox":2,"lexicon":1,"models":5},"errors":[]}""",
        )
        assertEquals("/data/files/content", r.contentDir)
        assertEquals("/obb", r.modelsDir)
        assertEquals(
            PackVersions(
                contentOrthodox = 2,
                lexicon = 1,
                models = 5,
                layers = mapOf("content-orthodox" to 2, "lexicon" to 1),
            ),
            r.versions,
        )
        assertTrue(r.errors.isEmpty())
        assertTrue(r.hasContent)
        assertTrue(r.hasLexicon)
    }

    @Test
    fun parsesMissingTiersAndErrors() {
        val r = AssetPacks.parse(
            """{"content_dir":null,"models_dir":null,"versions":{"content-orthodox":null,"lexicon":null,"models":null},"errors":["/obb/patch.4.x.content-orthodox.obb: bad zip"]}""",
        )
        assertNull(r.contentDir)
        assertNull(r.modelsDir)
        assertEquals(PackVersions(), r.versions)
        assertEquals(listOf("/obb/patch.4.x.content-orthodox.obb: bad zip"), r.errors)
        assertFalse(r.hasContent)
        assertFalse(r.hasLexicon)
    }

    @Test
    fun unavailableReasonIsReported() {
        val r = PackResolution.unavailable("no OBB directory on this device")
        assertFalse(r.hasContent)
        assertFalse(r.hasLexicon)
        assertEquals(listOf("no OBB directory on this device"), r.errors)
    }
}
