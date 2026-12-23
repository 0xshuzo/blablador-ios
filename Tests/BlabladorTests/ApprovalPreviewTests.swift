import XCTest
@testable import BlabladorCore

final class ApprovalPreviewTests: XCTestCase {
    func testShortDetailIsShownWhole() {
        let preview = ChatStore.approvalPreview("echo hello")
        XCTAssertEqual(preview.text, "echo hello")
        XCTAssertEqual(preview.hidden, 0)
    }

    func testLongDetailSaysHowMuchIsHidden() {
        let detail = String(repeating: "a", count: 2_500)
        let preview = ChatStore.approvalPreview(detail)
        XCTAssertTrue(preview.text.hasPrefix(String(repeating: "a", count: 2_000)))
        XCTAssertTrue(preview.text.contains("500 more characters hidden"))
        XCTAssertEqual(preview.hidden, 500)
        XCTAssertGreaterThan(preview.text.count, 2_000, "the marker itself is visible")
    }
}
