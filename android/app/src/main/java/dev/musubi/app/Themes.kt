package dev.musubi.app

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationVector1D
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.LinearOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.rotate
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.lerp
import androidx.compose.ui.unit.dp
import java.util.Calendar
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.delay

/** The colours a person can choose, the same as on Apple devices. */
enum class Theme(val label: String, private val bubble: Pair<Long, Long>, private val accents: Pair<Long, Long>) {
    /** Everybody has a colour, and a chat is in the colour of whoever it is with. */
    People("ひとの色", 0xFFCF3E28 to 0xFFCF3E28, 0xFFB93320 to 0xFFFFA08F),
    Sunny("ひだまり", 0xFFFFC247 to 0xFFE9A93A, 0xFFB23C08 to 0xFFFFB259),
    /** A town under a sky that follows the clock, where a window lights up for what is unread. */
    Windows("窓あかり", 0xFF8A2F55 to 0xFFFFCF70, 0xFF8A2F55 to 0xFFFFCF70),
    Blue("シンプル（青）", 0xFF1769E0 to 0xFF1F6FE5, 0xFF1460D0 to 0xFF6FAEFF),
    Sky("シンプル（水色）", 0xFFCFE5FF to 0xFF9CC8FF, 0xFF1460D0 to 0xFF8CC4FF),
    Teal("シンプル（青緑）", 0xFF0B7A75 to 0xFF0B7A75, 0xFF0A6F6A to 0xFF5CCFC6),
    Navy("シンプル（紺）", 0xFF26518F to 0xFF2F62AD, 0xFF26518F to 0xFF8FB4EE);

    private fun pick(pair: Pair<Long, Long>, dark: Boolean) = Color(if (dark) pair.second else pair.first)
    /** The bubble of a message I sent. */
    fun bubble(dark: Boolean): Color = pick(bubble, dark)
    fun bubbleText(dark: Boolean): Color = when {
        this == Sky -> Color.Black
        this == Sunny -> if (dark) Color(0xFF2A1905) else Color(0xFF40260F)
        this == Windows && dark -> Color(0xFF33202E)
        else -> Color.White
    }
    fun bubbleLink(dark: Boolean): Color = if (this == Sky) Color(if (dark) 0xFF0A3F91 else 0xFF0B4AA8) else bubbleText(dark)
    /** Behind white text: prominent buttons, badges, the send button. */
    fun fill(dark: Boolean): Color = when (this) {
        Sky -> Blue.fill(dark)
        Sunny -> Color(0xFFC8470F)
        Windows -> Color(if (dark) 0xFF9C4A74 else 0xFF8A2F55)
        else -> bubble(dark)
    }
    /** Icons, links and plain buttons on the app's own backgrounds. */
    fun accent(dark: Boolean): Color = pick(accents, dark)

    val isPlain: Boolean get() = this >= Blue

    companion object {
        var chosen: Theme by mutableStateOf(entries.firstOrNull { it.name == Place.settings.getString("theme", null) } ?: People)
            private set
        fun choose(theme: Theme) { chosen = theme; Place.set("theme", theme.name) }
    }
}

/** What is behind everything, and what is written on it. */
class Ground(val page: Color, val raised: Color, val received: Color, val ink: Color, val quiet: Color, val line: Color)

