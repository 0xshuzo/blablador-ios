import XCTest
@testable import BlabladorCore

final class VectorValidationTests: XCTestCase {
    override func tearDown() { MockServer.stop() }

    func testEmbeddingResponseMustMatchTheRequest() async {
        MockServer.start { _, _ in
            let body: [String: Any] = ["data": [["index": 0, "embedding": [1.0, 2.0]]]]
            return .init(body: try! JSONSerialization.data(withJSONObject: body))
        }
        let api = BlabladorAPI(apiKey: "test")
        do {
            _ = try await api.embeddings(["one", "two"])
            XCTFail("one vector for two texts must be refused")
        } catch {
            XCTAssertTrue(error.localizedDescription.contains("1 vectors for 2 passages"), error.localizedDescription)
        }
    }

    func testRerankIgnoresOutOfRangeIndices() async {
        MockServer.start { _, _ in
            let body: [String: Any] = ["results": [
                ["index": 99, "relevance_score": 9.0],
                ["index": 1, "relevance_score": 0.5],
                ["index": 1, "relevance_score": 0.4],
                ["index": 0, "relevance_score": 0.9],
            ]]
            return .init(body: try! JSONSerialization.data(withJSONObject: body))
        }
        let api = BlabladorAPI(apiKey: "test")
        let order = try? await api.rerank(query: "q", documents: ["a", "b"])
        XCTAssertEqual(order, [0, 1])
    }
}
