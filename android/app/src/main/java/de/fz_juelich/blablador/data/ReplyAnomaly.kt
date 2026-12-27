package de.fz_juelich.blablador.data

/** Degenerate model replies: sanitising and the hints used to resample them. Mirrors the shared engine guard. */
object ReplyAnomaly {
    const val MAX_RETRIES = 2
    const val REPETITION_HINT = "The previous response repeats the same phrase over and over and adds no new information. " +
        "Regenerate: give one clear, non-repeating reply; if an action is needed, issue it through a standard tool call."
    const val PREMATURE_HINT = "The previous response announced an action you were about to take (e.g. let me check ...) " +
        "but then stopped without executing it. Regenerate: either issue that action through a standard tool call, or drop " +
        "the announcement and give a complete, finished reply."

    /** Strips orphan `</think>` tags, replacement characters/NUL and 7+ newline runs. Paired think tags stay. */
    fun sanitize(text: String): String {
        val out = StringBuilder(text.length)
        var depth = 0
        var pos = 0
        while (pos < text.length) {
            val open = text.indexOf("<think>", pos)
            val close = text.indexOf("</think>", pos)
            when {
                open < 0 && close < 0 -> { out.append(text, pos, text.length); break }
                open >= 0 && (close < 0 || open < close) -> {
                    out.append(text, pos, open).append("<think>")
                    depth++
                    pos = open + "<think>".length
                }
                close >= 0 -> {
                    out.append(text, pos, close)
                    if (depth > 0) { depth--; out.append("</think>") }
                    pos = close + "</think>".length
                }
            }
        }
        var clean = out.toString().replace("\uFFFD", "").replace("\u0000", "")
        val collapsed = StringBuilder(clean.length)
        var run = 0
        for (ch in clean) {
            if (ch == '\n') {
                run++
            } else {
                if (run >= 7) collapsed.append('\n') else repeat(run) { collapsed.append('\n') }
                run = 0
                collapsed.append(ch)
            }
        }
        if (run >= 7) collapsed.append('\n') else repeat(run) { collapsed.append('\n') }
        return collapsed.toString()
    }

    fun lineRepetition(text: String): Boolean {
        val lines = text.lines().map { it.trim() }.filter { it.isNotEmpty() }
        if (lines.isEmpty() || text.isEmpty()) return false
        val counts = lines.groupingBy { it }.eachCount()
        val maxCount = counts.values.maxOrNull() ?: 0
        val maxRatio = counts.filter { it.value >= 2 }.maxOfOrNull { it.key.length * it.value }?.toDouble()?.div(text.length) ?: 0.0
        return maxCount > 10 && maxRatio > 0.2
    }

    fun prematureStop(text: String): Boolean {
        // Only an action announcement at the start of a sentence counts: "Let me know ..." and normal short
        // answers must not be treated as premature stops.
        val lower = text.lowercase()
        val prefixes = listOf("let me ", "i'll ", "i will ", "i need to ", "i should ", "next, i'll ", "next, i will ", "next i ")
        val actions = setOf("check", "inspect", "read", "look", "run", "test", "build", "implement", "modify", "edit", "write", "create", "fix", "try", "verify", "investigate", "remove")
        val announced = lower.split(Regex("[\\n.!?]")).map { it.trim() }.any { sentence ->
            val body = if (sentence.startsWith("now ")) sentence.removePrefix("now ") else sentence
            val prefix = prefixes.firstOrNull { body.startsWith(it) } ?: return@any false
            val rest = body.removePrefix(prefix).trim()
            val verb = rest.split(" ").firstOrNull().orEmpty()
            verb in actions
        }
        if (!announced) return false
        val trimmed = text.trim()
        if (trimmed.endsWith(":") || trimmed.endsWith("...") || trimmed.endsWith("…")) return true
        val lastSentence = lower.split(Regex("[\\n.!?]")).map { it.trim() }.lastOrNull { it.isNotEmpty() } ?: ""
        val lastBody = if (lastSentence.startsWith("now ")) lastSentence.removePrefix("now ") else lastSentence
        val prefix = prefixes.firstOrNull { lastBody.startsWith(it) } ?: return false
        val rest = lastBody.removePrefix(prefix).trim()
        return (rest.split(" ").firstOrNull().orEmpty()) in actions
    }

    /** The hint to resample a degenerate reply, or null when it looks fine. */
    fun detect(answer: String, reasoning: String): String? = when {
        lineRepetition(answer) || lineRepetition(reasoning) -> REPETITION_HINT
        answer.isNotEmpty() && prematureStop(answer) -> PREMATURE_HINT
        else -> null
    }
}
