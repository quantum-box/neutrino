package dev.musubi.app

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Canvas
import android.graphics.ImageDecoder
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.graphics.Typeface
import android.icu.text.BreakIterator
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

/** One that I have made. Its picture is in the vault. [title]: the words on it. May be empty. */
@Serializable data class OwnSticker(val id: String, val title: String)

/** Turns what the AI has drawn into a sticker. The Apple apps have the same in StickerMaker.swift. */
object Drawing {
    const val SIDE = 512
    /** As in vault/src/stickers.rs. */
    private const val LARGEST = 1024
    const val MOST_WORDS = 20
    /** What the server takes to go by. */
    private const val MOST_MODEL = 700 shl 10

    /** Whoever sent it chose these bytes, so only what every app here sends is looked at. */
    fun decode(png: ByteArray, longest: Int = SIDE): Bitmap? {
        val about = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(png, 0, png.size, about)
        if (about.outMimeType != "image/png" || about.outWidth > LARGEST || about.outHeight > LARGEST) return null
        return try {
            ImageDecoder.decodeBitmap(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(png))) { decoder, info, _ ->
                val scale = minOf(1f, longest.toFloat() / maxOf(info.size.width, info.size.height))
                decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
                decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
        } catch (_: Exception) { null } catch (_: OutOfMemoryError) { null }
    }

    fun png(image: Bitmap): ByteArray = ByteArrayOutputStream().also { image.compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()

    /** Small enough for the server. */
    fun model(plain: ByteArray): ByteArray = if (plain.size <= MOST_MODEL) plain else decode(plain, 320)?.let(::png) ?: plain

    /** Where there is anything to see. */
    private fun seen(image: Bitmap): Rect {
        val (w, h) = image.width to image.height
        val all = IntArray(w * h).also { image.getPixels(it, 0, w, 0, 0, w, h) }
        val found = Rect(w, h, 0, 0)
        for (y in 0 until h) for (x in 0 until w) if (all[y * w + x] ushr 24 > 16) {
            if (x < found.left) found.left = x
            if (x >= found.right) found.right = x + 1
            if (y < found.top) found.top = y
            if (y >= found.bottom) found.bottom = y + 1
        }
        return if (found.isEmpty) Rect(0, 0, w, h) else found
    }

    /** Long ones on two lines, broken where one would take a breath, or in the middle. The Apple apps break them at the same place. */
    fun lines(words: String): List<String> {
        val text = words.trim()
        val ends = BreakIterator.getCharacterInstance().run { setText(text); generateSequence { next().takeIf { it != BreakIterator.DONE } }.toList() }
        if (ends.size <= 10) return if (text.isEmpty()) emptyList() else listOf(text)
        val middle = (ends.size + 1) / 2
        val at = ends[(listOf(0, 1, -1, 2, -2, 3, -3).map { middle + it }.firstOrNull { text[ends[it - 1] - 1] in " 　、。！？!?…" } ?: middle) - 1]
        return listOf(text.substring(0, at).trim(), text.substring(at).trim())
    }

    /** [words] stand below the drawing, a little over it. Around everything goes a white edge, so that
     * it can be seen on any background. */
    fun sticker(plain: Bitmap, words: String): Bitmap {
        val out = Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(out)
        val texts = lines(words)
        val letters = Paint(Paint.ANTI_ALIAS_FLAG).apply { typeface = Typeface.create(Typeface.DEFAULT, 900, false); textAlign = Paint.Align.CENTER; textSize = 104f }
        val wide = texts.maxOfOrNull(letters::measureText) ?: 0f
        if (wide > SIDE - 40) letters.textSize *= (SIDE - 40) / wide
        val high = if (texts.isEmpty()) 0f else letters.textSize
        val block = high * (0.9f + 1.1f * (texts.size - 1).coerceAtLeast(0))
        val from = seen(plain)
        val room = RectF(14f, 14f, SIDE - 14f, SIDE - 14f - block)
        val scale = minOf(room.width() / from.width(), room.height() / from.height())
        val (w, h) = from.width() * scale to from.height() * scale
        val place = RectF(room.centerX() - w / 2, room.bottom - h, room.centerX() + w / 2, room.bottom)
        val smooth = Paint(Paint.ANTI_ALIAS_FLAG or Paint.FILTER_BITMAP_FLAG)
        val shape = plain.extractAlpha()
        val white = Paint(smooth).apply { color = android.graphics.Color.WHITE }
        for (n in 0 until 24) {
            val turn = n * Math.PI / 12
            canvas.drawBitmap(shape, from, RectF(place).apply { offset((8 * cos(turn)).toFloat(), (8 * sin(turn)).toFloat()) }, white)
        }
        canvas.drawBitmap(plain, from, place, smooth)
        if (texts.isNotEmpty()) {
            val edge = Paint(letters).apply { style = Paint.Style.STROKE; strokeWidth = high * 0.2f + 8; strokeJoin = Paint.Join.ROUND; color = android.graphics.Color.WHITE }
            letters.color = 0xFF5C4033.toInt()
            // Letters like g reach further down, and their white edge must fit in as well.
            val below = Rect().also { letters.getTextBounds(texts.last(), 0, texts.last().length, it) }.bottom
            val last = minOf(SIDE - 14f - letters.fontMetrics.descent.coerceAtMost(high * 0.2f), SIDE - below - edge.strokeWidth / 2 - 2)
            // The edge of one line must not cover the other.
            for (paint in listOf(edge, letters)) texts.forEachIndexed { n, text -> canvas.drawText(text, SIDE / 2f, last - (texts.size - 1 - n) * high * 1.1f, paint) }
        }
        return out
    }
}

/** One sticker on its way from a wish to my own ones. Lives as long as the app, so that closing the page loses nothing. */
class StickerMaker(private val store: Store) {
    enum class Style(val label: String) { Simple("ゆるい"), Anime("アニメ"), Watercolor("水彩"), Pixel("ドット絵"), Plush("ぬいぐるみ") }
    @Serializable class About(val on: Boolean, /** How many more today. */ val left: Int)
    @Serializable class Wish(val wish: String, val style: String?, val from: String?)

