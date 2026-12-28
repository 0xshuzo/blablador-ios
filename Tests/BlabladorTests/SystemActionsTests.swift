import AVFoundation
import XCTest
@testable import BlabladorCore

@MainActor
final class SystemActionsTests: XCTestCase {
    func testAlarmTimes() {
        XCTAssertEqual(SystemActions.alarmTime("07:30").map { [$0.hour, $0.minute] }, [7, 30])
        XCTAssertEqual(SystemActions.alarmTime("7pm").map { [$0.hour, $0.minute] }, [19, 0])
        XCTAssertEqual(SystemActions.alarmTime("12:15 am").map { [$0.hour, $0.minute] }, [0, 15])
        XCTAssertEqual(SystemActions.alarmTime("6h45").map { [$0.hour, $0.minute] }, [6, 45])
        XCTAssertNil(SystemActions.alarmTime("25:00"))
        XCTAssertNil(SystemActions.alarmTime("tomorrow"))
        XCTAssertNotNil(SystemActions.alarmTime("2026-12-11T06:30")?.date)
    }

    func testTimerSecondsConversionIsChecked() {
        XCTAssertEqual(SystemActions.timerSeconds(600), 600)
        XCTAssertEqual(SystemActions.timerSeconds(600.0), 600)
        XCTAssertEqual(SystemActions.timerSeconds(" 600 "), 600)
        XCTAssertNil(SystemActions.timerSeconds(Double.nan))
        XCTAssertNil(SystemActions.timerSeconds(Double.infinity))
        XCTAssertNil(SystemActions.timerSeconds(1.5))
        XCTAssertNil(SystemActions.timerSeconds(Double(Int.max)))
        XCTAssertNil(SystemActions.timerSeconds("1.5"))
        XCTAssertNil(SystemActions.timerSeconds(nil))
    }

    func testAlarmRepeatIsValidated() {
        for value in ["none", "daily", "weekdays", "weekends"] {
            XCTAssertEqual(SystemActions.alarmRepeat(value), value)
        }
        XCTAssertEqual(SystemActions.alarmRepeat(nil), "none")
        XCTAssertNil(SystemActions.alarmRepeat("hourly"))
        XCTAssertNil(SystemActions.alarmRepeat(42))
    }

    func testToolsArePermissioned() {
        XCTAssertEqual(ToolPermissions.kind(of: "set_timer"), "timers")
        XCTAssertEqual(ToolPermissions.kind(of: "list_timers"), "timers")
        XCTAssertEqual(ToolPermissions.kind(of: "set_alarm"), "timersWrite")
        XCTAssertEqual(ToolPermissions.kind(of: "cancel_timer"), "timersWrite")
        XCTAssertEqual(ToolPermissions.kinds.first { $0.id == "timersWrite" }?.defaultRule, .ask)
        XCTAssertEqual(ToolPermissions.kind(of: "run_applescript"), "applescript")
        XCTAssertEqual(ToolPermissions.kind(of: "run_shortcut"), "shortcuts")
        XCTAssertEqual(ToolPermissions.kind(of: "list_shortcuts"), "shortcuts", "listing Shortcuts follows the same rule as running one")
    }

#if os(macOS)
    func testAppleScriptRuns() async throws {
        let result = try await SystemActions.run("run_applescript", ["script": "return 6 * 7"])
        XCTAssertEqual(result, "Result: 42")
        do {
            _ = try await SystemActions.run("run_applescript", ["script": "this is not applescript ("])
            XCTFail("a broken script should fail")
        } catch {
            XCTAssertFalse(error.localizedDescription.isEmpty)
        }
    }

    func testTimerToneIsTheRingtoneRepeated() throws {
        let target = FileManager.default.temporaryDirectory.appendingPathComponent("tone-\(UUID().uuidString).caf")
        defer { try? FileManager.default.removeItem(at: target) }
        XCTAssertTrue(SystemActions.makeTone("Radial-EncoreInfinitum", to: target))
        let file = try AVAudioFile(forReading: target)
        let seconds = Double(file.length) / file.fileFormat.sampleRate
        XCTAssertGreaterThan(seconds, 15)
        XCTAssertLessThan(seconds, 30)
    }

    func testShortcutsList() async throws {
        let result = try await SystemActions.run("list_shortcuts", [:])
        XCTAssertFalse(result.isEmpty)
    }
#endif
}
