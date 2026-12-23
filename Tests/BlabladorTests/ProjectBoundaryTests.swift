import XCTest
@testable import BlabladorCore

final class ProjectBoundaryTests: XCTestCase {
    func testInstructionSymlinkOutsideTheWorkspaceIsNotRead() throws {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("bla-boundary-\(UUID().uuidString)")
        let outside = FileManager.default.temporaryDirectory.appendingPathComponent("bla-outside-\(UUID().uuidString).md")
        defer {
            try? FileManager.default.removeItem(at: root)
            try? FileManager.default.removeItem(at: outside)
        }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try "OUTSIDE SECRET".write(to: outside, atomically: true, encoding: .utf8)
        try FileManager.default.createSymbolicLink(at: root.appendingPathComponent("AGENTS.md"), withDestinationURL: outside)
        let overview = ProjectOverview.make(for: root)
        XCTAssertFalse(overview.contains("OUTSIDE SECRET"))
    }

    func testDotGitIsRefusedRegardlessOfCase() throws {
        let root = URL(fileURLWithPath: "/tmp/root-\(UUID().uuidString)")
        let hook = root.appendingPathComponent(".GIT/hooks/pre-commit")
        XCTAssertThrowsError(try AgentTools.writable(hook, in: root))
    }
}
