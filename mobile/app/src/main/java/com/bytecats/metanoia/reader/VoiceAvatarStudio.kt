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
