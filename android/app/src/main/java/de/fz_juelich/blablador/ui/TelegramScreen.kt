package de.fz_juelich.blablador.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp

/** The Telegram bot the user's computer runs (`bla serve --telegram`); the phone only remembers its name and opens it. */
object TelegramBot {
    private const val PREFS = "telegram"
    const val COMPUTER_APP = "https://surak.github.io/blablador-ios/"

    /** "@my_bot", "t.me/my_bot" or "https://t.me/my_bot" → "my_bot"; empty when it isn't a bot username. */
    fun clean(input: String): String {
        val name = input.trim().substringAfterLast("t.me/").substringBefore('?').trim('/', ' ').removePrefix("@")
        return if (Regex("[A-Za-z][A-Za-z0-9_]{3,31}").matches(name)) name else ""
    }

    fun link(bot: String): String = "https://t.me/$bot"

    fun saved(context: Context): String =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getString("bot", "") ?: ""

    fun save(context: Context, bot: String) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit().putString("bot", bot).apply()
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun TelegramScreen(onClose: () -> Unit) {
    val context = LocalContext.current
    var text by remember { mutableStateOf(TelegramBot.saved(context).let { if (it.isEmpty()) "" else "@$it" }) }
    val bot = TelegramBot.clean(text)
    fun close() { TelegramBot.save(context, bot); onClose() }
    fun open(url: String) = runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url))) }
    BackHandler(onBack = ::close)
    Scaffold(topBar = {
        TopAppBar(title = { Text("Telegram") }, navigationIcon = { IconButton(onClick = ::close) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } })
    }) { padding ->
        Column(Modifier.fillMaxSize().padding(padding).verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp)) {
            Text("Blablador can answer you in Telegram, from your computer. A phone can't keep the bot running, so your Mac or PC does it and you chat from anywhere.")
            Section("Set it up") {
                listOf(
                    "On your computer: Settings → Telegram (or run bla telegram).",
                    "Scan the code with this phone.",
                    "Press Start.",
                ).forEachIndexed { i, step -> Text("${i + 1}. $step", Modifier.padding(vertical = 4.dp)) }
            }
            Section("Your bot", footer = "Its username, so you can open it from here.") {
                OutlinedTextField(text, { text = it }, Modifier.fillMaxWidth(), singleLine = true, placeholder = { Text("@my_blablador_bot") })
            }
            if (bot.isNotEmpty()) Button(onClick = { TelegramBot.save(context, bot); open(TelegramBot.link(bot)) }, Modifier.fillMaxWidth()) {
                Text("Open in Telegram")
            }
            OutlinedButton(onClick = { open(TelegramBot.COMPUTER_APP) }, Modifier.fillMaxWidth()) { Text("Get the computer app") }
        }
    }
}
