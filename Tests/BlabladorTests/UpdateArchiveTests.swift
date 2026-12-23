import XCTest
@testable import BlabladorCore

final class UpdateArchiveTests: XCTestCase {
    func testArchiveEntriesMayNotEscapeTheWorkFolder() {
        XCTAssertTrue(AppUpdater.safeArchiveEntries("Blablador.app/Contents/Info.plist\nBlablador.app/Contents/MacOS/Blablador\n"))
        XCTAssertFalse(AppUpdater.safeArchiveEntries("../evil\nBlablador.app/Contents/Info.plist\n"))
        XCTAssertFalse(AppUpdater.safeArchiveEntries("Blablador.app/../../evil\n"))
        XCTAssertFalse(AppUpdater.safeArchiveEntries("/etc/passwd\n"))
    }
}
