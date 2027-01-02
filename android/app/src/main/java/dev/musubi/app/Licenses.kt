package dev.musubi.app

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.wrapContentHeight
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** Parts of this app that others made, and the terms that came with them. Written by licenses/collect.py. */
@Serializable data class License(val names: List<String>, val text: String) {
    val title get() = names.take(3).joinToString("、") + if (names.size > 3) " ほか${names.size - 3}件" else ""

    companion object {
        fun all(context: Context): List<License> = Json.decodeFromString(context.assets.open("licenses.json").bufferedReader().use { it.readText() })
    }
}

@Composable fun LicensesPage(onBack: () -> Unit) {
    val context = LocalContext.current
    val all by produceState(emptyList<License>()) { value = withContext(Dispatchers.IO) { License.all(context) } }
    var shown: License? by remember { mutableStateOf(null) }
    // Here, so that coming back finds the same place.
    val place = rememberLazyListState()
    BackHandler { if (shown == null) onBack() else shown = null }
    shown?.let { license ->
        return FormPage("ライセンス", { shown = null }) {
            Text(license.names.joinToString("、"), style = MaterialTheme.typography.titleSmall)
            SelectionContainer { Text(license.text, style = MaterialTheme.typography.bodySmall) }
        }
    }
    Page("ライセンス", onBack) { inside ->
        LazyColumn(Modifier.fillMaxSize().padding(inside), place) {
            item { Text("このアプリは、次のソフトウェアを使っています。", Modifier.padding(horizontal = 20.dp, vertical = 12.dp), LocalColors.current.quiet) }
            items(all) { license ->
                Text(license.title, Modifier.fillMaxWidth().clickable(role = Role.Button) { shown = license }.heightIn(min = 48.dp).padding(horizontal = 20.dp, vertical = 8.dp).wrapContentHeight(Alignment.CenterVertically))
                HorizontalDivider(Modifier.padding(start = 20.dp))
            }
        }
    }
}
