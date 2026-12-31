package dev.musubi.app

import androidx.annotation.DrawableRes
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.outlined.AutoAwesome
import androidx.compose.material.icons.outlined.Delete
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable

/** A sticker that this app has. Its picture is made by stickers/draw.py. The Apple apps have the same in Stickers.swift.
 * [id]: all that a message says about it, so it never changes its meaning.
 * [title]: what it says, for the ear, for notifications and wherever only words can go. */
class Sticker(val id: String, val title: String, @param:DrawableRes val picture: Int) {
    val body: String get() = plain.encodeToString(Said(id))

    @Serializable private class Said(val id: String)
    /** What a message says about one that somebody has made. */
    @Serializable class Own(val id: String = OWN, val title: String, val picture: Photo)

    companion object {
        const val KIND = "sticker"
        val all = listOf(
            Sticker("morning", "おはよう", R.drawable.sticker_morning),
            Sticker("night", "おやすみ", R.drawable.sticker_night),
            Sticker("thanks", "ありがとう", R.drawable.sticker_thanks),
            Sticker("sorry", "ごめんね", R.drawable.sticker_sorry),
            Sticker("ok", "りょうかい", R.drawable.sticker_ok),
            Sticker("good", "いいね", R.drawable.sticker_good),
            Sticker("yay", "やったー", R.drawable.sticker_yay),
            Sticker("love", "だいすき", R.drawable.sticker_love),
            Sticker("laugh", "あはは", R.drawable.sticker_laugh),
            Sticker("cry", "うえーん", R.drawable.sticker_cry),
            Sticker("wow", "えっ！？", R.drawable.sticker_wow),
            Sticker("tired", "おつかれさま", R.drawable.sticker_tired),
            Sticker("home", "かえるね", R.drawable.sticker_home),
            Sticker("congrats", "おめでとう", R.drawable.sticker_congrats),
            Sticker("please", "おねがい", R.drawable.sticker_please),
            Sticker("wait", "まってね", R.drawable.sticker_wait),
        )

        fun known(id: String): Sticker? = all.firstOrNull { it.id == id }
        /** The id of all that somebody has made. */
        const val OWN = "own"
        /** The other person may have a newer app with more of them. [title]: on one that somebody has made. */
        fun words(id: String, title: String? = null): String = "スタンプ" + ((title ?: known(id)?.title)?.ifBlank { null }?.let { "：$it" } ?: "")
        fun id(body: String): String? = maybe { plain.decodeFromString<Said>(body).id }
    }
}

@Composable internal fun StickerImage(id: String, modifier: Modifier = Modifier) {
    val known = Sticker.known(id)
    if (known != null) Image(painterResource(known.picture), known.title, modifier.size(150.dp))
    else Text("新しいスタンプです。アプリを更新すると見られます。", modifier.background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp, vertical = 8.dp),
        LocalColors.current.quiet, style = MaterialTheme.typography.bodySmall)
}

@Composable internal fun StickerBubble(message: Message, id: String, mine: Boolean, onMenu: () -> Unit) {
    val who = if (mine) "自分" else LocalStore.current.user(message.senderId).name
    StickerImage(id, Modifier.clearAndSetSemantics { contentDescription = "$who、${Sticker.words(id)}"; stateDescription = message.createdAt.clock; onLongClick("メニューを開く") { onMenu(); true } })
}

