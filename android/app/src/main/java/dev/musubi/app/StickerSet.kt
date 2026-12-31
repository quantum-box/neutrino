package dev.musubi.app

import android.graphics.Bitmap
import android.util.Base64
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

/** Several stickers of one [character], drawn together. Each is kept as soon as it is there, so that closing the app loses none of them.
 * The Apple apps have the same in StickerSet.swift. */
class StickerSet(private val store: Store, val character: Bitmap) {
    enum class Stage { Waiting, Drawing, Done, Failed }
    /** [pose]: what the AI is told. [image]: without the words. [made]: with them. */
    data class Piece(val pose: String, val words: String, val stage: Stage = Stage.Waiting, val image: Bitmap? = null, val made: Bitmap? = null, val kept: OwnSticker? = null, val trouble: String? = null)

    var pieces: List<Piece> by mutableStateOf(IDEAS.map { (words, pose) -> Piece(pose, words) })
        private set
    var isBegun by mutableStateOf(false)
        private set
    /** How many good ones may still be drawn anew. */
    var redos by mutableIntStateOf(REDOS)
        private set
    val done: Int get() = pieces.count { it.stage == Stage.Done }
    val isBusy: Boolean get() = pieces.any { it.stage == Stage.Drawing }
    private val work = SupervisorJob()
    /** The painter takes only so many a minute. */
    private val few = Semaphore(4)

    fun stop() = work.cancel()

    private fun change(at: Int, to: (Piece) -> Piece) { pieces = pieces.mapIndexed { n, piece -> if (n == at) to(piece) else piece } }

    fun begin() { if (!isBegun) { isBegun = true; pieces.indices.forEach(::draw) } }

    fun edit(at: Int, pose: String, words: String) {
        val before = pieces[at]
        if (before.stage == Stage.Drawing) return
        change(at) { it.copy(pose = pose.trim().ifEmpty { it.pose }, words = words.trim()) }
        if (before.image != null && before.words != words.trim()) lasting.launch(work) { put(at, before.image, isNew = false) }
    }

    fun drawAgain(at: Int) {
        val isGood = pieces[at].stage == Stage.Done
        if (pieces[at].stage == Stage.Drawing || isGood && redos == 0) return
        if (isGood) redos--
        draw(at, isGood)
    }

    private fun draw(at: Int) = draw(at, false)
    private fun draw(at: Int, isRedo: Boolean) {
        change(at) { it.copy(stage = Stage.Drawing, trouble = null) }
        lasting.launch(work) {
            few.withPermit {
                try {
                    val image = withContext(Dispatchers.Default) {
                        val from = Base64.encodeToString(Drawing.model(Drawing.png(character)), Base64.NO_WRAP)
                        Drawing.decode(store.draw(StickerMaker.Wish(pieces[at].pose, null, from)))
                    } ?: throw ApiError(1, "この絵は表示できませんでした。")
                    put(at, image, isNew = true)
                } catch (e: CancellationException) { throw e } catch (e: Exception) {
                    if (isRedo) redos++
                    change(at) { it.copy(stage = if (it.image == null) Stage.Failed else Stage.Done, trouble = e.message ?: "うまく作れませんでした。") }
                }
            }
            if (!isBusy) store.maker.look()
        }
    }

    /** In place of the one before, here and among mine. */
    private suspend fun put(at: Int, image: Bitmap, isNew: Boolean) {
        val words = pieces[at].words
        val (made, picture, plain) = withContext(Dispatchers.Default) { Drawing.sticker(image, words).let { Triple(it, Drawing.png(it), Drawing.png(image)) } }
        // Drawn anew meanwhile. That one gets the words.
        if (!isNew && pieces[at].stage == Stage.Drawing) return
        if (!store.keep(words, picture, plain)) throw ApiError(1, "この端末に保存できませんでした。")
        val old = pieces[at].kept
        change(at) { it.copy(stage = Stage.Done, image = image, made = made, kept = store.stickers.firstOrNull(), trouble = null) }
        // The same picture has the same id.
        if (old != null && pieces.none { it.kept?.id == old.id }) store.drop(old)
    }

    companion object {
        const val REDOS = 2
        const val MOST_POSE = 100
        val IDEAS = listOf(
            "おはよう" to "朝日を浴びて、元気に片手を上げる",
            "おやすみ" to "布団に入って、目を閉じて眠る",
            "ありがとう" to "両手を胸の前で合わせて、うれしそうにほほえむ",
            "ごめんね" to "申し訳なさそうに、頭を下げる",
            "りょうかい" to "自信のある顔で、親指を立てる",
            "おつかれさま" to "湯のみのお茶を、そっと差し出す",
            "やったー" to "両手を上げて、跳びはねて喜ぶ",
            "だいすき" to "大きなハートを抱きしめる",
        )
    }
}

