package com.bytecats.metanoia.reader

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp

internal val diagramDescriptions = mapOf(
    "over" to "A dot above a box.",
    "under" to "A dot below a box.",
    "around" to "An arrow circles the box.",
    "in" to "A dot inside the box.",
    "into" to "An arrow starts outside and ends inside the box.",
    "out" to "An arrow starts inside and ends outside the box.",
    "through" to "An arrow crosses the box from left to right.",
    "beside" to "A dot next to the box.",
)

@Composable
internal fun SpatialDiagram(id: String) {
    val colors = MaterialTheme.colorScheme
    val marker = colors.onSurface
    val stroke = Stroke(width = 3f, cap = StrokeCap.Round)
    Canvas(
        Modifier.widthIn(max = 300.dp).fillMaxWidth().aspectRatio(2.5f)
            .semantics { contentDescription = diagramDescriptions.getValue(id) },
    ) {
        scale(size.width / 300f, pivot = Offset.Zero) {
            val origin = Offset(113f, 36f)
            val box = Size(74f, 48f)
            drawRoundRect(colors.secondaryContainer, origin, box, CornerRadius(9f))
            drawRoundRect(colors.primary, origin, box, CornerRadius(9f), style = stroke)
            fun point(x: Float, y: Float) = drawCircle(marker, 7f, Offset(x, y))
            fun arrowhead(x: Float, y: Float) {
                for (sign in listOf(-1, 1)) {
                    drawLine(marker, Offset(x - 9f, y + sign * 7f), Offset(x, y), 3f, StrokeCap.Round)
                }
            }
            when (id) {
                "over" -> point(150f, 17f)
                "under" -> point(150f, 103f)
                "in" -> point(150f, 60f)
                "beside" -> point(204f, 60f)
                "around" -> {
                    drawArc(marker, -64f, 334f, false, Offset(79f, 12f), Size(142f, 96f), style = stroke)
                    arrowhead(150f, 12f)
                }
                "into", "out", "through" -> {
                    val start = if (id == "out") 150f else 62f
                    val end = if (id == "into") 150f else 238f
                    point(start, 60f)
                    drawLine(marker, Offset(start, 60f), Offset(end, 60f), 3f)
                    arrowhead(end, 60f)
                }
            }
        }
    }
}
