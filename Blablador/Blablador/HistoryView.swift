import SwiftUI

struct HistoryView: View {
    @EnvironmentObject private var store: ChatStore
    @State private var search = ""
    @State private var renaming: Conversation?
    var closable = false
    let onClose: () -> Void

    private var filtered: [Conversation] {
        // A disappearing chat stays out of the history while it lasts.
        let sorted = store.conversations.filter { !$0.isEphemeral }.sorted { $0.updatedAt > $1.updatedAt }
        guard !search.isEmpty else { return sorted }
        return sorted.filter { conversation in
            conversation.title.localizedCaseInsensitiveContains(search)
                || conversation.messages.contains { $0.content.localizedCaseInsensitiveContains(search) }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                TextField("Search chats", text: $search)
                    .textFieldStyle(.plain)
                    .scaledFont(.body)
                    .submitLabel(.search)
            }
            .padding(10)
            .background(Theme.surface, in: Capsule())
            .frame(maxWidth: .infinity)
            .overlay(alignment: .trailing) {
                if closable {
                    Button(action: onClose) {
                        Image(systemName: "chevron.left")
                            .scaledFont(.headline)
                            .frame(width: 40, height: 40)
                            .background(Theme.surface, in: Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Back to the chat")
                    .offset(x: 48)
                }
            }
            .padding(.trailing, closable ? 48 : 0)

            Button {
                store.newChat()
                onClose()
            } label: {
                Label("New chat", systemImage: "square.and.pencil")
                    .scaledFont(.body)
                    .padding(.vertical, 10)
                    .padding(.horizontal, 14)
                    .background(Theme.surface, in: Capsule())
            }
            .buttonStyle(.plain)

            // Beside New chat, where a chat is started — not in the top bar, where it crowded the model menu.
            // It stays lit while such a chat is open, since it is not in the list below to show it.
            Button {
                store.newDisappearingChat()
                onClose()
            } label: {
                Label("Disappearing chat", systemImage: store.isDisappearing ? "eye.slash.fill" : "eye.slash")
                    .scaledFont(.body)
                    .padding(.vertical, 10)
                    .padding(.horizontal, 14)
                    .background(store.isDisappearing ? AnyShapeStyle(Theme.gradient.opacity(0.25)) : AnyShapeStyle(Theme.surface),
                                in: Capsule())
            }
            .buttonStyle(.plain)
            .help("A chat that leaves no trace: nothing is saved, nothing is remembered")

            Text("Recent")
                .scaledFont(.subheadline, weight: .semibold)
                .foregroundStyle(.secondary)
                .padding(.top, 8)

            List {
                ForEach(filtered) { conversation in
                    Button {
                        store.select(conversation)
                        onClose()
                    } label: {
                        Text(conversation.title)
                            .scaledFont(.body)
                            .lineLimit(1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .listRowBackground(conversation.id == store.currentID ? Theme.surface : Color.clear)
                    .listRowInsets(EdgeInsets(top: 10, leading: 8, bottom: 10, trailing: 8))
                    .swipeActions {
                        Button(role: .destructive) { store.delete(conversation) } label: {
                            Label("Delete", systemImage: "trash")
                        }
                        Button { startRenaming(conversation) } label: {
                            Label("Rename", systemImage: "pencil")
                        }
                        .tint(.orange)
                    }
                    .contextMenu {
                        Button { startRenaming(conversation) } label: {
                            Label("Rename…", systemImage: "pencil")
                        }
                        Button(role: .destructive) { store.delete(conversation) } label: {
                            Label("Delete", systemImage: "trash")
                        }
                    }
                }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .overlay {
                if filtered.isEmpty {
                    Text(search.isEmpty ? "No chats yet" : "No results")
                        .scaledFont(.body)
                        .foregroundStyle(.secondary)
                }
            }
        }
        .padding()
        .sheet(item: $renaming) { chat in
            RenameChatSheet(chat: chat)
        }
    }

    private func startRenaming(_ conversation: Conversation) {
        renaming = conversation
    }
}

/// The window for naming a chat, from the history and from the pencil in the toolbar.
struct RenameChatSheet: View {
    let chat: Conversation
    @EnvironmentObject private var store: ChatStore
    @Environment(\.dismiss) private var dismiss
    @State private var name: String
    @FocusState private var focused: Bool
    private let limit = 120

    init(chat: Conversation) {
        self.chat = chat
        _name = State(initialValue: chat.title)
    }

    private var clean: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var tooLong: Bool { clean.count > limit }
    private var valid: Bool { !clean.isEmpty && !tooLong && !clean.contains(where: \.isNewline) && clean != chat.title }

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 12) {
                Image(systemName: "pencil.circle.fill")
                    .font(.system(size: 34))
                    .foregroundStyle(Theme.gradient)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Rename chat").scaledFont(.title3, weight: .semibold)
                    Text("A name you choose stays, and shows in the history and in bla.")
                        .scaledFont(.subheadline)
                        .foregroundStyle(.secondary)
                }
            }
            TextField("Chat name", text: $name)
                .textFieldStyle(.plain)
                .scaledFont(.body)
                .padding(12)
                .background(Theme.surface, in: RoundedRectangle(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(focused ? Color.accentColor : Color.clear, lineWidth: 1.5))
                .focused($focused)
                .onSubmit(save)
            HStack {
                Text("\(clean.count)/\(limit)")
                    .scaledFont(.caption)
                    .foregroundStyle(tooLong ? Color.red : Color.secondary)
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }
                    .keyboardShortcut(.cancelAction)
                Button("Save", action: save)
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(.borderedProminent)
                    .disabled(!valid)
            }
        }
        .padding(22)
        .frame(minWidth: 360)
        .onAppear { focused = true }
    }

    private func save() {
        guard valid else { return }
        store.rename(chat, to: clean)
        dismiss()
    }
}
