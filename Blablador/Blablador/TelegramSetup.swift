import SwiftUI
#if canImport(CoreImage)
import CoreImage.CIFilterBuiltins
#endif

/// Blablador on Telegram. The bot is `bla serve --telegram`, kept running by launchd: on the Mac this drives the
/// bundled bla's `telegram --json` (detect, setup with Hermes's bot or a new BotFather token, pairing by QR code,
/// off, give-back). A phone can't keep a bot running, so iOS explains where to start it and opens the bot.
@MainActor
final class TelegramSetup: ObservableObject {
    static let shared = TelegramSetup()

    struct Detected: Equatable {
        var bot: String?
        var hermesBot: String?
        var running = false
        var takenFromHermes = false
    }

    @Published private(set) var detected = Detected()
    @Published private(set) var pairLink: URL?
    @Published private(set) var busy = false
    @Published private(set) var error: String?
    /// The bot's username, remembered on every device so "Open in Telegram" has somewhere to go.
    @AppStorage("telegramBot") var savedBot = ""

    var botLink: URL? {
        let name = detected.bot ?? (savedBot.isEmpty ? nil : savedBot)
        return name.flatMap { URL(string: "https://t.me/\($0.trimmingCharacters(in: CharacterSet(charactersIn: "@ ")))") }
    }

#if os(macOS)
    func refresh(apiKey: String) {
        Task {
            guard let line = await run(["telegram", "detect", "--json"], apiKey: apiKey).last,
                  let json = Self.object(line) else { return }
            detected = Detected(
                bot: json["bot"] as? String,
                hermesBot: json["hermes_bot"] as? String,
                running: json["running"] as? Bool ?? false,
                takenFromHermes: json["taken_from_hermes"] as? Bool ?? false
            )
            if let bot = detected.bot { savedBot = bot }
        }
    }

    /// `fromHermes` takes Hermes's bot; `token` is a new one from BotFather; neither reuses the saved bot.
    func connect(fromHermes: Bool = false, token: String? = nil, apiKey: String) {
        var arguments = ["telegram", "setup", "--json"]
        if fromHermes { arguments.append("--from-hermes") }
        perform(arguments, token: token, apiKey: apiKey)
    }

    func turnOff(apiKey: String) { perform(["telegram", "off", "--json"], apiKey: apiKey) }
    func giveBack(apiKey: String) { perform(["telegram", "give-back", "--json"], apiKey: apiKey) }

    private func perform(_ arguments: [String], token: String? = nil, apiKey: String) {
        guard !busy else { return }
        busy = true; error = nil; pairLink = nil
        Task {
            let lines = await run(arguments, token: token, apiKey: apiKey) { [weak self] line in
                guard let json = Self.object(line), json["event"] as? String == "pair",
                      let link = (json["link"] as? String).flatMap(URL.init(string:)) else { return }
                self?.pairLink = link
            }
            busy = false; pairLink = nil
            if let last = lines.last.flatMap(Self.object), last["event"] as? String == "error" {
                error = last["message"] as? String ?? "That didn't work."
            } else if lines.isEmpty {
                error = "This build's bla can't do Telegram; install bla from the releases."
            }
            refresh(apiKey: apiKey)
        }
    }

    private static func object(_ line: String) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(line.utf8))) as? [String: Any]
    }

    /// Runs the bundled bla and hands back its stdout lines; `onLine` sees each as it comes (the pairing link has
    /// to be shown while bla waits for Start).
    private func run(_ arguments: [String], token: String? = nil, apiKey: String,
                     onLine: (@MainActor (String) -> Void)? = nil) async -> [String] {
        guard let bla = SecurityAudit.executable else { return [] }
        return await withCheckedContinuation { continuation in
            let process = Process()
            process.executableURL = bla
            process.arguments = arguments
            process.currentDirectoryURL = FileManager.default.homeDirectoryForCurrentUser
            process.standardInput = FileHandle.nullDevice
            var environment = ProcessInfo.processInfo.environment
            if !apiKey.isEmpty { environment["BLABLADOR_API_KEY"] = apiKey }
            environment["BLABLADOR_ENDPOINT"] = BlabladorAPI.endpoint
            if let token { environment["BLA_TELEGRAM_NEW_TOKEN"] = token }
            process.environment = environment
            let out = Pipe()
            process.standardOutput = out
            process.standardError = FileHandle.nullDevice
            let collected = LineCollector()
            out.fileHandleForReading.readabilityHandler = { handle in
                let data = handle.availableData
                guard !data.isEmpty else { handle.readabilityHandler = nil; return }
                for line in collected.add(data) {
                    Task { @MainActor in onLine?(line) }
                }
            }
            process.terminationHandler = { _ in
                let rest = out.fileHandleForReading.readDataToEndOfFile()
                out.fileHandleForReading.readabilityHandler = nil
                _ = collected.add(rest + Data("\n".utf8))
                continuation.resume(returning: collected.lines)
            }
            do { try process.run() } catch { continuation.resume(returning: []) }
        }
    }
