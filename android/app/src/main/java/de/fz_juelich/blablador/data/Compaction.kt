package de.fz_juelich.blablador.data

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive

/** Keeping long chats and long tool runs within the model's window. */
object Compaction {
    /** Above this many characters (about 20,000 tokens) older messages are replaced by a summary. */
    const val THRESHOLD = 80_000

    /** Tool results of a turn kept whole; older ones longer than [PRUNED_LENGTH] keep only their start. */
    const val KEEP_TOOL_RESULTS = 4
    const val PRUNED_LENGTH = 1_500
    const val PRUNED_NOTE = "\n[Older tool output shortened. Call the tool again if you need all of it.]"

    /** Same headings on every platform, so a summary keeps what the next step needs. */
    const val SUMMARY_PROMPT = "Summarize this conversation so an assistant can continue it without the original messages. " +
        "Write it in the conversation's language under these headings:\n" +
        "Goal: what the user wants overall.\n" +
        "Requirements: constraints, preferences and details the user gave, quoted in their own words.\n" +
        "All user messages: every message the user wrote, verbatim and in order; leave out notes from the app.\n" +
        "Decisions: what was settled, and facts, names and numbers found.\n" +
        "Work state: what is done, results of tools, errors met.\n" +
        "Files and code sections: each path marked READ or MODIFIED, how it changed, and the key snippets.\n" +
        "Next: open questions and the single next step, quoting verbatim where the task was left off.\n" +
        "Files and links: names of documents, files, URLs and code mentioned.\n" +
        "At most 500 words for the other sections; the All user messages section is exempt and must stay verbatim. Reply with only the summary."

    /** The original task statement: the first user message, kept verbatim across compaction generations. */
    fun pinnedInstruction(messages: List<ChatMessage>): String? = messages
        .firstOrNull { it.role == ChatRole.user && !it.isError }
        ?.content?.trim()
        ?.takeIf { it.isNotEmpty() && it.length <= 8_000 }

    fun escapePinned(text: String): String = text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

    fun unescapePinned(text: String): String = text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")

    /** Pinned instructions carried by a previous summary. */
    fun parsePinnedAnchors(summary: String?): List<String> {
        if (summary == null) return emptyList()
        val open = summary.indexOf("<pinned-user-instructions>")
        if (open < 0) return emptyList()
        val after = summary.substring(open + "<pinned-user-instructions>".length)
        val close = after.indexOf("</pinned-user-instructions>")
        if (close < 0) return emptyList()
        val block = after.substring(0, close)
        return block.split("<instruction>").drop(1).mapNotNull { part ->
            val end = part.indexOf("</instruction>")
            if (end < 0) null else unescapePinned(part.substring(0, end).trim()).takeIf { it.isNotEmpty() && it.length <= 8_000 }
        }
    }

    fun pinnedBlock(anchors: List<String>): String {
        val valid = anchors.filter { it.isNotEmpty() && it.length <= 8_000 }
        if (valid.isEmpty()) return ""
        val body = valid.joinToString("\n") { "<instruction>\n${escapePinned(it)}\n</instruction>" }
        return "<pinned-user-instructions>\n[Pinned verbatim — the user's original instructions; quote exactly, never rephrase, never drop]\n$body\n</pinned-user-instructions>\n\n"
    }

    /** Prepends the pinned task statement (and any anchors from the previous summary) to a new summary. */
    fun withPinnedAnchors(summary: String, messages: List<ChatMessage>, previous: String?): String {
        val anchors = parsePinnedAnchors(previous).toMutableList()
        // An older summary written before anchors existed has none: fall back to the first user message.
        if (anchors.isEmpty()) {
            pinnedInstruction(messages)?.let { if (it !in anchors) anchors += it }
        }
        return pinnedBlock(anchors.take(4)) + summary
    }

    /** Keeps the start and end of a long tool result: the command/status line at the start, failures and exit lines at the end. */
    fun toolResultHeadTail(text: String, head: Int = 2_000, tail: Int = 500): String {
        if (text.length <= head + tail) return text
        val omitted = text.length - head - tail
        return text.take(head) + "\n\n[... $omitted characters omitted ...]\n\n" + text.takeLast(tail)
    }

    /** [messages] with tool results older than the last [KEEP_TOOL_RESULTS] shortened. */
    fun pruned(messages: List<JsonObject>): List<JsonObject> {
        val toolIndices = messages.indices.filter { jsonString(messages[it]["role"]) == "tool" }
        val old = toolIndices.dropLast(KEEP_TOOL_RESULTS).toSet()
        return messages.mapIndexed { index, message ->
            val content = jsonString(message["content"])
            if (index in old && content != null) {
                val shortened = toolResultHeadTail(content, PRUNED_LENGTH, 400)
                val replacement = shortened + PRUNED_NOTE
                if (shortened != content && replacement.length < content.length) {
                    return@mapIndexed JsonObject(message + ("content" to JsonPrimitive(replacement)))
                }
            }
            message
        }
    }
}
