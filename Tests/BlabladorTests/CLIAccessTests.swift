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

    func testOnlyTheKeychainValueOneAllowsAccessAndLegacyFilesAreIgnored() {
        XCTAssertTrue(CLIAccess.allowed(value: "1"))
        XCTAssertFalse(CLIAccess.allowed(value: nil))
        XCTAssertFalse(CLIAccess.allowed(value: "0"))
        XCTAssertFalse(CLIAccess.allowed(value: "true"))
    }

    func testConsentPersistenceIsVerifiedAndRevocationCannotFailSilently() {
        var store: [String: String] = [:]
        let write: (Bool) -> OSStatus = { on in
            if on { store[CLIAccess.account] = "1" } else { store.removeValue(forKey: CLIAccess.account) }
            return errSecSuccess
        }
        let read: () -> (OSStatus, String?) = { store[CLIAccess.account].map { (errSecSuccess, $0) } ?? (errSecItemNotFound, nil) }
        XCTAssertTrue(CLIAccess.setAllowed(true, write: write, read: read))
        XCTAssertTrue(CLIAccess.allowed(value: store[CLIAccess.account]))
        XCTAssertTrue(CLIAccess.setAllowed(false, write: write, read: read))
        XCTAssertFalse(CLIAccess.allowed(value: store[CLIAccess.account]))
        // A write that fails is reported as failure, not success.
        XCTAssertFalse(CLIAccess.setAllowed(true, write: { _ in errSecAuthFailed }, read: { (errSecItemNotFound, nil) }))
        // A failed revocation followed by a read error is not treated as confirmed.
        XCTAssertFalse(CLIAccess.setAllowed(false, write: { _ in errSecAuthFailed }, read: { (errSecAuthFailed, nil) }))
        // A revocation the keychain still reports as allowed fails loudly.
        XCTAssertFalse(CLIAccess.setAllowed(false, write: { _ in errSecSuccess }, read: { (errSecSuccess, "1") }))
        // Only errSecItemNotFound (or a non-"1" value) confirms revocation.
        XCTAssertTrue(CLIAccess.setAllowed(false, write: { _ in errSecItemNotFound }, read: { (errSecItemNotFound, nil) }))
    }
}