#endif

    /// A QR code of `link`, drawn sharp at any size.
    static func qrImage(_ link: URL) -> CGImage? {
#if canImport(CoreImage)
        let filter = CIFilter.qrCodeGenerator()
        filter.message = Data(link.absoluteString.utf8)
        filter.correctionLevel = "M"
        guard let output = filter.outputImage?.transformed(by: CGAffineTransform(scaleX: 8, y: 8)) else { return nil }
        return CIContext().createCGImage(output, from: output.extent)
#else
        return nil
#endif
    }
}

/// Stdout cut into lines, safe to feed from the pipe's thread.
private final class LineCollector: @unchecked Sendable {
    private let lock = NSLock()
    private var buffer = Data()
    private(set) var lines: [String] = []

    func add(_ data: Data) -> [String] {
        lock.lock(); defer { lock.unlock() }
        buffer.append(data)
        var fresh: [String] = []
        while let end = buffer.firstIndex(of: UInt8(ascii: "\n")) {
            let line = String(decoding: buffer[buffer.startIndex..<end], as: UTF8.self).trimmingCharacters(in: .whitespaces)
            buffer.removeSubrange(buffer.startIndex...end)
            if !line.isEmpty { fresh.append(line); lines.append(line) }
        }
        return fresh
    }
}

struct TelegramSection: View {
    @EnvironmentObject private var store: ChatStore
    @ObservedObject private var telegram = TelegramSetup.shared
    @Environment(\.openURL) private var openURL
    @State private var token = ""
    @State private var makingBot = false

    var body: some View {
        Section {
#if os(macOS)
            macContent
#else
            phoneContent
#endif
            if let link = telegram.botLink {
                Button("Open in Telegram") { openURL(link) }
            }
        } header: {
            Text("Telegram")
        } footer: {
#if os(macOS)
            Text("Chat with Blablador from Telegram on your phone. It answers from this Mac, with the same tools, working in your home folder; only your chat is let in. It runs in the background, starts at login and costs next to nothing while idle.")
#else
            Text("Blablador can answer you in Telegram from your computer: on the Mac or PC open Settings → Telegram (or run bla telegram), scan the code with this phone and press Start.")
#endif
        }
#if os(macOS)
        .onAppear { telegram.refresh(apiKey: store.apiKey) }
#endif
    }

#if os(macOS)
    @ViewBuilder
    private var macContent: some View {
        if let link = telegram.pairLink {
            VStack(alignment: .leading, spacing: 8) {
                Text("Scan this with your phone and press Start").font(.headline)
                if let image = TelegramSetup.qrImage(link) {
                    Image(decorative: image, scale: 1).interpolation(.none).resizable().frame(width: 180, height: 180)
                }
                Link(link.absoluteString, destination: link).font(.caption)
                HStack { ProgressView().controlSize(.small); Text("Waiting for Start…").foregroundStyle(.secondary) }
            }
        } else if telegram.busy {
            HStack { ProgressView().controlSize(.small); Text("Setting up…").foregroundStyle(.secondary) }
        } else if let bot = telegram.detected.bot {
            LabeledContent("@\(bot)", value: telegram.detected.running ? "Running" : "Stopped")
            if !telegram.detected.running {
                Button("Start") { telegram.connect(apiKey: store.apiKey) }
            }
            Button("Turn off", role: .destructive) { telegram.turnOff(apiKey: store.apiKey) }
            if telegram.detected.takenFromHermes {
                Button("Give it back to Hermes") { telegram.giveBack(apiKey: store.apiKey) }
            }
        } else {
            if let hermes = telegram.detected.hermesBot {
                Button("Take over @\(hermes) from Hermes") { telegram.connect(fromHermes: true, apiKey: store.apiKey) }
            }
            if makingBot {
                Text("In Telegram's BotFather, send /newbot, pick a name, and paste the token it gives you here.")
                    .font(.callout).foregroundStyle(.secondary)
                HStack {
                    SecureField("Bot token", text: $token)
                    Button("Connect") { telegram.connect(token: token, apiKey: store.apiKey); token = "" }
                        .disabled(token.trimmingCharacters(in: .whitespaces).isEmpty)
                }
            } else {
                Button("Make a new bot") {
                    makingBot = true
                    openURL(URL(string: "https://t.me/BotFather")!)
                }
            }
        }
        if let error = telegram.error {
            Text(error).foregroundStyle(.red).font(.callout)
        }
    }
#else
    @ViewBuilder
    private var phoneContent: some View {
        TextField("Your bot (from the computer)", text: $telegram.savedBot)
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
    }
#endif
}
