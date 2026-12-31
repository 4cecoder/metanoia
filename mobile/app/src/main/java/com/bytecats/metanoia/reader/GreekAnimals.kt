package com.bytecats.metanoia.reader

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.min

/** A themed view of the dictionary. Scheduling and grades always use the original Strong's ID. */
internal enum class GreekAnimal(val id: String, val label: String) {
    LAMB("G286", "Lamb"),
    DOVE("G4058", "Dove or pigeon"),
    LION("G3023", "Lion"),
    FISH("G2486", "Fish"),
    SHEEP("G4263", "Sheep");

    companion object {
        fun deck(cards: List<GreekCard>): List<GreekCard> = entries.mapNotNull { animal ->
            cards.firstOrNull { it.id == animal.id }
        }
    }
}

private val ink = Color(0xff213746)
private val wool = Color(0xfffff7e2)
private val apricot = Color(0xffffbb67)
private val clay = Color(0xffba5532)
private val lagoon = Color(0xff207c83)
private val mist = Color(0xffb2e3df)

@Composable
internal fun AnimalPortrait(animal: GreekAnimal, diameter: Dp = 108.dp, describe: Boolean = true) {
    val label = if (describe) Modifier.semantics { contentDescription = animal.label } else Modifier
    Canvas(Modifier.size(diameter).then(label)) {
        scale(min(size.width, size.height) / 100f, pivot = Offset.Zero) {
            drawCircle(if (animal == GreekAnimal.LION) Color(0xffffe4ad) else mist, 49f, Offset(50f, 50f))
            when (animal) {
                GreekAnimal.LION -> lion()
                GreekAnimal.FISH -> fish()
                GreekAnimal.DOVE -> dove()
                GreekAnimal.SHEEP -> sheep()
                GreekAnimal.LAMB -> lamb()
            }
        }
    }
}

private fun DrawScope.oval(color: Color, x: Float, y: Float, w: Float, h: Float) =
    drawOval(color, Offset(x, y), Size(w, h))

private fun DrawScope.eye(x: Float, y: Float) {
    drawCircle(ink, 3f, Offset(x, y))
    drawCircle(Color.White, .9f, Offset(x + .8f, y - .9f))
}

private fun DrawScope.lion() {
    val center = Offset(50f, 50f)
    repeat(12) { i ->
        rotate(i * 30f, center) { oval(clay, 37f, 7f, 26f, 46f) }
    }
    for (x in listOf(29f, 71f)) drawCircle(apricot, 8f, Offset(x, 32f))
    oval(apricot, 24f, 25f, 52f, 53f)
    eye(38f, 46f)
    eye(62f, 46f)
    oval(wool, 32f, 53f, 20f, 17f)
    oval(wool, 48f, 53f, 20f, 17f)
    drawPath(Path().apply {
        moveTo(43f, 53f); lineTo(57f, 53f); quadraticTo(50f, 68f, 43f, 53f)
    }, ink)
    repeat(3) { i ->
        val x = 44f + i * 6f
        drawLine(clay, Offset(x, 25f), Offset(x, if (i == 1) 35f else 31f), 3f, StrokeCap.Round)
    }
}

private fun DrawScope.fish() {
    drawPath(Path().apply {
        moveTo(63f, 50f); lineTo(91f, 32f); lineTo(85f, 50f); lineTo(91f, 68f); close()
    }, clay)
    drawPath(Path().apply {
        moveTo(30f, 40f); lineTo(48f, 18f); lineTo(63f, 39f); close()
    }, lagoon)
    oval(apricot, 10f, 30f, 65f, 41f)
    eye(23f, 48f)
    drawArc(clay, -65f, 130f, false, Offset(12f, 33f), Size(27f, 35f), style = Stroke(2f))
    for (x in listOf(42f, 52f, 62f)) {
        for (y in listOf(39f, 51f)) {
            drawArc(wool, -80f, 160f, false, Offset(x, y), Size(7f, 10f), style = Stroke(2f))
        }
    }
    drawCircle(lagoon, 4f, Offset(25f, 24f), style = Stroke(2f))
    drawCircle(lagoon, 2f, Offset(34f, 15f))
}

private fun DrawScope.dove() {
    drawPath(Path().apply {
        moveTo(71f, 40f); lineTo(91f, 45f); lineTo(70f, 50f); close()
    }, clay)
    drawPath(Path().apply {
        moveTo(18f, 77f); lineTo(31f, 56f); lineTo(16f, 42f)
        quadraticTo(35f, 43f, 55f, 38f)
        cubicTo(75f, 17f, 90f, 49f, 63f, 65f)
        quadraticTo(50f, 71f, 35f, 67f); lineTo(29f, 84f); close()
    }, Color.White)
    drawPath(Path().apply {
        moveTo(55f, 53f); quadraticTo(67f, 26f, 26f, 12f)
        lineTo(31f, 25f); lineTo(17f, 21f); quadraticTo(24f, 53f, 55f, 53f)
    }, wool)
    eye(68f, 41f)
    drawLine(lagoon, Offset(85f, 44f), Offset(77f, 70f), 2f)
    oval(lagoon, 74f, 49f, 7f, 11f)
    oval(lagoon, 81f, 55f, 8f, 10f)
}

private fun DrawScope.sheep() {
    repeat(10) { i ->
        rotate(i * 36f, Offset(50f, 50f)) { drawCircle(wool, 16f, Offset(50f, 24f)) }
    }
    oval(ink, 13f, 38f, 74f, 18f)
    oval(ink, 29f, 29f, 42f, 49f)
    for (x in listOf(37f, 50f, 63f)) drawCircle(wool, 9f, Offset(x, 28f))
    for (x in listOf(40f, 60f)) drawCircle(wool, 3f, Offset(x, 50f))
    oval(apricot, 44f, 62f, 12f, 6f)
}

private fun DrawScope.lamb() {
    oval(lagoon, 19f, 78f, 61f, 6f)
    for (x in listOf(30f, 38f, 56f, 62f)) {
        drawLine(ink, Offset(x, 58f), Offset(x - 2f, 79f), 5f, StrokeCap.Round)
    }
    drawCircle(wool, 6f, Offset(14f, 45f))
    oval(wool, 16f, 33f, 54f, 35f)
    for (x in listOf(27f, 38f, 49f, 60f)) drawCircle(wool, 9f, Offset(x, 38f))
    oval(apricot, 44f, 24f, 46f, 13f)
    oval(wool, 54f, 16f, 27f, 36f)
    eye(62f, 33f)
    eye(73f, 33f)
    oval(clay, 64f, 42f, 7f, 4f)
}
