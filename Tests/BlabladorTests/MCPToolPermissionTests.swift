import XCTest
@testable import BlabladorCore

@MainActor
final class MCPToolPermissionTests: XCTestCase {
    func testOneToolsAllowDoesNotAllowTheWholeServer() {
        let permissions = ToolPermissions.shared
        let id = "mcp:00000000-0000-0000-0000-000000000000"
        let tool = id + ":read"
        permissions.resetAll()
        defer { permissions.resetAll() }
        permissions.set(tool, .allow)
        XCTAssertEqual(permissions.rule(tool), .allow)
        XCTAssertEqual(permissions.rule(id + ":write"), .ask, "another tool on the server still asks")
    }
}
