package dev.musubi.app

import android.content.ContentValues
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ColorSpace
import android.graphics.ImageDecoder
import android.graphics.PixelFormat
import android.graphics.PorterDuff
import android.net.Uri
import android.os.Build
import android.provider.MediaStore
import android.util.LruCache
import android.widget.Toast
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectTransformGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Error
import androidx.compose.material.icons.outlined.Download
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.DpSize
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.UUID
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** A photo made ready to be sent: small enough, and with nothing in it but the picture itself. The Apple apps have the same in Photos.swift. */
class Picture private constructor(val jpeg: ByteArray, val width: Int, val height: Int) {
    companion object {
        const val LONGEST_SIDE = 2048
        /** As in vault/src/photos.rs. */
        private const val MOST_BYTES = (4 shl 20) - (64 shl 10) - 4

        /** Where and when it was taken, and with what, stays behind: only the pixels are taken over. `null` if it cannot be read. */
        suspend fun from(context: Context, uri: Uri, longest: Int = LONGEST_SIDE, most: Int = MOST_BYTES): Picture? = withContext(Dispatchers.IO) {
            try {
                val image = decode(ImageDecoder.createSource(context.contentResolver, uri), longest)
                try {
                    listOf(80, 60, 40, 20).firstNotNullOfOrNull { quality ->
                        val out = ByteArrayOutputStream()
                        if (image.compress(Bitmap.CompressFormat.JPEG, quality, out) && out.size() <= most) Picture(out.toByteArray(), image.width, image.height) else null
                    }
                } finally { image.recycle() }
            } catch (_: Exception) { null } catch (_: OutOfMemoryError) { null }
        }

        /** One that this app has made itself. */
        fun sticker(png: ByteArray): Picture? = Drawing.decode(png)?.let { Picture(png, it.width, it.height) }

        /** Never larger in memory than asked for, whatever the file says about itself. */
        internal fun decode(source: ImageDecoder.Source, longest: Int): Bitmap = ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            val scale = minOf(1f, longest.toFloat() / maxOf(info.size.width, info.size.height))
            decoder.setTargetSize((info.size.width * scale).toInt().coerceAtLeast(1), (info.size.height * scale).toInt().coerceAtLeast(1))
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            decoder.setTargetColorSpace(ColorSpace.get(ColorSpace.Named.SRGB))
            // White behind a picture that can be seen through.
            decoder.setPostProcessor { it.drawColor(android.graphics.Color.WHITE, PorterDuff.Mode.DST_OVER); PixelFormat.OPAQUE }
        }
    }
}

/** A photo on its way out. Only in memory: one that is not out when the app ends has to be chosen again. */
data class SendingPhoto(
    val roomId: String, val picture: Picture, /** Of a sticker. */ val title: String? = null, val id: String = UUID.randomUUID().toString(),
    /** Sealed once, so that trying again does not leave a second file at the server. */
    val sealed: Vault.Sealed? = null, val isAtServer: Boolean = false,
    /** The ids under which its message was tried. */
    val tries: List<String> = emptyList(),
    /** Waits for me to decide. */
    val held: Boolean = false,
)

/** Photos from the server. They stay sealed on this device too, in a folder that the system may empty. */
object Photos {
    private val folder: File get() = File(Place.context.cacheDir, "photos")
    private val shown = object : LruCache<String, Bitmap>(48 shl 20) { override fun sizeOf(key: String, value: Bitmap) = value.byteCount }
    private val broken get() = ApiError(1, "この写真は表示できません。")

    suspend fun jpeg(photo: Photo, room: String, token: String?): ByteArray = withContext(Dispatchers.IO) {
        // The vault let only plain names through.
        val file = File(folder, photo.file)
        maybe { if (file.exists()) Vault.open(photo, file.readBytes()) else null }?.let { return@withContext it }
        val sealed = Api.bytes("GET", "/v1/mls/rooms/$room/files/${photo.file}", token, null)
        val jpeg = try { Vault.open(photo, sealed) } catch (_: KeyError) { throw broken }
        keep(sealed, photo.file)
        jpeg
    }

    /** It can be fetched again if this fails. */
    fun keep(sealed: ByteArray, name: String) { maybe { File(folder, name).replace(sealed) } }

    suspend fun image(photo: Photo, room: String, token: String?, longest: Int): Bitmap {
        val key = "${photo.file}:$longest"
        shown.get(key)?.let { return it }
        val image = decode(jpeg(photo, room, token), longest) ?: throw broken
        shown.put(key, image)
        return image
    }