@Composable internal fun StickerSetPage(set: StickerSet, modifier: Modifier, onClose: () -> Unit) {
    val maker = LocalStore.current.maker
    val colors = LocalColors.current
    var editing: Int? by remember { mutableStateOf(null) }
    val left = maker.about?.left ?: 0
    Column(modifier.fillMaxWidth()) {
        LazyVerticalGrid(GridCells.Adaptive(150.dp), Modifier.weight(1f), contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp), horizontalArrangement = Arrangement.spacedBy(10.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            item("about", { GridItemSpan(maxLineSpan) }) {
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Image(remember(set) { Drawing.sticker(set.character, "").asImageBitmap() }, "このキャラ", Modifier.size(84.dp))
                    Text(when {
                        !set.isBegun -> "このキャラで、次の8枚を描きます。押すと、ポーズと文字を変えられます。"
                        set.isBusy -> "描いています（${set.done}/${set.pieces.size}枚）。数分かかることがあります。アプリを開いたままお待ちください。"
                        set.done == set.pieces.size -> "${set.done}枚できました。「自分のスタンプ」に入っています。"
                        else -> "${set.done}枚できました。描けなかったものは、押すともう一度試せます。"
                    }, Modifier.semantics { liveRegion = LiveRegionMode.Polite })
                }
            }
            items(set.pieces.size) { at -> PieceCell(set.pieces[at]) { editing = at } }
        }
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), Arrangement.spacedBy(8.dp)) {
            if (!set.isBegun) {
                // Where the price goes, once there is one.
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("${set.pieces.size}枚セット", Modifier.weight(1f), fontWeight = FontWeight.Bold)
                    Text("試用中は無料", color = colors.accent, fontWeight = FontWeight.Bold)
                }
                Text("気に入らない絵は、${StickerSet.REDOS}枚まで描き直せます。文字は何度でも変えられます。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
                MainButton("${set.pieces.size}枚を描く", enabled = maker.canDraw && left >= set.pieces.size) { set.begin() }
                if (maker.about != null && left < set.pieces.size) Text("今日の残りは${left}枚なので、セットは作れません。明日の朝9時を過ぎると、また作れます。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
            } else {
                Text("描き直しは、あと${set.redos}枚できます。絵を押してください。", color = colors.quiet, style = MaterialTheme.typography.bodySmall)
                if (!set.isBusy) MainButton("トークに戻る", onClick = onClose)
            }
        }
    }
    editing?.let { at -> PieceEditor(set, at) { editing = null } }
}

@Composable private fun PieceCell(piece: StickerSet.Piece, onEdit: () -> Unit) {
    val colors = LocalColors.current
    val quiet = MaterialTheme.typography.bodySmall
    Column(Modifier.clip(RoundedCornerShape(16.dp)).background(colors.received).clickable(piece.stage != StickerSet.Stage.Drawing, "変える", Role.Button, onClick = onEdit).padding(10.dp), Arrangement.spacedBy(4.dp), Alignment.CenterHorizontally) {
        Box(Modifier.fillMaxWidth().aspectRatio(1f), Alignment.Center) {
            piece.made?.let { made -> Image(remember(made) { made.asImageBitmap() }, piece.words.ifEmpty { piece.pose }, Modifier.fillMaxSize(), alpha = if (piece.stage == StickerSet.Stage.Drawing) 0.3f else 1f) }
            when {
                piece.stage == StickerSet.Stage.Drawing -> CircularProgressIndicator(Modifier.size(28.dp))
                piece.made != null -> {}
                piece.stage == StickerSet.Stage.Failed -> Text(piece.trouble.orEmpty(), color = MaterialTheme.colorScheme.error, textAlign = TextAlign.Center, style = quiet)
                else -> Text(piece.pose, color = colors.quiet, textAlign = TextAlign.Center, style = MaterialTheme.typography.bodyMedium)
            }
        }
        if (piece.made == null) Text(piece.words.ifEmpty { "文字なし" }, fontWeight = FontWeight.Bold, textAlign = TextAlign.Center)
        else piece.trouble?.let { Text(it, color = MaterialTheme.colorScheme.error, style = quiet) }
    }
}

@Composable private fun PieceEditor(set: StickerSet, at: Int, onClose: () -> Unit) {
    val piece = set.pieces[at]
    var pose by remember { mutableStateOf(piece.pose) }
    var words by remember { mutableStateOf(piece.words) }
    val isDone = piece.stage == StickerSet.Stage.Done
    val canDraw = LocalStore.current.maker.canDraw
    fun cut(text: String, most: Int) = text.replace("\n", "").let { it.substring(0, it.offsetByCodePoints(0, minOf(most, it.codePointCount(0, it.length)))) }
    AlertDialog(onClose, title = { Text("ポーズと文字") }, text = {
        Column(Modifier.verticalScroll(rememberScrollState()), Arrangement.spacedBy(10.dp)) {
            OutlinedTextField(pose, { pose = cut(it, StickerSet.MOST_POSE) }, Modifier.fillMaxWidth(), label = { Text("ポーズや表情") }, maxLines = 4)
            OutlinedTextField(words, { words = cut(it, Drawing.MOST_WORDS) }, Modifier.fillMaxWidth(), label = { Text("文字（${Drawing.MOST_WORDS}文字まで）") }, singleLine = true)
            if (isDone) Text("ポーズを変えたときは、「描き直す」を押してください。", color = LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
        }
    }, confirmButton = {
        if (set.isBegun) TextButton({ set.edit(at, pose, words); set.drawAgain(at); onClose() }, enabled = canDraw && (!isDone || set.redos > 0)) { Text(if (isDone) "描き直す（あと${set.redos}枚）" else "もう一度描く") }
        if (!set.isBegun || isDone) TextButton({ set.edit(at, pose, words); onClose() }) { Text(if (isDone) "文字を決定" else "決定") }
    }, dismissButton = { TextButton(onClose) { Text("キャンセル") } })
}