    var wish by mutableStateOf("")
    var words by mutableStateOf("")
    var style: Style? by mutableStateOf(null)
    /** One of mine whose character is to appear again. */
    var base: OwnSticker? by mutableStateOf(null)
    /** What came of it, without words. */
    var drawn: Bitmap? by mutableStateOf(null)
        private set
    var isBusy by mutableStateOf(false)
        private set
    var problem: String? by mutableStateOf(null)
        private set
    var about: About? by mutableStateOf(null)
        private set
    private var job: Job? = null

    fun forget() {
        job?.cancel()
        job = null
        wish = ""; words = ""; style = null; base = null; drawn = null; isBusy = false; problem = null; about = null
    }

    fun begin(from: OwnSticker?) { val known = about; forget(); about = known; base = from }

    suspend fun look() { about = try { store.aboutStickers() } catch (e: CancellationException) { throw e } catch (_: Exception) { about } }

    /** Anew, or with the picture that is there and what is to change about it. */
    fun draw() {
        val asked = wish.trim()
        if (isBusy || asked.isEmpty() || !store.stickerAiAllowed) return
        isBusy = true; problem = null
        val (before, model, look) = Triple(drawn, base, style)
        job = lasting.launch {
            try {
                val image = withContext(Dispatchers.Default) {
                    val from = (before?.let(Drawing::png) ?: model?.let { store.picture(it, plain = true) })?.let(Drawing::model)
                    val png = store.draw(Wish(asked, look?.name?.lowercase().takeIf { from == null }, from?.let { Base64.encodeToString(it, Base64.NO_WRAP) }))
                    Drawing.decode(png)
                } ?: throw ApiError(1, "この絵は表示できませんでした。もう一度お試しください。")
                drawn = image
                // From here on it says what to change.
                wish = ""
            } catch (e: CancellationException) { throw e } catch (e: Exception) { problem = e.message ?: "うまく作れませんでした。" }
            isBusy = false
            look()
        }
    }

    suspend fun keep(): Boolean {
        val (image, text) = (drawn ?: return false) to words.trim()
        val (picture, plain) = withContext(Dispatchers.Default) { Drawing.png(Drawing.sticker(image, text)) to Drawing.png(image) }
        return store.keep(text, picture, plain).also { if (it) begin(null) }
    }
}

@Composable internal fun StickerMakerPage(onBack: () -> Unit) {
    val store = LocalStore.current
    Column(Modifier.fillMaxWidth().imePadding().verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 20.dp), Arrangement.spacedBy(14.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onBack, Modifier.padding(end = 4.dp)) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "戻る") }
            Text("スタンプを作る", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
        }
        if (store.stickerAiAllowed) Maker(onBack) else StickerConsent { store.allowStickerAi(true) }
    }
}

