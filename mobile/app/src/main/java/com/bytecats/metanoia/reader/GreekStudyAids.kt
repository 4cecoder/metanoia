package com.bytecats.metanoia.reader

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.drawscope.scale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import java.text.Normalizer

/** Short examples drawn directly from the connected passages, in alphabet order. */
internal val letterExamples = listOf(
    "ἀρχῇ", "βρῶσιν", "γῆ", "δύο", "ἐν", "ζωὴ", "ἦν", "Θεός", "ἵνα", "καὶ", "Λόγος", "μία",
    "νῦν", "ξύλον", "ὁ", "πᾶς", "ἀρχῇ", "σκότος", "τὸ", "ὕδωρ", "φῶς", "χάρις", "ψυχὴ", "ὡς",
)

internal fun letterMatches(word: String, letter: Char): List<Int> = word.indices.filter { i ->
    val base = Normalizer.normalize(word[i].toString(), Normalizer.Form.NFD).first()
    base.uppercaseChar() == letter.uppercaseChar()
}

@Composable
internal fun LetterExample(card: GreekCard) {
    val example = letterExamples[card.id.drop(1).toInt() - 1]
    val matches = letterMatches(example, card.greek.first())
    val label = "Find ${card.meaning} in $example"
    Row(
        Modifier.fillMaxWidth().semantics(mergeDescendants = true) {
            contentDescription = "$label. Letter positions ${matches.joinToString { (it + 1).toString() }}."
        },
        horizontalArrangement = Arrangement.spacedBy(16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Find ${card.meaning}", Modifier.weight(1f), style = MaterialTheme.typography.labelLarge)
        val marked = buildAnnotatedString {
            append(example)
            for (index in matches) {
                addStyle(
                    SpanStyle(
                        fontWeight = FontWeight.Bold,
                        background = MaterialTheme.colorScheme.secondaryContainer,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                        textDecoration = TextDecoration.Underline,
                    ), index, index + 1,
                )
            }
        }
        Text(marked, fontFamily = ScriptureFamily, style = MaterialTheme.typography.headlineSmall)
    }
}

internal val clauseRoles = listOf("ὁ πατὴρ" to "Subject", "ἀγαπᾷ" to "Verb", "τὸν υἱόν" to "Object")

@Composable
internal fun ClauseDiagram(focus: String) {
    val colors = MaterialTheme.colorScheme
    val vertical = LocalDensity.current.fontScale > 1.15f
    @Composable fun role(phrase: String, label: String, modifier: Modifier) {
        val selected = focus in phrase
        Surface(
            modifier = modifier.semantics(mergeDescendants = true) {},
            shape = MaterialTheme.shapes.medium,
            color = if (selected) colors.secondaryContainer else colors.surfaceContainer,
        ) {
            Column(Modifier.padding(8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                Text(phrase, fontFamily = ScriptureFamily, fontWeight = if (selected) FontWeight.Bold else FontWeight.Normal)
                Text(label, style = MaterialTheme.typography.labelMedium)
            }
        }
    }
    if (vertical) {
        Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
            clauseRoles.forEach { (phrase, label) -> role(phrase, label, Modifier.fillMaxWidth()) }
        }
    } else {
        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
            clauseRoles.forEach { (phrase, label) -> role(phrase, label, Modifier.weight(1f)) }
        }
    }
}

internal val passageImages = mapOf(
    "race" to "A winding path leads toward a finish flag.",
    "worry" to "Birds fly over lilies in a field.",
    "word" to "Light shines over dark water.",
    "unity" to "Two olive branches meet at the center.",
    "creation" to "The sun, moon and stars over land and sea.",
)

