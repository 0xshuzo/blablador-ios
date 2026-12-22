package de.fz_juelich.blablador

import de.fz_juelich.blablador.data.DecisionAnswer
import de.fz_juelich.blablador.data.DecisionQuestion
import de.fz_juelich.blablador.data.TypeCode
import de.fz_juelich.blablador.data.decisionSummary
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TypeCodeTest {
    private val questions = listOf(
        DecisionQuestion("energy", "score", "Recharge?", levels = listOf("Strongly Introverted (I)", "Introverted (I)", "Mildly Introverted (I)", "Mildly Extraverted (E)", "Extraverted (E)", "Strongly Extraverted (E)")),
        DecisionQuestion("mind", "score", "Facts?", levels = listOf("Strongly Sensing (S)", "Sensing (S)", "Mildly Sensing (S)", "Mildly Intuitive (N)", "Intuitive (N)", "Strongly Intuitive (N)")),
        DecisionQuestion("nature", "score", "Decide?", levels = listOf("Strongly Thinking (T)", "Thinking (T)", "Mildly Thinking (T)", "Mildly Feeling (F)", "Feeling (F)", "Strongly Feeling (F)")),
        DecisionQuestion("tactics", "score", "Plans?", levels = listOf("Strongly Judging (J)", "Judging (J)", "Mildly Judging (J)", "Mildly Prospecting (P)", "Prospecting (P)", "Strongly Prospecting (P)")),
        DecisionQuestion("identity", "choice", "Relaxed?", options = listOf(DecisionQuestion.Option("A", "Assertive (A): relaxed"), DecisionQuestion.Option("O", "Overthinking (O): tense"))),
        DecisionQuestion("warmth", "choice", "Warm?", options = listOf(DecisionQuestion.Option("C", "Cool (C): reserved"), DecisionQuestion.Option("H", "Heart (H): expressive"))),
    )

    private fun score(top: String) = DecisionAnswer("score", probabilities = mapOf(top to 0.9))
    private fun choice(key: String) = DecisionAnswer("choice", choice = key, confidence = 0.9, probabilities = mapOf(key to 0.9))

    private val answers = mapOf(
        "energy" to score("1"), "mind" to score("0"), "nature" to score("4"),
        "tactics" to score("2"), "identity" to choice("O"), "warmth" to choice("C"),
    )

    @Test fun readsTheCodeFromTheWinningLevelsAndOptions() {
        assertEquals("ISFJOC", TypeCode.read(questions, answers))
        assertEquals("ISFJ-O-C", TypeCode.formatted("ISFJOC"))
    }

    @Test fun noCodeWhenAQuestionIsMissingOrHasNoLetter() {
        assertNull(TypeCode.read(questions, mapOf("energy" to score("1"))))
        val plain = listOf(DecisionQuestion("spam", "noul", "Spam?"))
        assertNull(TypeCode.read(plain, mapOf("spam" to DecisionAnswer("noul", noul = 0.2))))
    }

    @Test fun theSummaryLeadsWithTheCodeWhenThereIsOne() {
        assertTrue(decisionSummary(questions, answers).startsWith("Type code: **ISFJ-O-C**\n\n"))
    }

    @Test fun theSummaryHasNoCodeForAnOrdinaryDecision() {
        val plain = listOf(DecisionQuestion("take_umbrella", "noul", "Take an umbrella?"))
        val summary = decisionSummary(plain, mapOf("take_umbrella" to DecisionAnswer("noul", noul = 0.8)))
        assertFalse(summary.contains("Type code"))
    }
}
