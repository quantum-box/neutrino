package dev.musubi.app

import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Group
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** The colours a person can choose, the same as on Apple devices. */
enum class Theme(val label: String, private val bubble: Pair<Long, Long>, private val accents: Pair<Long, Long>) {
    Blue("青", 0xFF1769E0 to 0xFF1F6FE5, 0xFF1460D0 to 0xFF6FAEFF),
    Sky("水色", 0xFFCFE5FF to 0xFF9CC8FF, 0xFF1460D0 to 0xFF8CC4FF),
    Teal("青緑", 0xFF0B7A75 to 0xFF0B7A75, 0xFF0A6F6A to 0xFF5CCFC6),
    Navy("紺", 0xFF26518F to 0xFF2F62AD, 0xFF26518F to 0xFF8FB4EE);

    private fun pick(pair: Pair<Long, Long>, dark: Boolean) = Color(if (dark) pair.second else pair.first)
    /** The bubble of a message I sent. */
    fun bubble(dark: Boolean): Color = pick(bubble, dark)
    val bubbleText: Color get() = if (this == Sky) Color.Black else Color.White
    fun bubbleLink(dark: Boolean): Color = if (this == Sky) Color(if (dark) 0xFF0A3F91 else 0xFF0B4AA8) else Color.White
    /** Behind white text: prominent buttons, badges, the send button. */
    fun fill(dark: Boolean): Color = if (this == Sky) Blue.fill(dark) else bubble(dark)
    /** Icons, links and plain buttons on the app's own backgrounds. */
    fun accent(dark: Boolean): Color = pick(accents, dark)

    companion object {
        var chosen: Theme by mutableStateOf(entries.firstOrNull { it.name == Place.settings.getString("theme", null) } ?: Blue)
            private set
        fun choose(theme: Theme) { chosen = theme; Place.set("theme", theme.name) }
    }
}

class Colors(val bubble: Color, val bubbleText: Color, val bubbleLink: Color, val fill: Color, val accent: Color,
             /** The bubble of what others wrote. */ val received: Color, /** Less important text. */ val quiet: Color)
val LocalColors = compositionLocalOf<Colors> { error("no colours") }

@Composable fun Look(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val theme = Theme.chosen
    val (accent, fill) = theme.accent(dark) to theme.fill(dark)
    // Plain and calm: white or black, greys, and one colour.
    val scheme = if (dark) darkColorScheme(
        primary = accent, onPrimary = Color(0xFF001B3D), primaryContainer = fill, onPrimaryContainer = Color.White, secondary = accent, tertiary = accent,
        secondaryContainer = Color(0xFF2C2C2E), onSecondaryContainer = Color.White,
        background = Color.Black, surface = Color.Black, onBackground = Color.White, onSurface = Color.White, onSurfaceVariant = Color(0xFFA1A1A8),
        surfaceContainerLowest = Color.Black, surfaceContainerLow = Color(0xFF1C1C1E), surfaceContainer = Color(0xFF1C1C1E), surfaceContainerHigh = Color(0xFF242426), surfaceContainerHighest = Color(0xFF2C2C2E),
        surfaceVariant = Color(0xFF2C2C2E), outline = Color(0xFF8A8A90), outlineVariant = Color(0xFF38383A), error = Color(0xFFFF6961))
    else lightColorScheme(
        primary = accent, onPrimary = Color.White, primaryContainer = fill, onPrimaryContainer = Color.White, secondary = accent, tertiary = accent,
        secondaryContainer = Color(0xFFE9E9EB), onSecondaryContainer = Color.Black,
        background = Color.White, surface = Color.White, onBackground = Color.Black, onSurface = Color.Black, onSurfaceVariant = Color(0xFF636366),
        surfaceContainerLowest = Color.White, surfaceContainerLow = Color(0xFFF2F2F7), surfaceContainer = Color(0xFFF2F2F7), surfaceContainerHigh = Color(0xFFF2F2F7), surfaceContainerHighest = Color(0xFFE9E9EB),
        surfaceVariant = Color(0xFFE9E9EB), outline = Color(0xFF767680), outlineVariant = Color(0xFFD9D9DE), error = Color(0xFFC4201A))
    val colors = Colors(theme.bubble(dark), theme.bubbleText, theme.bubbleLink(dark), fill, accent, scheme.surfaceVariant, scheme.onSurfaceVariant)
    MaterialTheme(scheme) { CompositionLocalProvider(LocalColors provides colors) { Surface(Modifier.fillMaxSize(), content = content) } }
}

@Composable fun Waiting(text: String? = null) = Column(Modifier.fillMaxSize(), androidx.compose.foundation.layout.Arrangement.Center, Alignment.CenterHorizontally) {
    CircularProgressIndicator()
    if (text != null) Text(text, Modifier.padding(16.dp), color = LocalColors.current.quiet)
}

