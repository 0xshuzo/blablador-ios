import SwiftUI
#if os(macOS)
import Security
#endif

/// Starts the app, or on the Mac the `bla` command when the binary is run with `--cli`.
@main
enum Launcher {
    static func main() {
#if os(macOS)
        let arguments = CommandLine.arguments.dropFirst()
        if arguments.first == "--cli" {
            // The stored API key and custom instructions belong to the app. Only the app's own team-signed programs may
            // ask it to open them; a shell runs the installed `bla` script, which passes the key in the environment.
            let hasKey = ProcessInfo.processInfo.environment["BLABLADOR_API_KEY"] != nil
            if !CommandCaller.isOurs(), !hasKey {
                FileHandle.standardError.write(Data("Blablador --cli: set BLABLADOR_API_KEY or run the installed bla command.\n".utf8))
                exit(77)
            }
            Task { @MainActor in await BlaCommand.run(Array(arguments.dropFirst())) }
            dispatchMain()
        }
        // Decrypted chats and memories go only to Blablador's own programs (the bla it ships) AND only when the user
        // has allowed command-line access in Settings: the app opens its key without asking, so both the caller and
        // the user's consent are checked here.
        if let command = arguments.first, command == "--chats" || command == "--memory" {
            switch CLIAccess.decide(command: command, callerIsOurs: CommandCaller.isOurs(), allowed: CLIAccess.chatsAndMemoryAllowed) {
            case .allow:
                break
            case .refuseCaller:
                FileHandle.standardError.write(Data("Blablador \(command): only programs signed by Blablador's developer may use this.\n".utf8))
                exit(77)
            case .refuseConsent(let message):
                FileHandle.standardError.write(Data((message + "\n").utf8))
                exit(77)
            }
        }
        if arguments.first == "--chats" {
            exit(ChatsCommand.run(Array(arguments.dropFirst())))
        }
        if arguments.first == "--memory" {
            let rest = Array(arguments.dropFirst())
            Task { @MainActor in exit(MemoryCommand.run(rest)) }
            dispatchMain()
        }
#endif
        BlabladorApp.main()
    }
}


struct BlabladorApp: App {
#if os(macOS)
    @NSApplicationDelegateAdaptor private var appDelegate: AppDelegate
#endif

    init() {
        Notifier.shared.install()
    }

    var body: some Scene {
        WindowGroup(id: "chat") {
            ChatWindow()
                .onOpenURL { SiriCommandCenter.shared.open($0) }
                // Links and opened files go to an open window instead of a new one.
                .handlesExternalEvents(preferring: ["*"], allowing: ["*"])
                .modifier(ShareInboxPickup())
        }
        .commands {
            TextSizeCommands()
#if os(macOS)
            AppCommands()
#endif
        }
    }
}

/// Takes items from the share extension whenever the app comes to the front.
private struct ShareInboxPickup: ViewModifier {
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content
            .onAppear { SiriCommandCenter.shared.takeInbox() }
            .onChange(of: phase) { _, phase in
                if phase == .active {
                    SiriCommandCenter.shared.takeInbox()
                    TaskScheduler.shared.check()
                } else if phase == .background {
                    // Leaving the app: no plain copies stay behind in the temp folder.
                    EncryptedStorage.removeDecryptedCopies()
                }
            }
    }
}

/// View → Bigger Text (⌘+), Smaller Text (⌘−), Actual Size (⌘0).
private struct TextSizeCommands: Commands {
    @AppStorage(TextSize.key) private var step = 0

    var body: some Commands {
        CommandGroup(before: .toolbar) {
            Button("Bigger Text") { step = min(step + 1, TextSize.range.upperBound) }
                .keyboardShortcut("+", modifiers: .command)
                .disabled(step >= TextSize.range.upperBound)
            Button("Smaller Text") { step = max(step - 1, TextSize.range.lowerBound) }
                .keyboardShortcut("-", modifiers: .command)
                .disabled(step <= TextSize.range.lowerBound)
            Button("Actual Size") { step = 0 }
                .keyboardShortcut("0", modifiers: .command)
                .disabled(step == 0)
            Divider()
        }
    }
}

