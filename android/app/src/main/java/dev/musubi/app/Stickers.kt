package dev.musubi.app

import androidx.annotation.DrawableRes
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import kotlinx.serialization.Serializable

/** A sticker that this app has. Its picture is made by stickers/draw.py. The Apple apps have the same in Stickers.swift.
 * [id]: all that a message says about it, so it never changes its meaning.
 * [title]: what it says, for the ear, for notifications and wherever only words can go. */
class Sticker(val id: String, val title: String, @param:DrawableRes val picture: Int) {
    val body: String get() = plain.encodeToString(Said(id))

    @Serializable private class Said(val id: String)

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
        /** The other person may have a newer app with more of them. */
        fun words(id: String): String = "スタンプ" + (known(id)?.let { "：${it.title}" } ?: "")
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

/** One tap sends it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable internal fun StickerPicker(onClose: () -> Unit, send: (Sticker) -> Unit) = ModalBottomSheet(onClose) {
    Text("スタンプ", Modifier.padding(horizontal = 20.dp, vertical = 8.dp).semantics { heading() }, style = MaterialTheme.typography.titleMedium)
    LazyVerticalGrid(GridCells.Adaptive(76.dp), contentPadding = PaddingValues(16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        items(Sticker.all, { it.id }) { sticker ->
            Image(painterResource(sticker.picture), sticker.title, Modifier.aspectRatio(1f).clip(RoundedCornerShape(12.dp)).clickable(onClickLabel = "送信") { onClose(); send(sticker) })
        }
    }
}
