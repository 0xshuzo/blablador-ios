package de.fz_juelich.blablador

import de.fz_juelich.blablador.data.Updates
import de.fz_juelich.blablador.ui.TelegramBot
import org.junit.Assert.assertEquals
import org.junit.Test

class UpdateTaglineTest {
    @Test fun taglineDropsTheVersion() {
        assertEquals("Your potato now texts back!", Updates.tagline("3.22.0 — Your potato now texts back!", "3.22.0"))
        assertEquals("Hi there", Updates.tagline("v3.22.0: Hi there", "3.22.0"))
        assertEquals("Hi", Updates.tagline("3.22.0 – Hi", "3.22.0"))
        assertEquals("Hi", Updates.tagline("3.22.0 · Hi", "3.22.0"))
        assertEquals("Hi", Updates.tagline("3.22.0 - Hi", "3.22.0"))
        assertEquals("", Updates.tagline("3.21.10", "3.21.10"))
        assertEquals("", Updates.tagline("v3.21.10", "3.21.10"))
        assertEquals("", Updates.tagline(null, "3.21.10"))
        assertEquals("", Updates.tagline("", "3.21.10"))
    }

    @Test fun botNames() {
        assertEquals("my_bot", TelegramBot.clean("@my_bot"))
        assertEquals("my_bot", TelegramBot.clean("https://t.me/my_bot"))
        assertEquals("", TelegramBot.clean("hi there"))
    }
}