fun Theme.ground(dark: Boolean): Ground = when (this) {
    Theme.People -> if (dark) Ground(Color(0xFF141110), Color(0xFF211C1B), Color(0xFF2E2826), Color(0xFFF6EFED), Color(0xFFB5A9A5), Color(0xFF3D3533))
        else Ground(Color.White, Color(0xFFF7F2F0), Color(0xFFEEE8E6), Color(0xFF1F1715), Color(0xFF5A5452), Color(0xFFDDD4D1))
    Theme.Sunny -> if (dark) Ground(Color(0xFF241A10), Color(0xFF30241A), Color(0xFF3A2C1E), Color(0xFFFFEFD9), Color(0xFFC9B094), Color(0xFF4D3C2A))
        else Ground(Color(0xFFFFF3DE), Color(0xFFFFFBF3), Color.White, Color(0xFF40260F), Color(0xFF7A5A3C), Color(0xFFEBD8B8))
    Theme.Windows -> if (dark) Ground(Color(0xFF211E3F), Color(0xFF2B2750), Color(0xFF3B3563), Color(0xFFF4EFFF), Color(0xFFBDB4D8), Color(0xFF474070))
        else Ground(Color(0xFFFFF8F4), Color(0xFFFBEEE7), Color(0xFFF2E3DC), Color(0xFF33202E), Color(0xFF6B4F63), Color(0xFFE6D3CB))
    else -> if (dark) Ground(Color.Black, Color(0xFF1C1C1E), Color(0xFF2C2C2E), Color.White, Color(0xFFA1A1A8), Color(0xFF38383A))
        else Ground(Color.White, Color(0xFFF2F2F7), Color(0xFFE9E9EB), Color.Black, Color(0xFF636366), Color(0xFFD9D9DE))
}

/** The colour of a person or a group. [strong] goes behind white text. */
class Tone(val strong: Color) {
    /** Behind a chat. */
    fun tint(dark: Boolean): Color = if (dark) lerp(strong, Color(0xFF120E0D), 0.84f) else lerp(strong, Color.White, 0.86f)
    /** For words on [tint]. */
    fun ink(dark: Boolean): Color = if (dark) lerp(strong, Color.White, 0.55f) else lerp(strong, Color.Black, 0.2f)

    companion object {
        private val all = listOf(0xFF7A4BC8, 0xFF14796A, 0xFF2568C8, 0xFFC9306A, 0xFF4D7C1F, 0xFFCF3E28, 0xFF9A5B00, 0xFF0B7490).map { Tone(Color(it)) }
        /** Always the same for the same [id], on every device. */
        fun of(id: String): Tone = all[index(id, all.size)]
        /** FNV-1a. */
        internal fun index(id: String, of: Int): Int = (id.encodeToByteArray().fold(0x811c9dc5u) { sum, byte -> (sum xor byte.toUByte().toUInt()) * 0x01000193u } % of.toUInt()).toInt()
        /** Of the other one where there are two, and else of the group. */
        fun of(room: Room, me: String): Tone = of(key(room, me))
        fun key(room: Room, me: String): String = if (room.kind == "group") room.id else room.members.firstOrNull { it.id != me }?.id ?: room.id
    }
}

/** The sky at this time of the day. */
enum class Daytime(val hello: String, val high: Color, val low: Color, val hill: Color, val near: Color) {
    Morning("おはよう", Color(0xFFFFC4AE), Color(0xFFD7EDF4), Color(0xFF93BD94), Color(0xFF3F7257)),
    Day("こんにちは", Color(0xFF7CC7EF), Color(0xFFE2F5FB), Color(0xFF82C47F), Color(0xFF2F7A45)),
    Evening("おかえり", Color(0xFFF2805F), Color(0xFFFFD7A0), Color(0xFFA65A72), Color(0xFF6E3B5E)),
    Night("こんばんは", Color(0xFF1F2350), Color(0xFF3E3470), Color(0xFF332C58), Color(0xFF1B1838));

    val ink: Color get() = if (this == Night) Color.White else Color(0xFF33202E)
    companion object { fun at(hour: Int): Daytime = when (hour) { in 5..9 -> Morning; in 10..15 -> Day; in 16..18 -> Evening; else -> Night } }
}

/** Follows the clock. With dark colours it is always night. */
@Composable fun daytime(): Daytime {
    if (LocalColors.current.dark) return Daytime.Night
    fun now() = Daytime.at(Calendar.getInstance().get(Calendar.HOUR_OF_DAY))
    val time by produceState(now()) { while (true) { delay(60_000); value = now() } }
    return time
}

