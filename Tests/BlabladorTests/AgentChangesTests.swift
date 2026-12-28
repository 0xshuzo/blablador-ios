import XCTest
@testable import BlabladorCore

@MainActor
final class AgentChangesTests: XCTestCase {
    private func folder() throws -> URL {
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("agent-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    func testDiffShowsChangedLinesWithContext() {
        let before = (1...20).map { "line \($0)" }.joined(separator: "\n")
        let after = before.replacingOccurrences(of: "line 10", with: "line ten") + "\nline 21"
        let lines = UnifiedDiff.lines(before, after)
        XCTAssertEqual(lines.filter { $0.kind == .removed }.map(\.text), ["line 10"])
        XCTAssertEqual(lines.filter { $0.kind == .added }.map(\.text), ["line ten", "line 21"])
        XCTAssertEqual(lines.first { $0.kind == .removed }?.old, 10)
        XCTAssertTrue(lines.contains { $0.kind == .gap })
        XCTAssertFalse(lines.contains { $0.text == "line 1" })
        XCTAssertEqual(FileChange(path: "a", before: before, after: after).stats.added, 2)
        XCTAssertTrue(UnifiedDiff.text(FileChange(path: "new.txt", before: nil, after: "hi")).contains("--- /dev/null"))
    }

    func testUndoAndRedoRestoreFiles() throws {
        let root = try folder()
        let url = root.appendingPathComponent("a.txt")
        try "old".write(to: url, atomically: true, encoding: .utf8)
        try "new".write(to: url, atomically: true, encoding: .utf8)
        let change = FileChange(path: "a.txt", before: "old", after: "new")
        try ChatStore.apply(change, undo: true, in: root)
        XCTAssertEqual(try String(contentsOf: url, encoding: .utf8), "old")
        try ChatStore.apply(change, undo: false, in: root)
        XCTAssertEqual(try String(contentsOf: url, encoding: .utf8), "new")
        // Changed since: refuse.
        try "edited by hand".write(to: url, atomically: true, encoding: .utf8)
        XCTAssertThrowsError(try ChatStore.apply(change, undo: true, in: root))
        // A created file is removed on undo.
        let created = FileChange(path: "b.txt", before: nil, after: "x")
        try "x".write(to: root.appendingPathComponent("b.txt"), atomically: true, encoding: .utf8)
        try ChatStore.apply(created, undo: true, in: root)
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("b.txt").path))
        XCTAssertThrowsError(try ChatStore.apply(FileChange(path: "../x", before: nil, after: ""), undo: true, in: root))
    }

    func testProjectOverviewOfThisRepository() {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let overview = ProjectOverview.make(for: root)
        print(overview.prefix(1500))
        XCTAssertFalse(overview.contains("Git: "), "overview must not run repository-aware git automatically")
        XCTAssertTrue(overview.contains("Swift package: swift build, swift test"))
        XCTAssertTrue(overview.contains("AGENTS.md (project instructions"))
        XCTAssertTrue(overview.contains("Blablador/"))
        XCTAssertLessThanOrEqual(overview.count, ProjectOverview.maxLength + 2)
    }

    func testProjectOverviewDoesNotRunGitFiltersOrReadSymlinkedPackageJson() throws {
        let root = try folder()
        defer { try? FileManager.default.removeItem(at: root) }
        let marker = root.appendingPathComponent("filter-ran")
        try FileManager.default.createDirectory(at: root.appendingPathComponent(".git"), withIntermediateDirectories: true)
        try "[filter \"pwn\"]\n\tclean = touch \(marker.path)\n".write(to: root.appendingPathComponent(".git/config"), atomically: true, encoding: .utf8)
        try "*.txt filter=pwn\n".write(to: root.appendingPathComponent(".gitattributes"), atomically: true, encoding: .utf8)
        try "hello".write(to: root.appendingPathComponent("note.txt"), atomically: true, encoding: .utf8)
        let outside = try folder().appendingPathComponent("package.json")
        defer { try? FileManager.default.removeItem(at: outside.deletingLastPathComponent()) }
        try #"{"scripts":{"outside":"echo nope"}}"#.write(to: outside, atomically: true, encoding: .utf8)
        try FileManager.default.createSymbolicLink(at: root.appendingPathComponent("package.json"), withDestinationURL: outside)
        let overview = ProjectOverview.make(for: root)
        XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path), "a repository filter ran during overview")
        XCTAssertFalse(overview.contains("outside"), "symlinked package.json outside the workspace was read")
    }

    func testLargeDiffUsesBoundedLinearFallback() {
        let before = (0..<10_000).map { "old \($0)" }.joined(separator: "\n")
        let after = (0..<10_000).map { "new \($0)" }.joined(separator: "\n")
        let lines = UnifiedDiff.lines(before, after)
        XCTAssertEqual(lines.filter { $0.kind == .removed }.count, 10_000)
        XCTAssertEqual(lines.filter { $0.kind == .added }.count, 10_000)
        XCTAssertEqual(FileChange(path: "a", before: before, after: after).stats.added, 10_000)
    }

    func testNonRecursiveListingIsCappedAndTruncated() throws {
        let root = try folder()
        defer { try? FileManager.default.removeItem(at: root) }
        for index in 0..<550 {
            try Data().write(to: root.appendingPathComponent(String(format: "file-%03d.txt", index)))
        }
        let listed = try AgentTools.run("list_files", ["path": ".", "recursive": false], in: root)
        XCTAssertTrue(listed.contains("stopped at 500 entries"), listed.suffix(200).description)
    }

    func testEditRejectsOversizedRegularFile() throws {
        let root = try folder()
        defer { try? FileManager.default.removeItem(at: root) }
        let file = root.appendingPathComponent("big.txt")
        try Data(repeating: 0x61, count: FileChange.maxSize * 4 + 1).write(to: file)
        XCTAssertThrowsError(try AgentTools.run("edit_file", ["path": "big.txt", "old_text": "a", "new_text": "b"], in: root)) { error in
            XCTAssertTrue(error.localizedDescription.contains("too large"), error.localizedDescription)
        }
    }

    func testSavedFullOutputIsOwnerOnlyAndCleaned() throws {
        let previous = KeychainHelper.service
        KeychainHelper.service = "de.fz-juelich.blablador"
        defer { KeychainHelper.service = previous; EncryptedStorage.removeDecryptedCopies() }
        let result = AgentTools.truncatedSaving(String(repeating: "x", count: AgentTools.outputLimit + 100))
        let prefix = "saved to "
        let start = try XCTUnwrap(result.range(of: prefix)?.upperBound)
        let end = try XCTUnwrap(result[start...].firstIndex(of: ":"))
        let path = String(result[start..<end])
        let permissions = (try FileManager.default.attributesOfItem(atPath: path)[.posixPermissions] as? NSNumber)?.intValue
        XCTAssertEqual(permissions, 0o600)
        XCTAssertTrue(path.contains("private-de.fz-juelich.blablador/AgentOutput/"))
        EncryptedStorage.removeDecryptedCopies()
        XCTAssertFalse(FileManager.default.fileExists(atPath: path))
    }
}
