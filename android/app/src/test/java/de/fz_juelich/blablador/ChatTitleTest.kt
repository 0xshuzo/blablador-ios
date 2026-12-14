package de.fz_juelich.blablador

import de.fz_juelich.blablador.data.BlabladorApi
import de.fz_juelich.blablador.data.Conversation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** A name the user chose for a chat: saved with it, and absent from chats saved before there were names. */
class ChatTitleTest {
    @Test fun chatsSavedBeforeNamesHaveNoChosenTitle() {
        val old = """{"id":"a","title":"First words","model":"m"}"""
        val chat = BlabladorApi.json.decodeFromString(Conversation.serializer(), old)
        assertEquals("First words", chat.title)
        assertFalse(chat.customTitle)
    }

    @Test fun aChosenTitleIsSavedWithTheChat() {
        val chat = Conversation(title = "Cluster notes", model = "m", customTitle = true)
        val text = BlabladorApi.json.encodeToString(Conversation.serializer(), chat)
        val back = BlabladorApi.json.decodeFromString(Conversation.serializer(), text)
        assertEquals("Cluster notes", back.title)
        assertTrue(back.customTitle)
    }
}