/** What a chat looks like: in the colour of whoever it is with, or under the sky. */
@Composable fun RoomLook(room: Room, content: @Composable () -> Unit) {
    val colors = LocalColors.current
    val scheme = MaterialTheme.colorScheme
    if (room.isSecretary) return content()
    when (colors.theme) {
        Theme.People -> {
            val tone = Tone.of(room, LocalStore.current.me?.id ?: "")
            val (tint, ink) = tone.tint(colors.dark) to tone.ink(colors.dark)
            val received = if (colors.dark) lerp(tint, Color.White, 0.1f) else Color.White
            val tinted = scheme.copy(primary = ink, secondary = ink, tertiary = ink, primaryContainer = tone.strong, background = tint, surface = tint, surfaceVariant = received)
            val here = colors.copy(bubble = tone.strong, bubbleText = Color.White, bubbleLink = Color.White, fill = tone.strong, accent = ink, received = received, bar = tone.strong, barInk = Color.White)
            MaterialTheme(tinted) { CompositionLocalProvider(LocalColors provides here, content = content) }
        }
        Theme.Windows -> {
            val time = daytime()
            // Light enough to stand out from the night.
            val received = if (colors.dark) Color(0xFF574D8A) else Color.White
            val quiet = if (colors.dark) Color(0xFFCFC7E6) else colors.quiet
            val here = colors.copy(received = received, quiet = quiet, over = time.ink, bar = time.high, barInk = time.ink, accent = if (colors.dark) colors.accent else Color(0xFF6A1F40),
                sky = Brush.verticalGradient(listOf(time.high, time.low)))
            MaterialTheme(scheme.copy(surfaceVariant = received, onSurfaceVariant = quiet)) { CompositionLocalProvider(LocalColors provides here, content = content) }
        }
        else -> content()
    }
}

// The town

private class House(val x: Float, val top: Float, val wide: Float, val tall: Float, val wall: Color, val roof: Color)
private val houses = listOf(
    House(22f, 70f, 34f, 44f, Color(0xFFF7E6D6), Color(0xFFC95B45)), House(74f, 60f, 40f, 54f, Color(0xFFFFF3E3), Color(0xFF7B4A6B)),
    House(132f, 72f, 32f, 42f, Color(0xFFF2CFAE), Color(0xFFA63F48)), House(180f, 58f, 36f, 56f, Color(0xFFFDF1E6), Color(0xFF3F6F73)),
    House(232f, 70f, 32f, 44f, Color(0xFFEECBB8), Color(0xFF8A4A3A)))

private fun DrawScope.draw(house: House) = with(house) {
    drawPath(Path().apply { moveTo(x - 5, top); lineTo(x + wide / 2, top - wide * 0.45f); lineTo(x + wide + 5, top); close() }, roof)
    drawRect(wall, Offset(x, top), Size(wide, tall))
    drawRect(Color(0x22000000), Offset(x + wide * 0.72f, top), Size(wide * 0.28f, tall))
}
private fun DrawScope.windows(house: House, light: Float) = with(house) {
    for (at in listOf(0.18f, 0.56f)) drawRect(lerp(Color(0xFF3C2238), Color(0xFFFFD873), light), Offset(x + wide * at, top + tall * 0.2f), Size(wide * 0.24f, tall * 0.28f))
}