/** A person's first letter, or a symbol for a group. Screen readers have the name beside it. */
@Composable fun Avatar(name: String? = null, isGroup: Boolean = false, size: Dp = 46.dp) =
    Box(Modifier.size(size).background(Color(0xFF85858B), CircleShape).clearAndSetSemantics {}, Alignment.Center) {
        if (isGroup) Icon(Icons.Default.Group, null, Modifier.size(size / 2), Color.White)
        // Not larger with the text size, which would not fit.
        else Text(name?.let { it.substring(0, it.offsetByCodePoints(0, minOf(1, it.codePointCount(0, it.length)))) } ?: "", color = Color.White,
            fontSize = with(androidx.compose.ui.platform.LocalDensity.current) { (size * 0.42f).toSp() },
            lineHeight = with(androidx.compose.ui.platform.LocalDensity.current) { (size * 0.5f).toSp() })
    }

/** A full screen with a title and a way back. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun Page(title: String, onBack: (() -> Unit)?, actions: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {}, bottom: @Composable () -> Unit = {}, content: @Composable (PaddingValues) -> Unit) =
    Scaffold(Modifier.imePadding(), topBar = {
        TopAppBar({ 
            // Smaller rather than cut off, where the text size is large.
            Text(title, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, autoSize = androidx.compose.foundation.text.TextAutoSize.StepBased(12.sp, 22.sp))
         }, actions = actions,
            navigationIcon = { if (onBack != null) IconButton(onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "戻る") } })
    }, bottomBar = bottom, content = content)

/** A page of text, fields and buttons, readable also on a tablet. */
@Composable fun FormPage(title: String, onBack: (() -> Unit)?, actions: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {}, content: @Composable ColumnScope.() -> Unit) =
    Page(title, onBack, actions) { inside ->
        Box(Modifier.fillMaxSize().padding(inside), Alignment.TopCenter) {
            Column(Modifier.widthIn(max = 560.dp).fillMaxWidth().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 12.dp),
                androidx.compose.foundation.layout.Arrangement.spacedBy(14.dp), content = content)
        }
    }

/** The one thing to do on a page. */
@Composable fun MainButton(text: String, enabled: Boolean = true, busy: Boolean = false, modifier: Modifier = Modifier.fillMaxWidth(), onClick: () -> Unit) =
    Button(onClick, modifier.heightIn(min = 50.dp), enabled && !busy, colors = ButtonDefaults.buttonColors(LocalColors.current.fill, Color.White)) {
        if (busy) CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp) else Text(text)
    }

@Composable fun ErrorDialog(text: String?, title: String = "うまくいきませんでした", onClose: () -> Unit) {
    if (text != null) AlertDialog(onClose, confirmButton = { TextButton(onClose) { Text("OK") } }, title = { Text(title) }, text = { Text(text, Modifier.verticalScroll(rememberScrollState())) })
}

/** Asks before something that cannot simply be taken back. */
@Composable fun Confirm(title: String, text: String?, yes: String, isDangerous: Boolean = false, no: String = "キャンセル", onNo: () -> Unit, onYes: () -> Unit) =
    AlertDialog(onNo, title = { Text(title) }, text = text?.let { { Text(it, Modifier.verticalScroll(rememberScrollState())) } },
        confirmButton = { TextButton({ onNo(); onYes() }) { Text(yes, color = if (isDangerous) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.primary) } },
        dismissButton = { TextButton(onNo) { Text(no) } })

/** Something that takes a moment, one at a time, with its trouble shown where it was started. */
class Work(private val scope: CoroutineScope) {
    var busy by mutableStateOf(false)
        private set
    var error: String? by mutableStateOf(null)
    fun run(work: suspend () -> Unit) {
        if (busy) return
        busy = true
        error = null
        scope.launch {
            try { work() } catch (_: CancellationException) {} catch (e: Exception) { error = e.message } finally { busy = false }
        }
    }
}
/** Ends when its page is closed. For what must go on, use the store. */
@Composable fun rememberWork(): Work = rememberCoroutineScope().let { remember(it) { Work(it) } }

/** For what must go on when its page closes, such as changes to keys, or leaving a group, which closes it. */
val lasting = CoroutineScope(SupervisorJob() + Dispatchers.Main + CoroutineExceptionHandler { _, e -> android.util.Log.e("App", "unexpected", e) })
@Composable fun rememberLasting(of: Any? = null): Work = remember(of) { Work(lasting) }

/** Whether the page is still open when something is done. */
@Composable fun rememberHere(): () -> Boolean {
    val here = remember { booleanArrayOf(true) }
    DisposableEffect(Unit) { here[0] = true; onDispose { here[0] = false } }
    return { here[0] }
}

/** Keeps code numbers and recovery codes out of screenshots and the list of recent apps. */
@Composable fun Secret() {
    val window = (androidx.compose.ui.platform.LocalContext.current as? android.app.Activity)?.window
    DisposableEffect(window) {
        if (secrets++ == 0) window?.addFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE)
        onDispose { if (--secrets == 0) window?.clearFlags(android.view.WindowManager.LayoutParams.FLAG_SECURE) }
    }
}
/** One page may come while another one goes. */
private var secrets = 0
