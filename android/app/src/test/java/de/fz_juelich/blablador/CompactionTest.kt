package de.fz_juelich.blablador

import de.fz_juelich.blablador.data.ChatMessage
import de.fz_juelich.blablador.data.ChatRole
import de.fz_juelich.blablador.data.Compaction
import de.fz_juelich.blablador.data.ReplyAnomaly
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CompactionTest {
    private fun tool(content: String) = buildJsonObject { put("role", "tool"); put("tool_call_id", "c"); put("content", content) }

    @Test fun onlyOlderLongToolResultsAreShortened() {
        val long = "x".repeat(10_000)
        val messages = listOf(buildJsonObject { put("role", "user"); put("content", long) }) +
            List(Compaction.KEEP_TOOL_RESULTS + 2) { tool(long) } + tool("short")
        val pruned = Compaction.pruned(messages)
        val contents = pruned.map { it["content"]!!.jsonPrimitive.content }
        assertEquals(long, contents[0]) // the user's own text is never shortened
        assertTrue(contents[1].endsWith(Compaction.PRUNED_NOTE))
        assertTrue(contents[2].endsWith(Compaction.PRUNED_NOTE))
        assertTrue(contents[1].length < 2_000)
        // The last KEEP_TOOL_RESULTS tool results stay whole.
        assertEquals(List(Compaction.KEEP_TOOL_RESULTS - 1) { long } + "short", contents.takeLast(Compaction.KEEP_TOOL_RESULTS))
    }

    @Test fun summaryAsksForStructure() {
        listOf("Goal:", "Requirements:", "All user messages:", "Decisions:", "Work state:", "Files and code sections:", "Next:", "Files and links:").forEach {
            assertTrue(it, it in Compaction.SUMMARY_PROMPT)
        }
        assertTrue("verbatim" in Compaction.SUMMARY_PROMPT)
    }

    @Test fun pinnedTaskStatementSurvivesCompaction() {
        val messages = listOf(ChatMessage(role = ChatRole.user, content = "Fix the parser, do not touch main.rs"),
            ChatMessage(role = ChatRole.assistant, content = "working"))
        val first = Compaction.withPinnedAnchors("Goal: fix parser", messages, null)
        assertTrue(first.startsWith("<pinned-user-instructions>"))
        assertTrue(first.contains("<instruction>\nFix the parser, do not touch main.rs\n</instruction>"))
        assertEquals(listOf("Fix the parser, do not touch main.rs"), Compaction.parsePinnedAnchors(first))
        val next = Compaction.withPinnedAnchors("Goal: still fixing", emptyList(), first)
        assertTrue(next.contains("do not touch main.rs"))
    }

    @Test fun toolResultKeepsHeadAndTail() {
        val text = "start\n" + "x".repeat(10_000) + "\nExit code 1: failed"
        val out = Compaction.toolResultHeadTail(text)
        assertTrue(out.startsWith("start\n"))
        assertTrue(out.endsWith("\nExit code 1: failed"))
        assertTrue("characters omitted" in out)
        assertEquals("short", Compaction.toolResultHeadTail("short"))
    }

    @Test fun replyAnomalySanitisesAndDetectsDegenerateReplies() {
        assertEquals("hello world", ReplyAnomaly.sanitize("hello</think> world"))
        assertEquals("<think>plan</think>answer", ReplyAnomaly.sanitize("<think>plan</think>answer"))
        assertEquals("a\nb", ReplyAnomaly.sanitize("a" + "\n".repeat(9) + "b"))
        val spam = "same line\n".repeat(20)
        assertTrue(ReplyAnomaly.detect(spam, "") != null)
        assertTrue(ReplyAnomaly.detect("Let me check the tests now.", "") != null)
        assertEquals(null, ReplyAnomaly.detect("The parser is in src/calls.rs and it works.", ""))
    }
}