/// One window (or tab) with its own open conversation; the chat history is shared.
private struct ChatWindow: View {
    @StateObject private var store = ChatStore()
    @AppStorage(TextSize.key) private var textSizeStep = 0
    @Environment(\.scenePhase) private var phase

    var body: some View {
        ChatView()
            .environmentObject(store)
            .focusedSceneObject(store)
            // A greeting name the first lookup could not fetch (started offline, the token generator away, a key that
            // was not accepted yet) is tried again whenever the app comes back to the front.
            .onChange(of: phase) { _, phase in
                if phase == .active, store.userName.isEmpty { Task { await store.loadUserName() } }
            }
            // Scheduled tasks run in the first window's chat list (shared by all windows).
            .onAppear { if TaskScheduler.shared.store == nil { TaskScheduler.shared.start(with: store) } }
            // Molecular jobs run for hours: pick up anything still unfinished, and keep its chat up to date.
            .onAppear {
                MolecularStore.shared.chats = store
                if MolecularStore.shared.hasUnfinished { MolecularStore.shared.start() }
            }
#if os(macOS)
            .environment(\.textScale, pow(1.1, CGFloat(textSizeStep)))
            .scaledFont(.body)
#else
            .dynamicTypeSize(TextSize.dynamicType(textSizeStep))
#endif
#if os(macOS)
            .frame(minWidth: 700, minHeight: 600)
#endif
    }
}

#if os(macOS)
private struct AppCommands: Commands {
    @FocusedObject private var store: ChatStore?
    @Environment(\.openWindow) private var openWindow

    var body: some Commands {
        CommandGroup(after: .appInfo) {
            Button("Check for Updates…") { Task { await AppUpdater.shared.check(force: true) } }
        }
        CommandGroup(after: .help) {
            Link("Send Feedback…", destination: AppUpdater.feedbackURL)
        }
        CommandGroup(replacing: .appSettings) {
            Button("Settings…") { store?.settingsRequested = true }
                .keyboardShortcut(",", modifiers: .command)
                .disabled(store == nil)
        }
        CommandGroup(replacing: .newItem) {
            Button("New Window") {
                // Opened windows join the current one as tabs unless tabbing is briefly off.
                NSWindow.allowsAutomaticWindowTabbing = false
                openWindow(id: "chat")
                DispatchQueue.main.async { NSWindow.allowsAutomaticWindowTabbing = true }
            }
            .keyboardShortcut("n", modifiers: .command)
            Button("New Tab") { openWindow(id: "chat") }
                .keyboardShortcut("t", modifiers: .command)
        }
    }
}
#endif

#if os(macOS)
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var monitor: Any?

    /// ⌘C doesn't reach SwiftUI's selectable Text, although Edit → Copy does.
    /// Send the shortcut down the same responder chain as the menu item.
    func applicationDidFinishLaunching(_ notification: Notification) {
        // New windows join the current window as tabs.
        UserDefaults.standard.set("always", forKey: "AppleWindowTabbingMode")
        NSWindow.allowsAutomaticWindowTabbing = true
        // macOS 26 puts an icon not drawn on its rounded-square template in a grey square. In the Dock, show the
        // face on its own, as the desktop app does.
        if let icon = NSImage(named: "DockIcon") { NSApp.applicationIconImage = icon }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            let flags = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
            // ⌘V with an image (or image/PDF files) on the clipboard attaches it instead of pasting text.
            if flags == .command, event.charactersIgnoringModifiers == "v", PasteRequest.clipboardHasAttachment {
                let request = PasteRequest()
                NotificationCenter.default.post(name: .pasteAttachment, object: request)
                if request.handled { return nil }
            }
            guard flags == .command, event.charactersIgnoringModifiers == "c" else { return event }
            return NSApp.sendAction(#selector(NSText.copy(_:)), to: nil, from: nil) ? nil : event
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        EncryptedStorage.removeDecryptedCopies()
    }
}
#endif

