package com.bytecats.metanoia.core

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AssetPacksTest {

    @Test
    fun parsesResolvedContentAndModels() {
        val r = AssetPacks.parse(
            """{"content_db":"/data/files/content.db","models_dir":"/obb","versions":{"content":2,"models":5},"errors":[]}""",
        )
        assertEquals("/data/files/content.db", r.contentDb)
        assertEquals("/obb", r.modelsDir)
        assertEquals(PackVersions(content = 2, models = 5), r.versions)
        assertTrue(r.errors.isEmpty())
        assertTrue(r.hasContent)
    }

    @Test
    fun parsesMissingTiersAndErrors() {
        val r = AssetPacks.parse(
            """{"content_db":null,"models_dir":null,"versions":{"content":null,"models":null},"errors":["/obb/patch.4.x.obb: bad zip"]}""",
        )
        assertNull(r.contentDb)
        assertNull(r.modelsDir)
        assertEquals(PackVersions(null, null), r.versions)
        assertEquals(listOf("/obb/patch.4.x.obb: bad zip"), r.errors)
        assertFalse(r.hasContent)
    }

    @Test
    fun unavailableReasonIsReported() {
        val r = PackResolution.unavailable("no OBB directory on this device")
        assertFalse(r.hasContent)
        assertEquals(listOf("no OBB directory on this device"), r.errors)
    }
}
