package de.fz_juelich.blablador

import de.fz_juelich.blablador.data.EncryptedStorage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

class CameraCacheTest {
    @Test fun cameraCacheIsNotDeletedWithTheAlwaysDisposableFolders() {
        // Regression for #362: MainActivity.onStart wiped cache/camera before the camera result was read.
        assertFalse("camera must not be in the always-removed cache folders", "camera" in EncryptedStorage.REMOVED_CACHE_FOLDERS)
        assertTrue("decrypted" in EncryptedStorage.REMOVED_CACHE_FOLDERS)
        assertTrue("exports" in EncryptedStorage.REMOVED_CACHE_FOLDERS)
    }

    @Test fun aFreshCameraResultIsKeptAndAStaleOneIsSwept() {
        val dir = File(System.getProperty("java.io.tmpdir"), "blablador-camera-" + System.nanoTime())
        dir.mkdirs()
        try {
            val fresh = File(dir, "photo.jpg").apply { writeBytes(byteArrayOf(1, 2, 3)) }
            val stale = File(dir, "stale.jpg").apply { writeBytes(byteArrayOf(1, 2, 3)); setLastModified(1_000_000L) }
            val removed = EncryptedStorage.sweepOldCameraFiles(dir, EncryptedStorage.CAMERA_CACHE_MAX_AGE_MS, System.currentTimeMillis())
            assertEquals(1, removed)
            assertTrue("a photo just taken is not deleted", fresh.exists())
            assertFalse("an old leftover is deleted", stale.exists())
        } finally {
            dir.deleteRecursively()
        }
    }
}
