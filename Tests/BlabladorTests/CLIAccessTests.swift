import XCTest
@testable import BlabladorCore

final class CLIAccessTests: XCTestCase {
    func testTheGateNeedsBothAnOwnCallerAndTheUsersConsent() {
        // A process that is not signed by the developer is refused even if consent is on.
        XCTAssertEqual(CLIAccess.decide(command: "--chats", callerIsOurs: false, allowed: true), .refuseCaller)
        // The bundled bla is an own caller, but without consent it is still refused with a pointer to Settings.
        let denied = CLIAccess.decide(command: "--memory", callerIsOurs: true, allowed: false)
        guard case .refuseConsent(let message) = denied else { return XCTFail("expected a consent refusal") }
        XCTAssertTrue(message.contains("Settings"), message)
        XCTAssertTrue(message.contains("command-line access to chats and memory is off"), message)
        // Both together allow it.
        XCTAssertEqual(CLIAccess.decide(command: "--chats", callerIsOurs: true, allowed: true), .allow)
        XCTAssertEqual(CLIAccess.decide(command: "--memory", callerIsOurs: true, allowed: true), .allow)
    }
}
