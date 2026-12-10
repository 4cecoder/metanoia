package com.bytecats.metanoia.reader

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Path
import android.graphics.Rect
import android.graphics.Typeface
import android.net.Uri
import java.io.File
import java.io.FileOutputStream

/**
 * Generates uniform 256x256 PNG narrator avatars matching Metanoia's packaged chibi badge spec
 * (#181A24 dark ink background, #D4AF37 gold circular rim) saved to `voices/<name>.png`.
 */
object VoiceAvatarStudio {
    const val AVATAR_PX = 256
    private const val INK_BG = 0xFF181A24.toInt()
    private const val GOLD_RIM = 0xFFD4AF37.toInt()
    private const val GOLD_SOFT = 0x44D4AF37

    fun normalizedKey(name: String): String =
        name.trim().lowercase().replace(Regex("[^a-z0-9_]+"), "_").trim('_')

    fun avatarFile(voicesDir: File, voiceName: String): File =
        File(voicesDir, "${normalizedKey(voiceName)}.png")

    /** Saved portrait reference photo for [voiceName] so users can reload & re-craft later. */
    fun referencePhotoFile(voicesDir: File, voiceName: String): File =
        File(voicesDir, "${normalizedKey(voiceName)}_ref.jpg")

    /**
     * Copies a user-picked portrait URI into a compact <=512px JPEG reference file for [voiceName]
     * so it persists across sessions and can be reloaded as a style/subject reference.
     */
    fun saveReferencePhoto(context: Context, uri: Uri, voicesDir: File, voiceName: String): File {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        val maxDim = maxOf(bounds.outWidth, bounds.outHeight).coerceAtLeast(1)
        var sample = 1
        while (maxDim / (sample * 2) >= 512) {
            sample *= 2
        }
        val raw = context.contentResolver.openInputStream(uri)?.use {
            BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sample })
        } ?: error("Could not decode selected photo")
        val target = referencePhotoFile(voicesDir, voiceName)
        target.parentFile?.mkdirs()
        try {
            FileOutputStream(target).use { fos ->
                raw.compress(Bitmap.CompressFormat.JPEG, 92, fos)
            }
            return target
        } finally {
            if (!raw.isRecycled) raw.recycle()
        }
    }

    /**
     * Renders a crisp 256x256 circular gold-rimmed PNG badge from a saved local reference photo file.
     * When [celShadeChibi] is true, runs an on-device cel-shaded cartoon/ink stylizer (bilateral-style
     * smoothing + color quantization + warm vibrance + dark ink Sobel contours) and reports progress
     * via [onProgress].
     */
    fun savePhotoBadgeFromFile(
        refFile: File,
        voicesDir: File,
        voiceName: String,
        celShadeChibi: Boolean = true,
        onProgress: (Float, String) -> Unit = { _, _ -> },
    ): File {
        onProgress(0.15f, "Decoding reference portrait...")
        val raw = BitmapFactory.decodeFile(refFile.absolutePath)
            ?: error("Could not decode reference photo")
        val side = minOf(raw.width, raw.height)
        val sx = (raw.width - side) / 2
        val sy = (raw.height - side) / 2
        val cropped = Bitmap.createBitmap(raw, sx, sy, side, side)
        val scaled = Bitmap.createScaledBitmap(cropped, AVATAR_PX, AVATAR_PX, true)
        if (!cropped.isRecycled && cropped !== raw) cropped.recycle()
        if (!raw.isRecycled) raw.recycle()

        val stylized = if (celShadeChibi) {
            onProgress(0.45f, "Running on-device cel-shaded chibi stylizer...")
            applyCelShadeCartoon(scaled)
        } else {
            scaled
        }

        val out = Bitmap.createBitmap(AVATAR_PX, AVATAR_PX, Bitmap.Config.ARGB_8888)
        try {
            onProgress(0.85f, "Compositing 256x256 gold-rimmed badge...")
            val canvas = Canvas(out)
            canvas.drawColor(INK_BG)

            val cx = AVATAR_PX / 2f
            val cy = AVATAR_PX / 2f
            val r = AVATAR_PX * 0.44f
            val dstRect = Rect((cx - r).toInt(), (cy - r).toInt(), (cx + r).toInt(), (cy + r).toInt())

            canvas.save()
            val clip = Path().apply { addCircle(cx, cy, r, Path.Direction.CW) }
            canvas.clipPath(clip)
            val imgPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
            canvas.drawBitmap(stylized, Rect(0, 0, AVATAR_PX, AVATAR_PX), dstRect, imgPaint)
            canvas.restore()

            drawGoldRim(canvas, cx, cy, r)
            onProgress(1.0f, "Saved 256x256 chibi badge")
            return writePng(out, avatarFile(voicesDir, voiceName))
        } finally {
            if (!scaled.isRecycled) scaled.recycle()
            if (stylized !== scaled && !stylized.isRecycled) stylized.recycle()
            if (!out.isRecycled) out.recycle()
        }
    }

    /**
     * Fast on-device cel-shaded cartoon/chibi stylizer (256x256, ~80 ms on ARM64):
     * 1. Edge-preserving bilateral smooth pass (flattens skin/hair shading into painterly regions)
     * 2. Posterized warm-vibrant cel color quantization
     * 3. Dark ink Sobel contour overlay matching our packaged chibi badge aesthetic
     */
    private fun applyCelShadeCartoon(src: Bitmap): Bitmap {
        val w = src.width
        val h = src.height
        val pix = IntArray(w * h)
        src.getPixels(pix, 0, w, 0, 0, w, h)

        val rBuf = FloatArray(w * h)
        val gBuf = FloatArray(w * h)
        val bBuf = FloatArray(w * h)
        val lum = FloatArray(w * h)
        for (i in pix.indices) {
            val c = pix[i]
            val r = ((c ushr 16) and 0xFF).toFloat()
            val g = ((c ushr 8) and 0xFF).toFloat()
            val b = (c and 0xFF).toFloat()
            rBuf[i] = r
            gBuf[i] = g
            bBuf[i] = b
            lum[i] = 0.299f * r + 0.587f * g + 0.114f * b
        }

        // Edge-preserving bilateral smooth (radius 2)
        val sr = FloatArray(w * h)
        val sg = FloatArray(w * h)
        val sb = FloatArray(w * h)
        val invColorSigma2 = 1f / (2f * 28f * 28f)
        for (y in 0 until h) {
            for (x in 0 until w) {
                val idx = y * w + x
                val r0 = rBuf[idx]
                val g0 = gBuf[idx]
                val b0 = bBuf[idx]
                var accR = 0f
                var accG = 0f
                var accB = 0f
                var wSum = 0f
                val y0 = (y - 2).coerceAtLeast(0)
                val y1 = (y + 2).coerceAtMost(h - 1)
                val x0 = (x - 2).coerceAtLeast(0)
                val x1 = (x + 2).coerceAtMost(w - 1)
                for (ny in y0..y1) {
                    val row = ny * w
                    for (nx in x0..x1) {
                        val ni = row + nx
                        val dr = rBuf[ni] - r0
                        val dg = gBuf[ni] - g0
                        val db = bBuf[ni] - b0
                        val dist2 = dr * dr + dg * dg + db * db
                        val wt = kotlin.math.exp(-dist2 * invColorSigma2)
                        accR += rBuf[ni] * wt
                        accG += gBuf[ni] * wt
                        accB += bBuf[ni] * wt
                        wSum += wt
                    }
                }
                sr[idx] = accR / wSum
                sg[idx] = accG / wSum
                sb[idx] = accB / wSum
            }
        }

        // Cel-shading quantization + warm saturation boost + Sobel ink edges
        val outPix = IntArray(w * h)
        for (y in 0 until h) {
            for (x in 0 until w) {
                val idx = y * w + x
                // Soft cel-shade quantization (7 tones per channel)
                var cr = (kotlin.math.round(sr[idx] / 36f) * 36f).coerceIn(0f, 255f)
                var cg = (kotlin.math.round(sg[idx] / 36f) * 36f).coerceIn(0f, 255f)
                var cb = (kotlin.math.round(sb[idx] / 36f) * 36f).coerceIn(0f, 255f)
                // Slight saturation & warm illustration lift
                val gray = 0.299f * cr + 0.587f * cg + 0.114f * cb
                cr = (gray + (cr - gray) * 1.28f + 6f).coerceIn(0f, 255f)
                cg = (gray + (cg - gray) * 1.24f + 3f).coerceIn(0f, 255f)
                cb = (gray + (cb - gray) * 1.18f).coerceIn(0f, 255f)

                // Sobel edge strength for crisp dark-ink comic outlines
                var ink = 1f
                if (x in 1 until (w - 1) && y in 1 until (h - 1)) {
                    val gx = -lum[(y - 1) * w + (x - 1)] + lum[(y - 1) * w + (x + 1)] -
                        2f * lum[y * w + (x - 1)] + 2f * lum[y * w + (x + 1)] -
                        lum[(y + 1) * w + (x - 1)] + lum[(y + 1) * w + (x + 1)]
                    val gy = -lum[(y - 1) * w + (x - 1)] - 2f * lum[(y - 1) * w + x] - lum[(y - 1) * w + (x + 1)] +
                        lum[(y + 1) * w + (x - 1)] + 2f * lum[(y + 1) * w + x] + lum[(y + 1) * w + (x + 1)]
                    val mag = kotlin.math.sqrt(gx * gx + gy * gy)
                    if (mag > 85f) {
                        ink = (1f - ((mag - 85f) / 140f).coerceIn(0f, 0.82f))
                    }
                }
                val ir = (cr * ink).toInt().coerceIn(0, 255)
                val ig = (cg * ink).toInt().coerceIn(0, 255)
                val ib = (cb * ink).toInt().coerceIn(0, 255)
                outPix[idx] = (0xFF shl 24) or (ir shl 16) or (ig shl 8) or ib
            }
        }
        val out = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        out.setPixels(outPix, 0, w, 0, 0, w, h)
        return out
    }

    /**
     * Renders a crisp 256x256 circular gold-rimmed PNG badge from a user-selected photo URI.
     * Uses two-pass `inSampleSize` decoding so 12MP-50MP photos never OOM.
     */
    fun savePhotoBadge(context: Context, uri: Uri, voicesDir: File, voiceName: String): File {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { BitmapFactory.decodeStream(it, null, bounds) }
        val minDim = minOf(bounds.outWidth, bounds.outHeight).coerceAtLeast(1)
        var sample = 1
        while (minDim / (sample * 2) >= AVATAR_PX * 2) {
            sample *= 2
        }
        val decodeOpts = BitmapFactory.Options().apply { inSampleSize = sample }
        val raw = context.contentResolver.openInputStream(uri)?.use {
            BitmapFactory.decodeStream(it, null, decodeOpts)
        } ?: error("Could not decode image")
        val out = Bitmap.createBitmap(AVATAR_PX, AVATAR_PX, Bitmap.Config.ARGB_8888)
        try {
            val canvas = Canvas(out)
            canvas.drawColor(INK_BG)

            val cx = AVATAR_PX / 2f
            val cy = AVATAR_PX / 2f
            val r = AVATAR_PX * 0.44f

            val side = minOf(raw.width, raw.height)
            val sx = (raw.width - side) / 2
            val sy = (raw.height - side) / 2
            val srcRect = Rect(sx, sy, sx + side, sy + side)
            val dstRect = Rect((cx - r).toInt(), (cy - r).toInt(), (cx + r).toInt(), (cy + r).toInt())

            canvas.save()
            val clip = Path().apply { addCircle(cx, cy, r, Path.Direction.CW) }
            canvas.clipPath(clip)
            val imgPaint = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
            canvas.drawBitmap(raw, srcRect, dstRect, imgPaint)
            canvas.restore()

            drawGoldRim(canvas, cx, cy, r)
            return writePng(out, avatarFile(voicesDir, voiceName))
        } finally {
            if (!raw.isRecycled) raw.recycle()
            if (!out.isRecycled) out.recycle()
        }
    }

    /**
     * Renders an instant 256x256 illuminated-manuscript gold-rimmed crest PNG for [voiceName].
     */
    fun saveCrestBadge(voicesDir: File, voiceName: String): File {
        val out = Bitmap.createBitmap(AVATAR_PX, AVATAR_PX, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        canvas.drawColor(INK_BG)

        val cx = AVATAR_PX / 2f
        val cy = AVATAR_PX / 2f
        val r = AVATAR_PX * 0.44f

        // Deterministic rich inner jewel tone from voice name
        val palettes = intArrayOf(
            0xFF283456.toInt(),
            0xFF3A284C.toInt(),
            0xFF24433E.toInt(),
            0xFF4A2E2B.toInt(),
            0xFF2E3B4E.toInt(),
        )
        val h = normalizedKey(voiceName).hashCode().let { if (it < 0) -it else it }
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = palettes[h % palettes.size] }
        canvas.drawCircle(cx, cy, r, fillPaint)

        // Subtle inner parchment halo ring
        val haloPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = GOLD_SOFT
            strokeWidth = 10f
        }
        canvas.drawCircle(cx, cy, r * 0.80f, haloPaint)

        // Monogram initials
        val initials = voiceName.trim()
            .split(Regex("[\\s_]+"))
            .filter { it.isNotBlank() }
            .take(2)
            .joinToString("") { it.first().uppercase() }
            .ifBlank { "M" }
        val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = GOLD_RIM
            textAlign = Paint.Align.CENTER
            textSize = if (initials.length > 1) 82f else 98f
            typeface = Typeface.create(Typeface.SERIF, Typeface.BOLD)
        }
        val fm = textPaint.fontMetrics
        val baseline = cy - (fm.ascent + fm.descent) / 2f
        canvas.drawText(initials, cx, baseline, textPaint)

        drawGoldRim(canvas, cx, cy, r)
        return writePng(out, avatarFile(voicesDir, voiceName))
    }

    private fun drawGoldRim(canvas: Canvas, cx: Float, cy: Float, r: Float) {
        val rim = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            style = Paint.Style.STROKE
            color = GOLD_RIM
            strokeWidth = 7f
        }
        canvas.drawCircle(cx, cy, r, rim)
    }

    private fun writePng(bmp: Bitmap, dest: File): File {
        dest.parentFile?.mkdirs()
        FileOutputStream(dest).use { fos ->
            bmp.compress(Bitmap.CompressFormat.PNG, 100, fos)
        }
        bmp.recycle()
        return dest
    }
}