/** One house for each of the first chats, with light in the windows of those in [lit]. Nothing that is not also said in words. */
@Composable fun Town(lit: List<Boolean>, time: Daytime, modifier: Modifier = Modifier) {
    val lights = houses.indices.map { androidx.compose.animation.core.animateFloatAsState(if (lit.getOrElse(it) { false }) 1f else 0f, tween(800), label = "window") }
    Canvas(modifier) {
        // It is drawn 280 by 90 and keeps its form: on a wide screen there are more houses.
        val scale = size.height / 90f
        val times = (size.width / (280f * scale)).toInt() + 1
        drawContext.transform.scale(scale, scale, Offset.Zero)
        drawContext.transform.translate(0f, -30f)
        for (part in 0 until times) {
            drawContext.transform.translate(if (part == 0) 0f else 280f, 0f)
            drawPath(Path().apply { moveTo(0f, 62f); cubicTo(40f, 28f, 84f, 32f, 126f, 54f); cubicTo(168f, 76f, 224f, 20f, 280f, 62f); lineTo(281f, 121f); lineTo(0f, 121f); close() }, time.hill)
            houses.forEachIndexed { i, house -> draw(house); windows(house, if (part == 0) lights[i].value else 0f) }
            drawPath(Path().apply { moveTo(0f, 104f); cubicTo(60f, 92f, 110f, 108f, 160f, 104f); cubicTo(210f, 100f, 250f, 96f, 280f, 104f); lineTo(281f, 121f); lineTo(0f, 121f); close() }, time.near)
        }
    }
}

// How things come in

/** The way a message comes in, which each theme has of its own. [part]: from 0 to 1, or nothing for one that was there before. Where the phone is set to show no motion, it is simply there. */
@Composable fun Arriving(part: Animatable<Float, AnimationVector1D>?, mine: Boolean, content: @Composable () -> Unit) {
    val theme = LocalColors.current.theme
    if (part == null) return content()
    LaunchedEffect(part) {
        part.animateTo(1f, when (theme) {
            Theme.People -> spring(0.68f, 420f)
            Theme.Sunny -> spring(0.5f, Spring.StiffnessMediumLow)
            Theme.Windows -> tween(1000, easing = LinearOutSlowInEasing)
            else -> tween(220, easing = FastOutSlowInEasing)
        })
    }
    // The light is outside of the layer, which would cut it off at the edges of the row.
    Box(Modifier.then(if (theme != Theme.Windows) Modifier else Modifier.drawBehind {
        // A light that comes and goes.
        val light = sin(part.value * PI).toFloat()
        val reach = 130.dp.toPx()
        val middle = Offset(if (mine) size.width - reach / 2 else reach / 2, size.height / 2)
        if (light > 0.01f) drawCircle(Brush.radialGradient(listOf(Color(0xFFFFE9A8).copy(alpha = 0.9f * light), Color.Transparent), middle, reach), reach, middle)
    }).graphicsLayer {
        val (now, rest) = part.value to 1f - part.value
        when (theme) {
            // Out of the text field, or in from the side.
            Theme.People -> if (mine) { translationY = 150.dp.toPx() * rest; scaleY = 1f + 0.5f * rest.coerceAtLeast(0f); rotationZ = 6f * rest } else { translationX = -240.dp.toPx() * rest; rotationZ = -4f * rest }
            // Swells up from its corner.
            Theme.Sunny -> { transformOrigin = TransformOrigin(if (mine) 1f else 0f, 1f); scaleX = 0.2f + 0.8f * now; scaleY = scaleX; alpha = (now * 3).coerceIn(0f, 1f) }
            Theme.Windows -> { translationY = 46.dp.toPx() * rest; alpha = now.coerceIn(0f, 1f) }
            else -> { translationY = 14.dp.toPx() * rest; alpha = now.coerceIn(0f, 1f) }
        }
    }) { content() }
}