@Composable
internal fun PassageLandscape(id: String) {
    val label = passageImages[id] ?: return
    val night = id == "word" || id == "creation"
    val light = Color(0xffffe098)
    val blue = Color(0xff214962)
    val leaf = Color(0xff217477)
    val ivory = Color(0xfffffae5)
    Canvas(
        Modifier.widthIn(max = 540.dp).fillMaxWidth().aspectRatio(4f)
            .clip(MaterialTheme.shapes.large).semantics { contentDescription = label },
    ) {
        scale(size.width / 360f, pivot = Offset.Zero) {
            val sky = if (night) listOf(Color(0xff162e50), blue, Color(0xff8dc6c6))
                else listOf(Color(0xff9fdcd9), Color(0xffffefcc))
            drawRect(Brush.verticalGradient(sky, endY = 80f), size = Size(360f, 90f))
            val sun = Offset(if (night) 215f else 142f, if (id == "creation") 35f else 55f)
            drawCircle(light.copy(alpha = .24f), 39f, sun)
            drawCircle(light.copy(alpha = .45f), 31f, sun)
            drawCircle(light, 23f, sun)
            if (night) {
                for (i in 1..22) {
                    val pos = Offset((i * 89 % 357).toFloat(), (i * 23 % 41 + 5).toFloat())
                    drawCircle(ivory, if (i % 4 == 0) 1.4f else .7f, pos)
                }
                if (id == "creation") {
                    drawCircle(ivory, 12f, Offset(74f, 26f))
                    drawCircle(Color(0xff22455e), 12f, Offset(79f, 22f))
                }
            }
            drawPath(Path().apply {
                moveTo(0f, 30f); lineTo(42f, 52f); lineTo(77f, 35f); lineTo(151f, 64f)
                lineTo(256f, 47f); lineTo(296f, 22f); lineTo(360f, 49f)
                lineTo(360f, 90f); lineTo(0f, 90f); close()
            }, if (night) blue else Color(0xff62a59d))
            drawPath(Path().apply {
                moveTo(0f, 62f); cubicTo(90f, 18f, 160f, 104f, 360f, 39f)
                lineTo(360f, 90f); lineTo(0f, 90f); close()
            }, if (night) Color(0xff123957) else leaf)
            if (night) {
                drawRect(Color(0xff286380), Offset(0f, 65f), Size(360f, 25f))
                repeat(6) { i ->
                    val y = 66f + i * 4f
                    val w = 25f - i * 3f
                    val x = sun.x + if (i % 2 == 0) 3f else -3f
                    drawLine(light.copy(alpha = .85f - i * .1f), Offset(x - w, y), Offset(x + w, y), 2f, StrokeCap.Round)
                }
            }
            when (id) {
                "race" -> {
                    drawPath(Path().apply {
                        moveTo(100f, 90f); cubicTo(126f, 66f, 225f, 89f, 296f, 23f)
                        cubicTo(224f, 104f, 172f, 71f, 144f, 90f); close()
                    }, light)
                    drawLine(blue, Offset(296f, 24f), Offset(296f, 6f), 2f)
                    drawPath(Path().apply {
                        moveTo(297f, 6f); lineTo(314f, 11f); lineTo(297f, 16f); close()
                    }, Color(0xffb3442c))
                }
                "worry" -> {
                    for ((x, y) in listOf(115f to 20f, 154f to 29f, 175f to 13f)) {
                        drawPath(Path().apply {
                            moveTo(x - 11f, y); quadraticTo(x - 3f, y, x, y + 5f)
                            quadraticTo(x + 3f, y, x + 11f, y)
                        }, blue, style = Stroke(2f, cap = StrokeCap.Round))
                    }
                    for ((x, y) in listOf(32f to 47f, 62f to 60f, 276f to 56f, 310f to 48f, 329f to 64f)) {
                        drawLine(blue, Offset(x, y), Offset(x, 90f), 2f)
                        for (angle in listOf(-50f, 0f, 50f)) {
                            rotate(angle, Offset(x, y)) { drawOval(ivory, Offset(x - 3f, y - 14f), Size(6f, 16f)) }
                        }
                        drawCircle(light, 3f, Offset(x, y))
                    }
                }
                "unity" -> {
                    for (side in listOf(-1f, 1f)) {
                        val base = Offset(180f, 87f)
                        for (i in 1..7) {
                            val end = Offset(180f + side * i * 13f, 87f - i * 8f)
                            drawLine(blue, base, end, 2f)
                            rotate(if (i % 2 == 0) side * 14f else side * 86f, end) {
                                drawOval(if (i % 2 == 0) leaf else light, Offset(end.x - 4f, end.y - 22f), Size(8f, 23f))
                            }
                        }
                    }
                }
            }
        }
    }
}