/** Another company than the secretary's, so it is asked separately. */
@Composable private fun StickerConsent(agree: () -> Unit) {
    val quiet = LocalColors.current.quiet
    Text("どんな絵がいいかを言葉で書くと、AI がスタンプにします。")
    HorizontalDivider()
    Text("AI に渡るもの", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
    Text("・どんな絵にするかを書いた文\n・もとにする絵（選んだときだけ）")
    Text("トークの内容、あなたや友だちの名前、スタンプに入れる文字は渡しません。")
    HorizontalDivider()
    Text("渡したものは、このアプリのサーバーを通って、AI を提供する米国の OpenAI 社に届きます。サーバーには残しません。OpenAI 社には原則最長30日残り、AI の学習には使われません。")
    Text("13歳未満の方は使えません。")
    MainButton("同意して使う", onClick = agree)
    Text("この端末での設定です。あとから「アカウント」でやめられます。", color = quiet, style = MaterialTheme.typography.bodyMedium)
}

@Composable private fun Maker(onDone: () -> Unit) {
    val store = LocalStore.current
    val maker = store.maker
    val quiet = LocalColors.current.quiet
    val keeping = rememberLasting()
    LaunchedEffect(Unit) { maker.look() }
    val drawn = maker.drawn
    val about = maker.about
    val canAsk = maker.wish.isNotBlank() && about?.on != false && about?.left != 0

    if (drawn != null) {
        val image = remember(drawn, maker.words) { Drawing.sticker(drawn, maker.words).asImageBitmap() }
        Box(Modifier.fillMaxWidth().background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(12.dp), Alignment.Center) {
            Image(image, "できたスタンプ", Modifier.size(200.dp).alpha(if (maker.isBusy) 0.3f else 1f))
            if (maker.isBusy) Busy()
        }
        OutlinedTextField(maker.words, { new -> maker.words = new.replace("\n", "").let { it.substring(0, it.offsetByCodePoints(0, minOf(Drawing.MOST_WORDS, it.codePointCount(0, it.length)))) } }, Modifier.fillMaxWidth(),
            label = { Text("入れる文字（なくても可）") }, singleLine = true)
        MainButton("自分のスタンプに加える", enabled = !maker.isBusy, busy = keeping.busy) { keeping.run { if (maker.keep()) onDone() } }
        HorizontalDivider()
        WishField("直したいところ", "例：もっと笑顔に、帽子をかぶせて")
        Trouble()
        OutlinedButton({ maker.draw() }, Modifier.fillMaxWidth(), enabled = canAsk && !maker.isBusy) { Text("この絵を直す") }
        TextButton({ maker.begin(null) }, Modifier.fillMaxWidth(), enabled = !maker.isBusy) { Text("最初から作る") }
    } else {
        WishField("どんな絵？", if (maker.base == null) "例：ふとんで丸まる、眠そうな柴犬" else "例：手を振って、ありがとうと言っている")
        if (store.stickers.isNotEmpty()) {
            Text("同じキャラで作る", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).selectableGroup(), Arrangement.spacedBy(8.dp)) {
                @Composable fun choice(sticker: OwnSticker?) {
                    val isChosen = maker.base == sticker
                    val shape = RoundedCornerShape(12.dp)
                    Box(Modifier.size(72.dp).border(if (isChosen) 3.dp else 1.dp, if (isChosen) LocalColors.current.accent else MaterialTheme.colorScheme.outlineVariant, shape)
                        .selectable(isChosen, enabled = !maker.isBusy, role = Role.RadioButton) { maker.base = sticker }, Alignment.Center) {
                        if (sticker == null) Text("新しい\nキャラ", style = MaterialTheme.typography.labelMedium) else OwnStickerImage(sticker, Modifier.fillMaxSize().padding(6.dp))
                    }
                }
                choice(null)
                // Further back, they are found with a long press.
                for (sticker in (listOfNotNull(maker.base) + store.stickers).distinct().take(12)) choice(sticker)
            }
        }
        if (maker.base == null) {
            Text("絵の雰囲気", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).selectableGroup(), Arrangement.spacedBy(8.dp)) {
                for (style in listOf(null) + StickerMaker.Style.entries) FilterChip(maker.style == style, { maker.style = style }, { Text(style?.label ?: "おまかせ") }, enabled = !maker.isBusy)
            }
        }
        Trouble()
        if (maker.isBusy) Box(Modifier.fillMaxWidth().padding(vertical = 8.dp), Alignment.Center) { Busy() }
        else MainButton("作る", enabled = canAsk) { maker.draw() }
    }
    if (about?.on == false) Text("このサーバーでは、まだ使えません。", color = quiet, style = MaterialTheme.typography.bodySmall)
    else if (about != null) Text(if (about.left == 0) "今日はもう作れません。明日の朝9時を過ぎると、また作れます。" else "今日はあと${about.left}枚作れます。", color = quiet, style = MaterialTheme.typography.bodySmall)
}

@Composable private fun WishField(label: String, example: String) {
    val maker = LocalStore.current.maker
    OutlinedTextField(maker.wish, { maker.wish = it.take(300) }, Modifier.fillMaxWidth(), enabled = !maker.isBusy, label = { Text(label) }, supportingText = { Text(example) }, minLines = 2, maxLines = 5)
}

@Composable private fun Trouble() {
    LocalStore.current.maker.problem?.let { Text(it, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, MaterialTheme.colorScheme.error) }
}

@Composable private fun Busy() = Row(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
    Column {
        Text("描いています…")
        Text("1分ほどかかることがあります。閉じても続きます。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
    }
}
