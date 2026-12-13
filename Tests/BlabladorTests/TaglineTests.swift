import XCTest
@testable import BlabladorCore

final class TaglineTests: XCTestCase {
    func testTheReleaseTitleLosesItsVersion() {
        XCTAssertEqual(AppUpdater.tagline(fromName: "3.22.0 — Your potato now texts back!", version: "3.22.0"), "Your potato now texts back!")
        XCTAssertEqual(AppUpdater.tagline(fromName: "v3.22.0: Hi there", version: "3.22.0"), "Hi there")
        XCTAssertEqual(AppUpdater.tagline(fromName: "3.21.10", version: "3.21.10"), "")
        XCTAssertEqual(AppUpdater.tagline(fromName: "", version: "3.21.10"), "")
    }
}
