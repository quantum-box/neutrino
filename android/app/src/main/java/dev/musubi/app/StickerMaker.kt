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
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.outlined.Image
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SuggestionChip
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import java.io.ByteArrayOutputStream
import java.util.WeakHashMap
import kotlin.math.cos
import kotlin.math.sin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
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
    private const val FAINT = 16
    /** What the server takes to go by. */
    const val MOST_MODEL = 700 shl 10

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

    /** Without what is too faint to see. The AI leaves such dots all around, and the white edge is drawn
     * so many times over that it would make a white haze of them. */
    private fun clear(image: Bitmap): Bitmap {
        val (w, h) = image.width to image.height
        val all = IntArray(w * h).also { image.getPixels(it, 0, w, 0, 0, w, h) }
        for (n in all.indices) if (all[n] ushr 24 <= FAINT) all[n] = 0
        return Bitmap.createBitmap(all, w, h, Bitmap.Config.ARGB_8888)
    }

    /** Where there is anything to see. */
    private fun seen(image: Bitmap): Rect {
        val (w, h) = image.width to image.height
        val all = IntArray(w * h).also { image.getPixels(it, 0, w, 0, 0, w, h) }
        val found = Rect(w, h, 0, 0)
        for (y in 0 until h) for (x in 0 until w) if (all[y * w + x] ushr 24 > FAINT) {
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
    fun sticker(drawn: Bitmap, words: String): Bitmap {
        val plain = clear(drawn)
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

/** Turns a wish into the words for the sticker, if it asks for any, and the rest, which is for the AI. The Apple apps have the same in StickerMaker.swift. */
internal fun wordsIn(wish: String): Pair<String?, String> {
    val all = wish.trim()
    if (without.matches(all)) return "" to ""
    whole.matchEntire(all)?.let { return it.groupValues[1].trim() to "" }
    val found = within.find(all) ?: return null to all
    return found.groupValues[1].trim() to all.removeRange(found.range).trim(' ', '　', '、', '。', '\n')
}
private const val SAID = "[「『]([^「」『』]{1,20})[」』]"
private const val PLEASE = "(?:ください|下さい|ほしい|欲しい)?[、。！!]*"
/** 「ねむい」にして */
private val whole = Regex("(?:文字|言葉|セリフ)?[はをに]?\\s*$SAID\\s*(?:[にでと](?:して|変えて|お願い(?:します)?)?)?$PLEASE")
/** 帽子をかぶせて、「ねむい」って入れて */
private val within = Regex("(?:(?:文字|言葉|セリフ)[はをに]?)?\\s*$SAID\\s*(?:と|って|という|の)?\\s*(?:文字|言葉|セリフ)?[もを]?\\s*(?:入れて|いれて|書いて|付けて|つけて)$PLEASE")
private val without = Regex("(?:文字|言葉|セリフ)[はを]?\\s*(?:なし(?:で|にして)?|消して|取って|外して)$PLEASE")

/** A talk with the AI about one sticker. The server draws on when the app is closed, and then rings, as in [StickerSet].
 * The talk is kept in the vault until a new one begins. */
class StickerMaker(private val store: Store) {
    enum class Style(val label: String) { Simple("ゆるい"), Anime("アニメ"), Watercolor("水彩"), Pixel("ドット絵"), Plush("ぬいぐるみ") }
    @Serializable class About(val on: Boolean, /** How many more today. */ val left: Int)
    /** Made small, and with nothing in it but the picture itself. */
    class Added(val jpeg: ByteArray, val shown: Bitmap)

    sealed interface Turn {
        /** From me. */
        class Said(val text: String, val photo: Bitmap?) : Turn
        /** What came of it. [image]: without the words. */
        class Drawn(val image: Bitmap, val words: String, val isKept: Boolean = false) : Turn
        /** From the app itself. [kept]: it is one of mine now. */
        class Told(val text: String, val isTrouble: Boolean = false, val kept: OwnSticker? = null) : Turn
    }

    /** What is being drawn. [said]: the wish as I wrote it. [words]: to put on it. */
    @Serializable private data class Order(val asked: StickerSet.Asked, val said: String, val words: String, val isPhoto: Boolean, val isSent: Boolean = false)
    @Serializable private class SavedTurn(val who: Who, val text: String, val picture: String? = null, val flag: Boolean = false, val kept: String? = null) { enum class Who { Me, Ai, App } }
    @Serializable private class Saved(val turns: List<SavedTurn>, val order: Order?, val last: String?, val base: String?)

    var turns: List<Turn> by mutableStateOf(emptyList())
        private set
    var wish by mutableStateOf("")
    var photo: Added? by mutableStateOf(null)
    var style: Style? by mutableStateOf(null)
    /** One of mine whose character is to appear again. */
    var base: OwnSticker? by mutableStateOf(null)
    var isBusy by mutableStateOf(false)
        private set
    /** The server has it, so that the app may be closed. */
    val isHandedOver: Boolean get() = order?.isSent == true
    var rings by mutableStateOf(false)
        private set
    /** While it goes on trying. */
    var trouble: String? by mutableStateOf(null)
        private set
    var about: About? by mutableStateOf(null)
        private set
    /** The set that is being made of one character. */
    var set: StickerSet? by mutableStateOf(null)
        private set
    /** On screen, so that nobody has to be told. */
    var isShown = false
    /** Something came to it since the app began. An old talk does not stand in the way of the stickers. */
    private var isNew = false
    val comesFirst: Boolean get() = isBusy || isNew || set?.isBusy == true
    private var order: Order? by mutableStateOf(null)
    private var last: String? = null
    private var job: Job? = null
    /** Pictures as they are saved. The same one is often there more than once, and must stay the same. */
    private val codes = WeakHashMap<Bitmap, String>()

    /** The one that the next wish changes. */
    val current: Turn.Drawn? get() = turns.lastOrNull { it is Turn.Drawn } as Turn.Drawn?
    val canDraw: Boolean get() = about?.on != false && about?.left != 0
    val canAsk: Boolean get() = !isBusy && (photo != null || wish.isNotBlank()) && (canDraw || photo == null && current != null && wordsIn(wish).let { it.first != null && it.second.isEmpty() })

    /** Whether the talk has asked for this, and not a set. */
    fun isTalk(id: String) = id == last

    fun forget() {
        job?.cancel()
        job = null
        set?.stop(); set = null
        turns = emptyList(); wish = ""; photo = null; style = null; base = null; isBusy = false; about = null
        order = null; last = null; rings = false; trouble = null; isNew = false; codes.clear()
    }

    fun begin(from: OwnSticker?) {
        val known = about
        order?.let { clear(it.asked.id) }
        set?.giveUp()
        forget()
        store.keepWork(Vault.Work.Talk, null)
        about = known; base = from
    }

    private fun clear(id: String) { lasting.launch { try { store.clearSet(id) } catch (e: CancellationException) { throw e } catch (_: Exception) {} } }

    suspend fun look() { about = try { store.aboutStickers() } catch (e: CancellationException) { throw e } catch (_: Exception) { about } }

    fun code(picture: Bitmap, isPhoto: Boolean = false): String = codes.getOrPut(picture) {
        Base64.encodeToString(if (isPhoto) ByteArrayOutputStream().also { picture.compress(Bitmap.CompressFormat.JPEG, 80, it) }.toByteArray() else Drawing.png(picture), Base64.NO_WRAP)
    }
    fun know(picture: Bitmap, code: String) { codes[picture] = code }

    private fun save() {
        val saved = turns.takeLast(MOST_SAVED).map {
            when (it) {
                is Turn.Said -> SavedTurn(SavedTurn.Who.Me, it.text, it.photo?.let { p -> code(p, isPhoto = true) })
                is Turn.Drawn -> SavedTurn(SavedTurn.Who.Ai, it.words, code(it.image), it.isKept)
                is Turn.Told -> SavedTurn(SavedTurn.Who.App, it.text, flag = it.isTrouble, kept = it.kept?.id)
            }
        }
        store.keepWork(Vault.Work.Talk, plain.encodeToString(Saved(saved, order, last, base?.id)))
    }
    private fun add(vararg new: Turn) { turns = turns + new; isNew = true }

    fun ask() {
        val asked = wish.trim()
        if (!canAsk || !store.stickerAiAllowed) return
        val (before, added, look) = Triple(current, photo, style)
        val (words, rest) = wordsIn(asked)
        val model = if (added == null && before == null) base else null
        add(Turn.Said(asked, added?.shown))
        wish = ""; photo = null
        // Words are put on here, so nobody has to be asked.
        if (words != null && rest.isEmpty() && added == null && before != null) { add(Turn.Drawn(before.image, words)); save(); return }
        isBusy = true
        job = lasting.launch {
            val from = withContext(Dispatchers.Default) { added?.jpeg ?: (before?.let { Drawing.png(it.image) } ?: model?.let { store.picture(it, plain = true) })?.let(Drawing::model) }
            val new = StickerSet.Asked(StickerSet.random(16), StickerSet.random(32), from?.let { Base64.encodeToString(it, Base64.NO_WRAP) },
                listOf(rest.ifEmpty { asked }.ifEmpty { "この写真をスタンプにして" }), look?.name?.lowercase().takeIf { from == null || added != null })
            order = Order(new, asked, words ?: before?.words?.takeIf { added == null } ?: "", added != null)
            last = new.id
            // Before it is sent, so that it can be asked for whatever happens.
            save()
            lasting.launch { Reminders.askOnce() }
            follow()
        }
    }

    /** Only while the app is on screen. Otherwise nobody would be rung, because it was fetched already. */
    private suspend fun follow() {
        while (true) {
            val now = order ?: break
            if (Calls.isVisible) step(now)
            if (order != null) delay(if (Calls.isVisible) 2500 else 1000)
        }
        isBusy = false
        if (isShown) Push.forgetStickers() else last?.let { Push.stickers(it, turns.lastOrNull() is Turn.Drawn) }
        look()
    }

    private suspend fun step(first: Order) {
        var now = first
        val id = now.asked.id
        try {
            if (!now.isSent) {
                store.order(now.asked)
                now = now.copy(isSent = true)
                order = now
                save()
            }
            val far = store.progress(id)
            rings = far.rings
            trouble = null
            when (far.pieces.firstOrNull()) {
                "waiting" -> return
                "done" -> {
                    val sealed = store.fetchSticker(id, 0)
                    val made = withContext(Dispatchers.Default) { StickerSet.open(sealed, now.asked.key)?.let { Drawing.decode(it) }?.let { it to Base64.encodeToString(Drawing.png(it), Base64.NO_WRAP) } }
                    if (made == null) failed(now, "この絵は表示できませんでした。もう一度お試しください。") else {
                        know(made.first, made.second)
                        add(Turn.Drawn(made.first, now.words))
                        order = null
                    }
                }
                "refused" -> failed(now, "この内容の絵は作れません。言葉を変えてお試しください。")
                else -> failed(now, "うまく作れませんでした。もう一度お試しください。")
            }
            save()
            clear(id)
        } catch (e: CancellationException) { throw e } catch (e: Exception) {
            if (StickerSet.isPassing((e as? ApiError)?.status ?: 0, now.isSent)) { trouble = e.message; return }
            failed(now, if (now.isSent) StickerSet.LOST else e.message ?: "うまく作れませんでした。")
            save()
        }
    }

    private suspend fun failed(now: Order, why: String) {
        val jpeg = now.asked.from?.takeIf { now.isPhoto }?.let { Base64.decode(it, Base64.DEFAULT) }
        val shown = jpeg?.let { Photos.decode(it, 400) }
        add(Turn.Told(why, isTrouble = true))
        order = null
        trouble = null
        // To try again, or in other words.
        if (wish.isEmpty() && photo == null) { wish = now.said; photo = shown?.let { Added(jpeg, it) } }
    }

    /** One that is still being drawn comes first. */
    fun openSet(character: Bitmap): Unit { if (set?.isBusy != true && set?.character !== character) { set?.stop(); set = StickerSet(store, character) } }

    /** What was being made when the app ended. */
    fun restore(talk: String?, saved: String?) {
        if (set == null && saved != null) set = StickerSet.restore(store, saved)?.also { it.follow() }
        if (turns.isNotEmpty() || isBusy || talk == null) return
        val old = maybe { plain.decodeFromString<Saved>(talk) } ?: return
        val pictures = HashMap<String, Bitmap?>()
        set?.let { pictures[code(it.character)] = it.character }
        fun picture(code: String, isPhoto: Boolean) = pictures.getOrPut(code) {
            val bytes = Base64.decode(code, Base64.DEFAULT)
            (if (isPhoto) BitmapFactory.decodeByteArray(bytes, 0, bytes.size) else Drawing.decode(bytes))?.also { know(it, code) }
        }
        val mine = store.stickers.associateBy { it.id }
        turns = old.turns.mapNotNull { t ->
            when (t.who) {
                SavedTurn.Who.Me -> Turn.Said(t.text, t.picture?.let { picture(it, true) })
                SavedTurn.Who.Ai -> t.picture?.let { picture(it, false) }?.let { Turn.Drawn(it, t.text, t.flag) }
                SavedTurn.Who.App -> Turn.Told(t.text, t.flag, mine[t.kept])
            }
        }
        base = mine[old.base]
        last = old.last
        order = old.order
        if (order != null) { isBusy = true; job = lasting.launch { follow() } }
    }

    fun setWords(words: String) { val now = current ?: return; turns = turns.map { if (it === now) Turn.Drawn(now.image, words.trim()) else it }; save() }

    fun goBack(to: Turn.Drawn) { add(Turn.Told("この絵に戻しました。"), Turn.Drawn(to.image, to.words, to.isKept)); save() }

    suspend fun keep() {
        val now = current ?: return
        val (picture, plain) = withContext(Dispatchers.Default) { Drawing.png(Drawing.sticker(now.image, now.words)) to Drawing.png(now.image) }
        if (!store.keep(now.words, picture, plain)) return
        turns = turns.map { if (it === now) Turn.Drawn(now.image, now.words, isKept = true) else it }
        add(Turn.Told("「自分のスタンプ」に加えました。続けて書くと、同じキャラでもう1枚作れます。", kept = store.stickers.firstOrNull { it.title == now.words }))
        save()
    }

    private companion object { const val MOST_SAVED = 30 }
}

/** The talk by itself, where a notice led to it. */
@Composable internal fun StickerTalkScreen(onBack: () -> Unit) = Surface(Modifier.fillMaxSize()) { Box(Modifier.safeDrawingPadding()) { StickerMakerPage(null, onBack, onBack) } }

/** [room]: where one can be sent to right away. */
@Composable internal fun StickerMakerPage(room: Room?, onClose: () -> Unit, onBack: () -> Unit) {
    val store = LocalStore.current
    val maker = store.maker
    var leaving by remember { mutableStateOf(false) }
    val isLost = maker.isBusy || maker.set?.isBusy == true || maker.current?.isKept == false && maker.set?.isBegun != true
    var showsSet by remember { mutableStateOf(maker.set?.let { it.isBusy || it.isBegun && maker.turns.isEmpty() } == true) }
    val set = maker.set.takeIf { showsSet }
    if (leaving) Confirm("新しく作りますか？", "ここまでのやりとりと、まだ加えていない絵は消えます。", "新しく作る", isDangerous = true, no = "やめる", onNo = { leaving = false }) { maker.begin(null) }
    Column(Modifier.fillMaxWidth().then(if (store.stickerAiAllowed) Modifier.fillMaxHeight(if (room == null) 1f else 0.94f) else Modifier).imePadding()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            IconButton({ if (set != null) showsSet = false else onBack() }, Modifier.padding(end = 4.dp)) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "戻る") }
            Text(if (set == null) "スタンプを作る" else "8枚セット", Modifier.weight(1f).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
            if (maker.turns.isNotEmpty() && set == null) TextButton({ if (isLost) leaving = true else maker.begin(null) }) { Text("新しく作る") }
        }
        if (!store.stickerAiAllowed) StickerConsent { store.allowStickerAi(true) }
        else { LaunchedEffect(Unit) { maker.look() }; if (set != null) StickerSetPage(set, Modifier.weight(1f), onClose) else { MakerTalk(Modifier.weight(1f), { showsSet = true }, room?.let { to -> { made -> onClose(); store.send(made, to.id) } }); MakerInput() } }
    }
}

/** Another company than the secretary's, so it is asked separately. */
@Composable private fun StickerConsent(agree: () -> Unit) = Column(Modifier.verticalScroll(rememberScrollState()).padding(start = 20.dp, end = 20.dp, bottom = 20.dp), Arrangement.spacedBy(14.dp)) {
    val quiet = LocalColors.current.quiet
    Text("AI とチャットしながら、自分好みのスタンプを作れます。写真をもとにすることもできます。")
    HorizontalDivider()
    Text("AI に渡るもの", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleMedium)
    Text("・この画面で AI に書いた文\n・この画面で選んだ写真\n・もとにするスタンプの絵")
    Text("友だちとのトークの内容や、名前は渡しません。写真は、撮影場所などの情報を落としてから渡します。")
    HorizontalDivider()
    Text("渡したものは、このアプリのサーバーと、AI への中継をする Tachyon を通って、AI を提供する米国の OpenAI 社に届きます。サーバーでは暗号化して預かり、絵をこの端末が受け取ると消します。受け取らなくても7日で消します。Tachyon には残しません。OpenAI 社には原則最長30日残り、AI の学習には使われません。")
    Text("13歳未満の方は使えません。13歳未満の子どもが写った写真も使えません。ほかの人が写った写真は、その人に確かめてから使ってください。")
    MainButton("同意して使う", onClick = agree)
    Text("この端末での設定です。あとから「アカウント」でやめられます。", color = quiet, style = MaterialTheme.typography.bodyMedium)
}

@Composable private fun MakerTalk(modifier: Modifier, showSet: () -> Unit, send: ((OwnSticker) -> Unit)?) {
    val maker = LocalStore.current.maker
    val colors = LocalColors.current
    val list = rememberLazyListState()
    DisposableEffect(maker) { maker.isShown = true; Push.forgetStickers(); onDispose { maker.isShown = false } }
    LaunchedEffect(maker.turns.size, maker.isBusy) { list.animateScrollToItem(maker.turns.size + 1) }
    LazyColumn(modifier.fillMaxWidth(), list, PaddingValues(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        item("hello") { Hello() }
        items(maker.turns.size) { at ->
            when (val turn = maker.turns[at]) {
                is StickerMaker.Turn.Said -> Column(Modifier.fillMaxWidth().padding(start = 48.dp), Arrangement.spacedBy(4.dp), Alignment.End) {
                    turn.photo?.let { Image(it.asImageBitmap(), "選んだ写真", Modifier.size(140.dp).clip(RoundedCornerShape(18.dp)), contentScale = ContentScale.Crop) }
                    if (turn.text.isNotEmpty()) Text(turn.text, Modifier.background(colors.bubble, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp, vertical = 8.dp), colors.bubbleText)
                }
                is StickerMaker.Turn.Told -> Column(Modifier.padding(end = 48.dp), Arrangement.spacedBy(4.dp)) {
                    FromAi { Text(turn.text, Modifier.semantics { liveRegion = LiveRegionMode.Polite }, if (turn.isTrouble) MaterialTheme.colorScheme.error else Color.Unspecified) }
                    if (send != null) turn.kept?.let { FilledTonalButton({ send(it) }) { Icon(Icons.AutoMirrored.Filled.Send, null, Modifier.size(18.dp)); Text("このトークに送る", Modifier.padding(start = 8.dp)) } }
                }
                is StickerMaker.Turn.Drawn -> DrawnTurn(turn, turn === maker.current, showSet)
            }
        }
        item("end") {
            if (maker.isBusy) FromAi {
                Row(Modifier.semantics(mergeDescendants = true) { liveRegion = LiveRegionMode.Polite }, Arrangement.spacedBy(12.dp), Alignment.CenterVertically) {
                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                    Column {
                        Text(if (maker.isHandedOver) "描いています…" else "サーバーに頼んでいます…")
                        if (maker.isHandedOver) Text("1分ほどかかります。" + if (maker.rings) "アプリを閉じて大丈夫です。できたら通知します。" else "アプリを閉じても続けます。あとでまた開いてください。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
                        maker.trouble?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
                    }
                }
            }
        }
    }
}

@Composable private fun FromAi(content: @Composable () -> Unit) = Box(Modifier.background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp, vertical = 10.dp)) { content() }

/** How it begins, with what can be chosen before the first picture. */
@OptIn(ExperimentalLayoutApi::class)
@Composable private fun Hello() {
    val store = LocalStore.current
    val maker = store.maker
    val base = maker.base
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        FromAi { Text(if (base == null) "どんなスタンプにしますか？ 思いついたまま書いてください。写真を送ってもらえれば、それをもとに描きます。" else "このキャラで、どんなスタンプにしますか？") }
        if (base != null) OwnStickerImage(base, Modifier.size(120.dp))
        if (maker.turns.isNotEmpty()) return@Column
        if (base == null || maker.photo != null) {
            Text("絵の雰囲気", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
            FlowRow(Modifier.selectableGroup(), Arrangement.spacedBy(8.dp)) {
                for (style in listOf(null) + StickerMaker.Style.entries) FilterChip(maker.style == style, { maker.style = style }, { Text(style?.label ?: "おまかせ") })
            }
        }
        if (store.stickers.isNotEmpty()) {
            Text("同じキャラで作る", Modifier.semantics { heading() }, style = MaterialTheme.typography.titleSmall)
            Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).selectableGroup(), Arrangement.spacedBy(8.dp)) {
                @Composable fun choice(sticker: OwnSticker?) {
                    val isChosen = base == sticker
                    Box(Modifier.size(72.dp).border(if (isChosen) 3.dp else 1.dp, if (isChosen) LocalColors.current.accent else MaterialTheme.colorScheme.outlineVariant, RoundedCornerShape(12.dp))
                        .selectable(isChosen, role = Role.RadioButton) { maker.base = sticker }, Alignment.Center) {
                        if (sticker == null) Text("新しい\nキャラ", style = MaterialTheme.typography.labelMedium) else OwnStickerImage(sticker, Modifier.fillMaxSize().padding(6.dp))
                    }
                }
                choice(null)
                // Further back, they are found with a long press.
                for (sticker in (listOfNotNull(base) + store.stickers).distinct().take(12)) choice(sticker)
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable private fun DrawnTurn(turn: StickerMaker.Turn.Drawn, isCurrent: Boolean, showSet: () -> Unit) {
    val maker = LocalStore.current.maker
    val keeping = rememberLasting()
    var writing by remember { mutableStateOf(false) }
    val image = remember(turn) { Drawing.sticker(turn.image, turn.words).asImageBitmap() }
    Column(Modifier.padding(end = 48.dp), Arrangement.spacedBy(4.dp)) {
        FromAi { Image(image, "できたスタンプ" + turn.words.ifEmpty { null }?.let { "、$it" }.orEmpty(), Modifier.size(if (isCurrent) 200.dp else 120.dp)) }
        if (isCurrent) FlowRow(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            Button({ maker.openSet(turn.image); showSet() }, enabled = !maker.isBusy, colors = ButtonDefaults.buttonColors(LocalColors.current.fill, Color.White)) {
                Text(if (maker.set?.isBusy == true) "作っているセットを見る" else if (maker.set?.character === turn.image) "8枚セットを見る" else "このキャラで8枚セットを作る")
            }
            if (!turn.isKept) TextButton({ keeping.run { maker.keep() } }, enabled = !maker.isBusy && !keeping.busy) { Text("この1枚を加える") }
            TextButton({ writing = true }, enabled = !maker.isBusy) { Text(if (turn.words.isEmpty()) "文字を入れる" else "文字を変える") }
        } else TextButton({ maker.goBack(turn) }, enabled = !maker.isBusy) { Text("この絵に戻す") }
    }
    if (writing) {
        var words by remember { mutableStateOf(turn.words) }
        AlertDialog({ writing = false }, title = { Text("スタンプの文字") }, text = {
            OutlinedTextField(words, { new -> words = new.replace("\n", "").let { it.substring(0, it.offsetByCodePoints(0, minOf(Drawing.MOST_WORDS, it.codePointCount(0, it.length)))) } }, Modifier.fillMaxWidth(),
                label = { Text("${Drawing.MOST_WORDS}文字まで。空にすると消えます") }, singleLine = true)
        }, confirmButton = { TextButton({ writing = false; maker.setWords(words) }) { Text("決定") } }, dismissButton = { TextButton({ writing = false }) { Text("キャンセル") } })
    }
}

@Composable private fun MakerInput() {
    val store = LocalStore.current
    val maker = store.maker
    val colors = LocalColors.current
    val context = LocalContext.current.applicationContext
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { chosen ->
        if (chosen != null) lasting.launch {
            val jpeg = Picture.from(context, chosen, 1024, Drawing.MOST_MODEL)?.jpeg
            val shown = jpeg?.let { Photos.decode(it, 400) }
            if (shown == null) store.error = "写真を読み込めませんでした。" else maker.photo = StickerMaker.Added(jpeg, shown)
        }
    }
    val about = maker.about
    Column(Modifier.fillMaxWidth().padding(bottom = 8.dp)) {
        val ideas = if (maker.current != null) listOf("もっと笑顔にして", "手を振っているところ", "帽子をかぶせて", "もっとシンプルに") else listOf("ふとんで丸まる、眠そうな柴犬", "コーヒーを飲むペンギン", "旗を振って応援するうさぎ")
        if (!maker.isBusy && maker.wish.isEmpty() && maker.photo == null && maker.canDraw && (maker.base == null || maker.current != null)) Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 16.dp), Arrangement.spacedBy(8.dp)) {
            for (idea in ideas) SuggestionChip({ maker.wish = idea }, { Text(idea) })
        }
        maker.photo?.let { photo ->
            Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), Arrangement.spacedBy(10.dp), Alignment.CenterVertically) {
                Image(photo.shown.asImageBitmap(), "選んだ写真", Modifier.size(56.dp).clip(RoundedCornerShape(12.dp)), contentScale = ContentScale.Crop)
                Text("送ると、OpenAI 社の AI に届きます。13歳未満の子どもが写った写真は使えません。", Modifier.weight(1f), colors.quiet, style = MaterialTheme.typography.bodySmall)
                IconButton({ maker.photo = null }) { Icon(Icons.Default.Close, "写真を外す") }
            }
        }
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), Arrangement.spacedBy(4.dp), Alignment.Bottom) {
            IconButton({ picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }, Modifier.padding(bottom = 4.dp).size(48.dp), enabled = !maker.isBusy && maker.canDraw) { Icon(Icons.Outlined.Image, "写真を選ぶ") }
            TextField(maker.wish, { maker.wish = it.take(300) }, Modifier.weight(1f), placeholder = { Text(if (maker.current == null) "どんなスタンプ？" else "直したいところや、次の1枚") }, maxLines = 5, shape = RoundedCornerShape(28.dp),
                colors = TextFieldDefaults.colors(focusedContainerColor = colors.received, unfocusedContainerColor = colors.received, focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent))
            FilledIconButton({ maker.ask() }, Modifier.padding(bottom = 4.dp).size(48.dp), enabled = maker.canAsk, colors = IconButtonDefaults.filledIconButtonColors(colors.fill, Color.White)) { Icon(Icons.AutoMirrored.Filled.Send, "送信") }
        }
        val note = when { about == null -> null; !about.on -> "このサーバーでは、まだ使えません。"; about.left == 0 -> "今日はもう作れません。明日の朝9時を過ぎると、また作れます。"; else -> "今日はあと${about.left}枚作れます。" }
        note?.let { Text(it, Modifier.padding(horizontal = 20.dp, vertical = 4.dp), colors.quiet, style = MaterialTheme.typography.bodySmall) }
    }
}