/** Something happens where a reaction is added. [count]: how many there are. [from]: how many were there when the message was first drawn. */
@Composable fun Reacting(count: Int, from: Int, content: @Composable () -> Unit) {
    val theme = LocalColors.current.theme
    var before by remember { mutableIntStateOf(from) }
    val part = remember { Animatable(1f) }
    LaunchedEffect(count) {
        val more = count > before
        before = count
        if (!more) return@LaunchedEffect
        part.snapTo(0f)
        part.animateTo(1f, when (theme) {
            Theme.Sunny -> spring(0.45f, Spring.StiffnessMediumLow)
            Theme.People -> tween(650, easing = LinearOutSlowInEasing)
            Theme.Windows -> tween(1800, easing = LinearOutSlowInEasing)
            else -> spring(0.6f, Spring.StiffnessMedium)
        })
    }
    Box(Modifier.drawWithContent {
        drawContent()
        val now = part.value
        if (now >= 1f) return@drawWithContent
        val middle = Offset(24.dp.toPx(), size.height / 2)
        when (theme) {
            Theme.People -> for (i in 0 until 16) {
                val angle = i / 16f * 2 * PI.toFloat()
                val at = middle + Offset(cos(angle) * 84.dp.toPx(), sin(angle) * 64.dp.toPx()) * now
                rotate(220f * now, at) { drawRect(confetti[i % confetti.size].copy(alpha = 1 - now), at - Offset(5.dp.toPx(), 5.dp.toPx()), Size(10.dp.toPx(), 10.dp.toPx())) }
            }
            Theme.Windows -> for (i in 0 until 9) {
                // One after the other.
                val own = ((now - i * 0.04f) / 0.68f).coerceIn(0f, 1f)
                if (own > 0f && own < 1f) drawCircle(Color(0xFFFFD873).copy(alpha = 1 - own), 3.5.dp.toPx(), Offset((8 + i * 15 + (i % 3 - 1) * 14 * own).dp.toPx(), size.height - (110 + i % 4 * 24).dp.toPx() * own))
            }
            else -> {}
        }
    }.graphicsLayer {
        val now = part.value
        transformOrigin = TransformOrigin(0f, 0.5f)
        val size = when (theme) {
            Theme.People -> 1f + 1.6f * (1 - now * 4).coerceAtLeast(0f)
            Theme.Sunny -> if (now < 1f) 0.3f + 0.7f * now + 1.1f * sin(now.coerceIn(0f, 1f) * PI).toFloat() else now
            Theme.Windows -> 1f
            else -> 0.4f + 0.6f * now
        }
        scaleX = size; scaleY = size
        if (theme == Theme.Windows) alpha = (now * 3).coerceIn(0f, 1f)
    }) { content() }
}
private val confetti = listOf(0xFF7A4BC8, 0xFFF5B52E, 0xFF14796A, 0xFFE2452F, 0xFF2568C8).map { Color(it) }

/** A chat in small, to choose a theme by. */
@Composable fun ThemeSample(theme: Theme, dark: Boolean) {
    val ground = theme.ground(dark)
    val time = if (dark) Daytime.Night else Daytime.Evening
    val behind = when (theme) {
        Theme.People -> Modifier.background(Tone(theme.bubble(dark)).tint(dark))
        Theme.Windows -> Modifier.background(Brush.verticalGradient(listOf(time.high, time.low)))
        else -> Modifier.background(ground.page)
    }
    Column(Modifier.size(84.dp, 56.dp).clip(RoundedCornerShape(12.dp)).background(ground.line).padding(1.dp).clip(RoundedCornerShape(11.dp)).then(behind), Arrangement.spacedBy(5.dp)) {
        when (theme) {
            // Three people.
            Theme.People -> androidx.compose.foundation.layout.Row(Modifier.fillMaxWidth().height(12.dp)) { for (color in listOf(0xFFCF3E28, 0xFF7A4BC8, 0xFF2568C8)) Box(Modifier.weight(1f).height(12.dp).background(Color(color))) }
            Theme.Sunny -> Box(Modifier.fillMaxWidth().height(12.dp).background(if (dark) Color(0xFF3A2916) else Color(0xFFFFC05C)))
            else -> Box(Modifier.height(4.dp))
        }
        Box(Modifier.padding(start = 7.dp).size(40.dp, 11.dp).background(if (theme == Theme.People && !dark || theme == Theme.Windows && !dark) Color.White else ground.received, RoundedCornerShape(6.dp)))
        Box(Modifier.align(Alignment.End).padding(end = 7.dp).size(34.dp, 11.dp).background(theme.bubble(dark), RoundedCornerShape(6.dp)))
    }
}
