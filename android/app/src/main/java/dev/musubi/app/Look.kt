package dev.musubi.app

import androidx.activity.compose.LocalActivity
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
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.material3.TopAppBarColors
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.material3.Typography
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
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/** [theme] with what a page or a chat changes about it. */
data class Colors(val theme: Theme, val dark: Boolean, val bubble: Color, val bubbleText: Color, val bubbleLink: Color, val fill: Color, val accent: Color,
                  /** The bubble of what others wrote. */ val received: Color, /** Less important text. */ val quiet: Color,
                  /** The bar above a page, and what is written there. */ val bar: Color, val barInk: Color,
                  /** Behind a whole page, where that is not one colour. */ val sky: Brush? = null, /** Words right on [sky], not in a bubble. */ val over: Color? = null)
val LocalColors = compositionLocalOf<Colors> { error("no colours") }

@Composable fun Look(content: @Composable () -> Unit) {
    val dark = isSystemInDarkTheme()
    val theme = Theme.chosen
    val (accent, fill) = theme.accent(dark) to theme.fill(dark)
    val ground = theme.ground(dark)
    val scheme = if (dark) darkColorScheme(
        primary = accent, onPrimary = Color(0xFF1B1B1F), primaryContainer = fill, onPrimaryContainer = Color.White, secondary = accent, tertiary = accent,
        secondaryContainer = ground.received, onSecondaryContainer = ground.ink,
        background = ground.page, surface = ground.page, onBackground = ground.ink, onSurface = ground.ink, onSurfaceVariant = ground.quiet,
        surfaceContainerLowest = ground.page, surfaceContainerLow = ground.raised, surfaceContainer = ground.raised, surfaceContainerHigh = ground.raised, surfaceContainerHighest = ground.received,
        surfaceVariant = ground.received, outline = ground.quiet, outlineVariant = ground.line, error = Color(0xFFFF6961))
    else lightColorScheme(
        primary = accent, onPrimary = Color.White, primaryContainer = fill, onPrimaryContainer = Color.White, secondary = accent, tertiary = accent,
        secondaryContainer = if (theme == Theme.Sunny) Color(0xFFFFDFA3) else ground.received, onSecondaryContainer = ground.ink,
        background = ground.page, surface = ground.page, onBackground = ground.ink, onSurface = ground.ink, onSurfaceVariant = ground.quiet,
        surfaceContainerLowest = ground.page, surfaceContainerLow = ground.raised, surfaceContainer = ground.raised, surfaceContainerHigh = ground.raised, surfaceContainerHighest = ground.received,
        surfaceVariant = ground.received, outline = ground.quiet, outlineVariant = ground.line, error = Color(0xFFC4201A))
    val bar = if (theme == Theme.Sunny) Color(if (dark) 0xFF3A2916 else 0xFFFFC05C) else ground.page
    val colors = Colors(theme, dark, theme.bubble(dark), theme.bubbleText(dark), theme.bubbleLink(dark), fill, accent, ground.received, ground.quiet, bar, ground.ink)
    MaterialTheme(scheme, typography = if (theme == Theme.Sunny) roundedLetters else plainLetters) { CompositionLocalProvider(LocalColors provides colors) { Surface(Modifier.fillMaxSize(), content = content) } }
}

private val plainLetters = Typography()
private val roundedLetters = FontFamily(Font(R.font.rounded_medium, FontWeight.Normal), Font(R.font.rounded_medium, FontWeight.Medium), Font(R.font.rounded_bold, FontWeight.Bold)).let { family ->
    with(plainLetters) {
        Typography(displayLarge.copy(fontFamily = family), displayMedium.copy(fontFamily = family), displaySmall.copy(fontFamily = family),
            headlineLarge.copy(fontFamily = family), headlineMedium.copy(fontFamily = family), headlineSmall.copy(fontFamily = family),
            titleLarge.copy(fontFamily = family, fontWeight = FontWeight.Bold), titleMedium.copy(fontFamily = family, fontWeight = FontWeight.Bold), titleSmall.copy(fontFamily = family, fontWeight = FontWeight.Bold),
            bodyLarge.copy(fontFamily = family), bodyMedium.copy(fontFamily = family), bodySmall.copy(fontFamily = family),
            labelLarge.copy(fontFamily = family), labelMedium.copy(fontFamily = family), labelSmall.copy(fontFamily = family))
    }
}

/** The bar above a page, in the colours of the theme. The clock and the other signs of the system above it stay readable. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun barColors(): TopAppBarColors {
    val colors = LocalColors.current
    val window = (LocalActivity.current)?.window
    val isLight = colors.bar.luminance() > 0.35f
    DisposableEffect(window, isLight, colors.dark) {
        val signs = window?.let { WindowCompat.getInsetsController(it, it.decorView) }
        signs?.isAppearanceLightStatusBars = isLight
        onDispose { signs?.isAppearanceLightStatusBars = !colors.dark }
    }
    val behind = if (colors.sky == null) colors.bar else Color.Transparent
    return TopAppBarDefaults.topAppBarColors(behind, behind, colors.barInk, colors.barInk, colors.barInk)
}

@Composable fun Waiting(text: String? = null) = Column(Modifier.fillMaxSize(), androidx.compose.foundation.layout.Arrangement.Center, Alignment.CenterHorizontally) {
    CircularProgressIndicator()
    if (text != null) Text(text, Modifier.padding(16.dp), color = LocalColors.current.quiet)
}

/** A person's first letter on their own colour, or a symbol for a group. [id]: whose colour. Screen readers have the name beside it. */
@Composable fun Avatar(name: String? = null, isGroup: Boolean = false, size: Dp = 46.dp, id: String? = null, color: Color = Tone.of(id ?: name ?: "").strong) =
    Box(Modifier.size(size).background(color, if (LocalColors.current.theme == Theme.People) RoundedCornerShape(size * 0.3f) else CircleShape).clearAndSetSemantics {}, Alignment.Center) {
        if (isGroup) Icon(Icons.Default.Group, null, Modifier.size(size / 2), Color.White)
        // Not larger with the text size, which would not fit.
        else Text(name?.let { it.substring(0, it.offsetByCodePoints(0, minOf(1, it.codePointCount(0, it.length)))) } ?: "", color = Color.White, fontWeight = FontWeight.Bold,
            fontSize = with(androidx.compose.ui.platform.LocalDensity.current) { (size * 0.42f).toSp() },
            lineHeight = with(androidx.compose.ui.platform.LocalDensity.current) { (size * 0.5f).toSp() })
    }

/** A full screen with a title and a way back. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable fun Page(title: String, onBack: (() -> Unit)?, actions: @Composable androidx.compose.foundation.layout.RowScope.() -> Unit = {}, bottom: @Composable () -> Unit = {}, content: @Composable (PaddingValues) -> Unit) =
    Scaffold((LocalColors.current.sky?.let { Modifier.background(it) } ?: Modifier).imePadding(), containerColor = if (LocalColors.current.sky == null) MaterialTheme.colorScheme.background else Color.Transparent, topBar = {
        TopAppBar({ 
            // Smaller rather than cut off, where the text size is large.
            Text(title, maxLines = 1, overflow = androidx.compose.ui.text.style.TextOverflow.Ellipsis, autoSize = androidx.compose.foundation.text.TextAutoSize.StepBased(12.sp, 22.sp))
         }, actions = actions, colors = barColors(),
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