    suspend fun sticker(picture: Photo, room: String, token: String?): Bitmap {
        shown.get(picture.file)?.let { return it }
        val png = jpeg(picture, room, token)
        val image = withContext(Dispatchers.Default) { Drawing.decode(png) } ?: throw broken
        shown.put(picture.file, image)
        return image
    }

    /** Whoever sent it chose these bytes, so only what every app here sends is looked at. */
    suspend fun decode(jpeg: ByteArray, longest: Int): Bitmap? = withContext(Dispatchers.Default) {
        val about = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(jpeg, 0, jpeg.size, about)
        if (about.outMimeType != "image/jpeg") null
        else try { Picture.decode(ImageDecoder.createSource(java.nio.ByteBuffer.wrap(jpeg)), longest) } catch (_: Exception) { null } catch (_: OutOfMemoryError) { null }
    }

    fun forget() { shown.evictAll(); folder.deleteRecursively() }

    /** Older systems would want the right to all files for this. */
    val canSave: Boolean get() = Build.VERSION.SDK_INT >= 29
    suspend fun save(jpeg: ByteArray): Boolean = withContext(Dispatchers.IO) {
        if (Build.VERSION.SDK_INT < 29) return@withContext false
        val all = Place.context.contentResolver
        val about = ContentValues().apply {
            put(MediaStore.Images.Media.DISPLAY_NAME, "musubi-${now()}.jpg")
            put(MediaStore.Images.Media.MIME_TYPE, "image/jpeg")
            put(MediaStore.Images.Media.IS_PENDING, 1)
        }
        val new = maybe { all.insert(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), about) } ?: return@withContext false
        try {
            all.openOutputStream(new)!!.use { it.write(jpeg) }
            all.update(new, ContentValues().apply { put(MediaStore.Images.Media.IS_PENDING, 0) }, null, null) == 1
        } catch (_: Exception) { maybe { all.delete(new, null, null) }; false }
    }
}

// On screen

/** How large a photo is in a chat. Very long ones are cut there, and whole when opened. */
private fun size(width: Int, height: Int): DpSize {
    val shape = (width.toFloat() / maxOf(height, 1)).coerceIn(0.5f, 2f)
    return if (shape > 1) DpSize(260.dp, 260.dp / shape) else DpSize(260.dp * shape, 260.dp)
}

@Composable internal fun PhotoBubble(message: Message, photo: Photo, mine: Boolean, onMenu: () -> Unit, open: () -> Unit) {
    val store = LocalStore.current
    var image: ImageBitmap? by remember(photo.file) { mutableStateOf(null) }
    var problem by remember(photo.file) { mutableStateOf(false) }
    var tries by remember { mutableIntStateOf(0) }
    // It may have failed only for want of a connection.
    LaunchedEffect(photo.file, tries, store.online) {
        if (image != null) return@LaunchedEffect
        problem = false
        try { image = Photos.image(photo, message.roomId, store.token, 800).asImageBitmap() } catch (e: CancellationException) { throw e } catch (_: Exception) { problem = true }
    }
    val who = if (mine) "自分" else store.user(message.senderId).name
    Box(Modifier.size(size(photo.w, photo.h)).clip(RoundedCornerShape(18.dp)).background(LocalColors.current.received)
        .clickable(onClickLabel = if (problem) "もう一度読み込む" else "開く") { if (problem) tries++ else open() }
        .semantics(mergeDescendants = true) { contentDescription = "$who、写真"; stateDescription = message.createdAt.clock; onLongClick("メニューを開く") { onMenu(); true } }, Alignment.Center) {
        val found = image
        if (found != null) Image(found, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop)
        else if (problem) Text("もう一度読み込む", Modifier.padding(8.dp), textAlign = TextAlign.Center, style = MaterialTheme.typography.bodySmall)
        else CircularProgressIndicator(Modifier.size(28.dp))
    }
}