@Composable internal fun DrawnBubble(message: Message, drawn: Message.Drawn, mine: Boolean, onMenu: () -> Unit) {
    val store = LocalStore.current
    var image: ImageBitmap? by remember(drawn.picture.file) { mutableStateOf(null) }
    var problem by remember(drawn.picture.file) { mutableStateOf(false) }
    var tries by remember { mutableIntStateOf(0) }
    // It may have failed only for want of a connection.
    LaunchedEffect(drawn.picture.file, tries, store.online) {
        if (image != null) return@LaunchedEffect
        problem = false
        try { image = Photos.sticker(drawn.picture, message.roomId, store.token).asImageBitmap() } catch (e: CancellationException) { throw e } catch (_: Exception) { problem = true }
    }
    val who = if (mine) "自分" else store.user(message.senderId).name
    Box(Modifier.size(150.dp).then(if (problem) Modifier.clickable(onClickLabel = "もう一度読み込む") { tries++ } else Modifier)
        .semantics(mergeDescendants = true) { contentDescription = "$who、${message.stickerWords}"; stateDescription = message.createdAt.clock; onLongClick("メニューを開く") { onMenu(); true } }, Alignment.Center) {
        val found = image
        if (found != null) Image(found, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        else if (problem) Text("もう一度読み込む", Modifier.background(LocalColors.current.received, RoundedCornerShape(18.dp)).padding(horizontal = 14.dp, vertical = 8.dp), style = MaterialTheme.typography.bodySmall)
        else CircularProgressIndicator(Modifier.size(28.dp))
    }
}

/** All stickers, and the way to new ones. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun StickerSheet(room: Room, onClose: () -> Unit) {
    val store = LocalStore.current
    // One that is being made shows again.
    var making by remember { mutableStateOf(store.maker.isBusy || store.maker.drawn != null) }
    ModalBottomSheet(onClose, sheetState = rememberModalBottomSheetState(skipPartiallyExpanded = making)) {
        if (making) StickerMakerPage { making = false } else StickerGrid(onClose, room) { making = true }
    }
}

/** One tap sends it. */
@OptIn(ExperimentalFoundationApi::class)
@Composable private fun StickerGrid(onClose: () -> Unit, room: Room, make: () -> Unit) {
    val store = LocalStore.current
    var dropping: OwnSticker? by remember { mutableStateOf(null) }
    val cell = Modifier.aspectRatio(1f).clip(RoundedCornerShape(12.dp))
    @Composable fun Name(text: String) = Text(text, Modifier.padding(vertical = 4.dp).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
    LazyVerticalGrid(GridCells.Adaptive(76.dp), contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        item("own", { GridItemSpan(maxLineSpan) }) { Name("自分のスタンプ") }
        item("make") {
            Column(cell.background(MaterialTheme.colorScheme.secondaryContainer).clickable(role = Role.Button, onClick = make), Arrangement.Center, Alignment.CenterHorizontally) {
                Icon(Icons.Default.Add, null, tint = LocalColors.current.accent)
                Text("AI で作る", color = LocalColors.current.accent, style = MaterialTheme.typography.labelMedium)
            }
        }
        items(store.stickers, { "own:${it.id}" }) { sticker ->
            var menu by remember { mutableStateOf(false) }
            Box {
                OwnStickerImage(sticker, cell.combinedClickable(onClickLabel = "送信", onLongClickLabel = "メニューを開く", onLongClick = { menu = true }) { onClose(); store.send(sticker, room.id) })
                DropdownMenu(menu, { menu = false }) {
                    DropdownMenuItem({ Text("同じキャラで作る") }, { menu = false; store.maker.begin(sticker); make() }, leadingIcon = { Icon(Icons.Outlined.AutoAwesome, null) })
                    DropdownMenuItem({ Text("削除", color = MaterialTheme.colorScheme.error) }, { menu = false; dropping = sticker }, leadingIcon = { Icon(Icons.Outlined.Delete, null, tint = MaterialTheme.colorScheme.error) })
                }
            }
        }
        item("cat", { GridItemSpan(maxLineSpan) }) { Name("ねこ") }
        items(Sticker.all, { it.id }) { sticker ->
            Image(painterResource(sticker.picture), sticker.title, cell.clickable(onClickLabel = "送信") { onClose(); store.send(sticker, room.id) })
        }
    }
    dropping?.let { sticker ->
        Confirm("このスタンプを削除しますか？", "自分のスタンプから消えます。送ったものは、トークに残ります。", "削除", isDangerous = true, no = "やめる", onNo = { dropping = null }) { dropping = null; store.drop(sticker) }
    }
}

@Composable internal fun OwnStickerImage(sticker: OwnSticker, modifier: Modifier) {
    val store = LocalStore.current
    val image by produceState<ImageBitmap?>(null, sticker.id) { value = withContext(Dispatchers.Default) { store.picture(sticker)?.let { Drawing.decode(it, 256) }?.asImageBitmap() } }
    val name = sticker.title.ifBlank { "文字のないスタンプ" }
    Box(modifier.semantics { contentDescription = name }) { image?.let { Image(it, null, Modifier.fillMaxSize(), contentScale = ContentScale.Fit) } }
}
