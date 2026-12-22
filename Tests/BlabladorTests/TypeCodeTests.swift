import XCTest
@testable import BlabladorCore

/// The 64-type code read from a decision's answers: one letter from each level or option label.
final class TypeCodeTests: XCTestCase {
    private let questions = [
        DecisionExample.Question(id: "energy", type: "score", instructions: "Recharge?",
                                 options: nil, levels: ["Strongly Introverted (I)", "Introverted (I)", "Mildly Introverted (I)", "Mildly Extraverted (E)", "Extraverted (E)", "Strongly Extraverted (E)"]),
        DecisionExample.Question(id: "mind", type: "score", instructions: "Facts?",
                                 options: nil, levels: ["Strongly Sensing (S)", "Sensing (S)", "Mildly Sensing (S)", "Mildly Intuitive (N)", "Intuitive (N)", "Strongly Intuitive (N)"]),
        DecisionExample.Question(id: "nature", type: "score", instructions: "Decide?",
                                 options: nil, levels: ["Strongly Thinking (T)", "Thinking (T)", "Mildly Thinking (T)", "Mildly Feeling (F)", "Feeling (F)", "Strongly Feeling (F)"]),
        DecisionExample.Question(id: "tactics", type: "score", instructions: "Plans?",
                                 options: nil, levels: ["Strongly Judging (J)", "Judging (J)", "Mildly Judging (J)", "Mildly Prospecting (P)", "Prospecting (P)", "Strongly Prospecting (P)"]),
        DecisionExample.Question(id: "identity", type: "choice", instructions: "Relaxed?",
                                 options: [.init(key: "A", text: "Assertive (A): relaxed"), .init(key: "O", text: "Overthinking (O): tense")], levels: nil),
        DecisionExample.Question(id: "warmth", type: "choice", instructions: "Warm?",
                                 options: [.init(key: "C", text: "Cool (C): reserved"), .init(key: "H", text: "Heart (H): expressive")], levels: nil),
    ]

    private func score(_ top: String) -> DecisionAnswer {
        DecisionAnswer(type: "score", noul: nil, choice: nil, score: nil, confidence: nil, probabilities: [top: 0.9], legend: nil)
    }

    private func choice(_ key: String) -> DecisionAnswer {
        DecisionAnswer(type: "choice", noul: nil, choice: key, score: nil, confidence: 0.9, probabilities: [key: 0.9], legend: nil)
    }

    func testReadsTheTypeCodeFromTheWinningLevelsAndOptions() {
        let answers = ["energy": score("1"), "mind": score("0"), "nature": score("4"),
                       "tactics": score("2"), "identity": choice("O"), "warmth": choice("C")]
        XCTAssertEqual(TypeCode.read(questions: questions, answers: answers), "ISFJOC")
        XCTAssertEqual(TypeCode.formatted("ISFJOC"), "ISFJ-O-C")
    }

    func testNoCodeWhenAQuestionIsMissingOrHasNoLetter() {
        let partial = ["energy": score("1")]
        XCTAssertNil(TypeCode.read(questions: questions, answers: partial))
        let plain = [DecisionExample.Question(id: "spam", type: "noul", instructions: "Spam?", options: nil, levels: nil)]
        let answer = DecisionAnswer(type: "noul", noul: 0.2, choice: nil, score: nil, confidence: nil, probabilities: nil, legend: nil)
        XCTAssertNil(TypeCode.read(questions: plain, answers: ["spam": answer]))
    }

    func testTheSummaryLeadsWithTheCodeWhenThereIsOne() {
        let answers = ["energy": score("1"), "mind": score("0"), "nature": score("4"),
                       "tactics": score("2"), "identity": choice("O"), "warmth": choice("C")]
        let summary = DecisionAnswer.summary(questions: questions, answers: answers)
        XCTAssertTrue(summary.hasPrefix("Type code: **ISFJ-O-C**\n\n"), summary)
    }

    func testTheSummaryHasNoCodeForAnOrdinaryDecision() {
        let questions = [DecisionExample.Question(id: "take_umbrella", type: "noul", instructions: "Take an umbrella?", options: nil, levels: nil)]
        let answer = DecisionAnswer(type: "noul", noul: 0.8, choice: nil, score: nil, confidence: nil, probabilities: nil, legend: nil)
        let summary = DecisionAnswer.summary(questions: questions, answers: ["take_umbrella": answer])
        XCTAssertFalse(summary.contains("Type code"), summary)
    }

    /// The generated examples carry the MBTI-64 preset, and its levels and options hold the letters the code reads.
    func testTheGeneratedExamplesIncludeThePersonalityPreset() {
        let preset = DecisionExample.all.first { $0.name.contains("MBTI-64") }
        let example = try! XCTUnwrap(preset)
        XCTAssertEqual(example.questions.count, 6)
        XCTAssertEqual(example.questions.first { $0.id == "energy" }?.levels?.map { TypeCode.letter(in: $0) ?? "?" }, ["I", "I", "I", "E", "E", "E"])
        XCTAssertEqual(example.questions.first { $0.id == "warmth" }?.options?.map(\.key), ["C", "H"])
    }
}