/** Mine, not out yet. */
@Composable internal fun SendingPhotoBubble(item: SendingPhoto) {
    val store = LocalStore.current
    var image: ImageBitmap? by remember(item.id) { mutableStateOf(null) }
    var menu by remember { mutableStateOf(false) }
    val what = if (item.title == null) "写真" else "スタンプ"
    LaunchedEffect(item.id) { image = (if (item.title == null) Photos.decode(item.picture.jpeg, 800) else withContext(Dispatchers.Default) { Drawing.decode(item.picture.jpeg) })?.asImageBitmap() }
    Column(Modifier.fillMaxWidth().padding(start = 48.dp, top = 2.dp), Arrangement.spacedBy(4.dp), Alignment.End) {
        Box((if (item.title != null) Modifier.size(150.dp) else Modifier.size(size(item.picture.width, item.picture.height)).clip(RoundedCornerShape(18.dp)).background(LocalColors.current.received))
            .clearAndSetSemantics { contentDescription = if (item.held) what else "${what}を送信しています" }, Alignment.Center) {
            image?.let { Image(it, null, Modifier.fillMaxSize().alpha(0.6f), contentScale = ContentScale.Crop) }
            if (!item.held) CircularProgressIndicator(Modifier.size(28.dp))
        }
        val error = MaterialTheme.colorScheme.error
        if (item.held) Box {
            TextButton({ menu = true }, colors = ButtonDefaults.textButtonColors(contentColor = LocalColors.current.over ?: error)) { Icon(Icons.Default.Error, null, Modifier.size(18.dp)); Text("未送信", Modifier.padding(start = 6.dp)) }
            DropdownMenu(menu, { menu = false }) {
                DropdownMenuItem({ Text("もう一度送信") }, { menu = false; store.retry(item) })
                DropdownMenuItem({ Text("削除", color = error) }, { menu = false; store.discard(item) })
            }
        }
    }
}

/** One photo on the whole screen. */
@Composable internal fun PhotoPage(message: Message, photo: Photo, onClose: () -> Unit) = Dialog(onClose, DialogProperties(usePlatformDefaultWidth = false, decorFitsSystemWindows = false)) {
    val store = LocalStore.current
    val context = LocalContext.current
    var jpeg: ByteArray? by remember { mutableStateOf(null) }
    var image: ImageBitmap? by remember { mutableStateOf(null) }
    var problem: String? by remember { mutableStateOf(null) }
    var zoom by remember { mutableFloatStateOf(1f) }
    var place by remember { mutableStateOf(Offset.Zero) }
    LaunchedEffect(photo.file) {
        try {
            val found = Photos.jpeg(photo, message.roomId, store.token)
            image = Photos.decode(found, Picture.LONGEST_SIDE)?.asImageBitmap()
            if (image == null) problem = "この写真は表示できません。" else jpeg = found
        } catch (e: CancellationException) { throw e } catch (e: Exception) { problem = e.message }
    }
    Box(Modifier.fillMaxSize().background(Color.Black), Alignment.Center) {
        val found = image
        if (found != null) Image(found, "${store.user(message.senderId).name}からの写真", Modifier.fillMaxSize()
            .pointerInput(Unit) {
                detectTransformGestures { _, pan, pinch, _ ->
                    zoom = (zoom * pinch).coerceIn(1f, 6f)
                    // Not so far that the photo is lost from sight.
                    val (x, y) = size.width * (zoom - 1) / 2 to size.height * (zoom - 1) / 2
                    place = Offset((place.x + pan.x).coerceIn(-x, x), (place.y + pan.y).coerceIn(-y, y))
                }
            }
            .pointerInput(Unit) { detectTapGestures(onDoubleTap = { zoom = if (zoom > 1f) 1f else 2.5f; place = Offset.Zero }) }
            .graphicsLayer { scaleX = zoom; scaleY = zoom; translationX = place.x; translationY = place.y }, contentScale = ContentScale.Fit)
        else problem?.let { Text(it, Modifier.padding(24.dp), Color.White, textAlign = TextAlign.Center) } ?: CircularProgressIndicator(color = Color.White)
        Row(Modifier.align(Alignment.TopCenter).fillMaxWidth().background(Color.Black.copy(alpha = 0.5f)).safeDrawingPadding().padding(4.dp), Arrangement.SpaceBetween, Alignment.CenterVertically) {
            IconButton(onClose) { Icon(Icons.Default.Close, "閉じる", tint = Color.White) }
            Text("${message.createdAt.day} ${message.createdAt.clock}", color = Color.White)
            val ready = jpeg
            if (ready != null && Photos.canSave) IconButton({
                lasting.launch { Toast.makeText(context.applicationContext, if (Photos.save(ready)) "保存しました" else "保存できませんでした", Toast.LENGTH_SHORT).show() }
            }) { Icon(Icons.Outlined.Download, "この端末に保存", tint = Color.White) }
            else Box(Modifier.size(48.dp))
        }
    }
}
