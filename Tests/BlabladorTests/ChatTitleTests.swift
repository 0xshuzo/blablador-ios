import XCTest
@testable import BlabladorCore

/// A name the user chose for a chat: saved with it, and absent from chats saved before there were names.
final class ChatTitleTests: XCTestCase {
    func testChatsSavedBeforeNamesHaveNoChosenTitle() throws {
        let old = #"{"id":"6F9619FF-8B86-D011-B42D-00C04FC964FF","title":"First words","model":"m","messages":[],"updatedAt":0}"#
        let chat = try JSONDecoder().decode(Conversation.self, from: Data(old.utf8))
        XCTAssertEqual(chat.title, "First words")
        XCTAssertNil(chat.customTitle)
    }

    func testAChosenTitleIsSavedWithTheChat() throws {
        var chat = Conversation(title: "Cluster notes", model: "m")
        chat.customTitle = true
        let back = try JSONDecoder().decode(Conversation.self, from: JSONEncoder().encode(chat))
        XCTAssertEqual(back.title, "Cluster notes")
        XCTAssertEqual(back.customTitle, true)
    }

    func testANewChatIsNotNamedByTheUser() {
        XCTAssertNil(Conversation(title: "x", model: "m").customTitle)
        XCTAssertEqual(Conversation(title: "x", model: "m", ephemeral: true).customTitle, nil)
    }
}
