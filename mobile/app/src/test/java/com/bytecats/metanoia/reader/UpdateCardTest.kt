package com.bytecats.metanoia.reader

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateCardTest {

    @Test
    fun newerReleaseComparesDatesNumerically() {
        assertTrue(newerRelease("2026.11.30", "2026.12.01"))
        assertTrue(newerRelease("2026.9.5", "2026.10.1"))   // not string order
        assertTrue(newerRelease("2026.11.30-g3a38858", "2026.12.1"))
        assertFalse(newerRelease("2026.11.30", "2026.11.30"))
        assertFalse(newerRelease("2026.12.01", "2026.11.30"))
    }

    @Test
    fun newerReleaseFalseForMalformedInput() {
        assertFalse(newerRelease("unknown", "2026.12.01"))
        assertFalse(newerRelease("2026.11.30", "latest"))
        assertFalse(newerRelease("2026.13.01", "2026.12.01"))
        assertFalse(newerRelease("2026.11.30", ""))
    }

    @Test
    fun parsesLatestReleaseAndPicksApkAsset() {
        val json = """
            {
              "tag_name": "2026.12.01",
              "body": "Notes here",
              "assets": [
                {"name": "metanoia-android-2026.12.01.sha256", "browser_download_url": "https://x/sha"},
                {"name": "metanoia-android-2026.12.01.apk", "browser_download_url": "https://x/apk"}
              ]
            }
        """.trimIndent()
        val info = parseLatestRelease(json)
        assertEquals(ReleaseInfo("2026.12.01", "https://x/apk", "Notes here"), info)
    }

    @Test
    fun parseReturnsNullWithoutApkOrTag() {
        assertNull(parseLatestRelease("""{"tag_name":"2026.12.01","assets":[]}"""))
        assertNull(parseLatestRelease("""{"tag_name":"","assets":[{"name":"a.apk","browser_download_url":"u"}]}"""))
        assertNull(parseLatestRelease("""{"message":"Not Found"}"""))
        assertNull(parseLatestRelease("not json"))
    }
}
