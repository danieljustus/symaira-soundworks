import AppKit
import Foundation
import Observation
import SymairaUpdateCheck

/// Policy and asset matching for Symaira Soundworks in-app updates.
/// Kept as pure functions and an injectable environment so every branch
/// (direct download, Homebrew, skipped version, asset filtering) can be
/// tested without touching `/Applications` or the network.
enum SoundworksUpdatePolicy {
    static let owner = "danieljustus"
    static let repo = "symaira-soundworks"
    static let binaryName = "symaira-soundworks"
    /// The token of the cask in danieljustus/tap (`Casks/symsoundworks.rb`).
    static let caskToken = "symsoundworks"
    static let preferencePrefix = "com.symaira.soundworks"
    static let skippedTagKey = "com.symaira.soundworks.updateSkippedTag"
    static let brewUpgradeCommand = "brew upgrade --cask \(caskToken)"
    static let releasePageURL = URL(string: "https://github.com/danieljustus/symaira-soundworks/releases")!

    /// Strips a leading `v` for display (`v0.4.0` -> `0.4.0`).
    static func displayVersion(fromTag tag: String) -> String {
        tag.hasPrefix("v") ? String(tag.dropFirst()) : tag
    }

    /// Keeps only `.dmg` disk images and the exact `checksums.txt` manifest so
    /// `UpdateApplier(os: "soundworks", arch: ".dmg")` never matches sidecar files
    /// such as `*.dmg.sha256`, `.sig`, or `.pem`.
    static func releaseForApplier(_ release: ReleaseInfo) -> ReleaseInfo {
        let filtered = release.assets.filter { asset in
            let lower = asset.name.lowercased()
            return lower.hasSuffix(".dmg") || lower == "checksums.txt"
        }
        return ReleaseInfo(
            tagName: release.tagName,
            htmlURL: release.htmlURL,
            assets: filtered
        )
    }

    /// Homebrew cask receipt folders checked alongside `UpdateApplier.detectInstallMethod`.
    /// A cask copies the app into `/Applications`, where its path alone looks like a direct download.
    static func caskroomRoots(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: String = NSHomeDirectory()
    ) -> [String] {
        var roots = [
            "/opt/homebrew/Caskroom",
            "/usr/local/Caskroom",
            home + "/homebrew/Caskroom",
            home + "/.homebrew/Caskroom",
            home + "/Homebrew/Caskroom",
        ]
        if let prefix = environment["HOMEBREW_PREFIX"], !prefix.isEmpty {
            roots.insert(prefix + "/Caskroom", at: 0)
        }
        return roots
    }

    static func hasCaskReceipt(
        token: String = caskToken,
        roots: [String] = caskroomRoots(),
        fileManager: FileManager = .default
    ) -> Bool {
        roots.contains { root in
            let folder = root + "/" + token
            guard let entries = try? fileManager.contentsOfDirectory(atPath: folder) else { return false }
            return !entries.isEmpty
        }
    }

    static func isInsideCaskroom(_ url: URL) -> Bool {
        url.pathComponents.contains("Caskroom")
            || url.resolvingSymlinksInPath().pathComponents.contains("Caskroom")
    }

    static func isInApplicationsFolder(_ url: URL, home: String = NSHomeDirectory()) -> Bool {
        let path = url.standardizedFileURL.path
        return path.hasPrefix("/Applications/") || path.hasPrefix(home + "/Applications/")
    }

    struct Environment: Sendable {
        var appURL: URL
        var detectInstallMethod: @Sendable (String) -> InstallMethod
        var isCaskManaged: @Sendable () -> Bool

        static func live(bundleURL: URL = Bundle.main.bundleURL) -> Environment {
            Environment(
                appURL: bundleURL,
                detectInstallMethod: { UpdateApplier.detectInstallMethod(at: $0) },
                isCaskManaged: {
                    SoundworksUpdatePolicy.isInsideCaskroom(bundleURL)
                        || (SoundworksUpdatePolicy.isInApplicationsFolder(bundleURL)
                            && SoundworksUpdatePolicy.hasCaskReceipt())
                }
            )
        }
    }

    static func resolvedInstallMethod(in environment: Environment) -> InstallMethod {
        if environment.isCaskManaged() {
            return .homebrew
        }
        return environment.detectInstallMethod(environment.appURL.path)
    }
}

/// Keyless Cosign verifier for `checksums.txt` using `cosign verify-blob`.
///
/// ponytail: CoreKit's `CosignCLIVerifier` looks for cosign only in the process `PATH`, which has
/// no Homebrew folder in an app started from the Finder (danieljustus/symaira-corekit#547); v0.29.0
/// also omits `verify-blob` (#538, fixed in v0.30.0). Drop this wrapper once Soundworks pins a
/// CoreKit release with #547 fixed.
struct SoundworksCosignVerifier: CosignVerifier, Sendable {
    let repo: String
    let binaryName: String
    let downloadBaseURL: String
    let identityRegexp: String
    private let httpClient: UpdateHTTPClient
    private let searchDirs: [String]
    private let timeoutSeconds: TimeInterval

    static let oidcIssuer = "https://token.actions.githubusercontent.com"
    static let maxStderrBytes = 64 * 1024

    init(
        repo: String = "\(SoundworksUpdatePolicy.owner)/\(SoundworksUpdatePolicy.repo)",
        binaryName: String = SoundworksUpdatePolicy.binaryName,
        downloadBaseURL: String = "",
        identityRegexp: String = "",
        httpClient: UpdateHTTPClient = URLSession.shared,
        searchDirs: [String]? = nil,
        timeoutSeconds: TimeInterval = 30
    ) {
        self.repo = repo
        self.binaryName = binaryName
        self.downloadBaseURL = downloadBaseURL
        self.identityRegexp = identityRegexp
        self.httpClient = httpClient
        self.searchDirs = searchDirs ?? Self.defaultSearchDirs()
        self.timeoutSeconds = timeoutSeconds
    }

    static func defaultSearchDirs(
        environment: [String: String] = ProcessInfo.processInfo.environment,
        home: String = NSHomeDirectory()
    ) -> [String] {
        var dirs = (environment["PATH"] ?? "").split(separator: ":").map(String.init)
        for extra in ["/opt/homebrew/bin", "/usr/local/bin", home + "/.local/bin"] where !dirs.contains(extra) {
            dirs.append(extra)
        }
        return dirs
    }

    var resolvedIdentityRegexp: String {
        if !identityRegexp.isEmpty { return identityRegexp }
        return #"^(?i)https://github\.com/\#(repo)/\.github/workflows/release\.yml@refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$"#
    }

    var resolvedDownloadBaseURL: String {
        if !downloadBaseURL.isEmpty { return downloadBaseURL }
        return "https://github.com/\(repo)/releases/download"
    }

    func artifactFileName(tag: String, suffix: String) -> String {
        let version = SoundworksUpdatePolicy.displayVersion(fromTag: tag)
        return "\(binaryName)_\(version)_checksums.txt.\(suffix)"
    }

    func fetchSignature(tag: String) async throws -> Data {
        try await fetchArtifact(tag: tag, suffix: "sig", label: "signature")
    }

    func fetchCertificate(tag: String) async throws -> Data {
        try await fetchArtifact(tag: tag, suffix: "pem", label: "certificate")
    }

    func verifyBlobArguments(contentPath: String, signaturePath: String, certificatePath: String) -> [String] {
        [
            "verify-blob",
            "--certificate", certificatePath,
            "--signature", signaturePath,
            "--certificate-identity-regexp", resolvedIdentityRegexp,
            "--certificate-oidc-issuer", Self.oidcIssuer,
            contentPath,
        ]
    }

    func verifySignature(content: Data, signature: Data, certificate: Data) async throws {
        guard let cosignURL = searchDirs.lazy
            .map({ URL(fileURLWithPath: $0).appendingPathComponent("cosign") })
            .first(where: { FileManager.default.isExecutableFile(atPath: $0.path) })
        else {
            throw UpdateApplierError.cosignVerificationFailed(
                "cosign CLI not found in \(searchDirs.joined(separator: ":"))"
            )
        }

        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("soundworks-cosign-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: tempDir) }
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)

        let contentPath = tempDir.appendingPathComponent("checksums.txt").path
        let sigPath = tempDir.appendingPathComponent("checksums.txt.sig").path
        let certPath = tempDir.appendingPathComponent("checksums.txt.pem").path
        try content.write(to: URL(fileURLWithPath: contentPath))
        try signature.write(to: URL(fileURLWithPath: sigPath))
        try certificate.write(to: URL(fileURLWithPath: certPath))

        let args = verifyBlobArguments(contentPath: contentPath, signaturePath: sigPath, certificatePath: certPath)
        let result = try await runProcess(executable: cosignURL, arguments: args)
        if result.timedOut {
            throw UpdateApplierError.cosignVerificationFailed("cosign verify-blob timed out")
        }
        guard result.exitCode == 0 else {
            let stderr = String(decoding: result.stderr, as: UTF8.self)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            throw UpdateApplierError.cosignVerificationFailedDiagnostic(stderr)
        }
    }

    private func fetchArtifact(tag: String, suffix: String, label: String) async throws -> Data {
        let version = SoundworksUpdatePolicy.displayVersion(fromTag: tag)
        guard !version.isEmpty else {
            throw UpdateApplierError.cosignVerificationFailed("Version must not be empty")
        }
        let urlString = "\(resolvedDownloadBaseURL)/v\(version)/\(artifactFileName(tag: tag, suffix: suffix))"
        guard let url = URL(string: urlString), url.scheme == "https" else {
            throw UpdateApplierError.cosignVerificationFailed("Cosign \(label) URL must use HTTPS")
        }
        var request = URLRequest(url: url, timeoutInterval: 30)
        request.httpMethod = "GET"
        let (data, response) = try await httpClient.data(for: request)
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw UpdateApplierError.cosignVerificationFailed("Fetch cosign \(label): HTTP \(http.statusCode)")
        }
        return data
    }

    private func runProcess(
        executable: URL,
        arguments: [String]
    ) async throws -> (exitCode: Int32, stderr: Data, timedOut: Bool) {
        let timeout = timeoutSeconds
        return try await withCheckedThrowingContinuation { continuation in
            DispatchQueue.global(qos: .userInitiated).async {
                let process = Process()
                process.executableURL = executable
                process.arguments = arguments
                process.standardOutput = FileHandle.nullDevice
                let stderrPipe = Pipe()
                process.standardError = stderrPipe

                final class State: @unchecked Sendable {
                    let lock = NSLock()
                    var timedOut = false
                }
                let state = State()

                let timer = DispatchWorkItem {
                    state.lock.withLock { state.timedOut = true }
                    if process.isRunning {
                        process.terminate()
                        DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 2) {
                            if process.isRunning {
                                kill(process.processIdentifier, SIGKILL)
                            }
                        }
                    }
                }

                do {
                    try process.run()
                    DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + timeout, execute: timer)
                    let stderr = Self.readBounded(from: stderrPipe.fileHandleForReading, limit: Self.maxStderrBytes)
                    process.waitUntilExit()
                    timer.cancel()
                    let timedOut = state.lock.withLock { state.timedOut }
                    continuation.resume(returning: (process.terminationStatus, stderr, timedOut))
                } catch {
                    timer.cancel()
                    continuation.resume(throwing: error)
                }
            }
        }
    }

    private static func readBounded(from handle: FileHandle, limit: Int) -> Data {
        var collected = Data()
        while true {
            guard let chunk = try? handle.read(upToCount: 4096), !chunk.isEmpty else { break }
            let remaining = limit - collected.count
            if remaining > 0 {
                collected.append(chunk.prefix(remaining))
            }
        }
        try? handle.close()
        return collected
    }
}

/// Update state for the app: checking GitHub Releases through `SymairaUpdateCheck`,
/// skipping a version, detecting Homebrew installs, and applying verified DMG updates.
@MainActor
@Observable
public final class UpdateModel {
    typealias BundleInstaller = @Sendable (ReleaseInfo, String, @escaping UpdateProgressHandler) async throws -> URL
    typealias AppLauncher = @MainActor (URL, @escaping @MainActor (String) -> Void) -> Void

    private(set) var status: AppUpdateStatus = .unknown
    private(set) var isChecking = false
    private(set) var isInstalling = false
    private(set) var installProgress: Double = 0
    private(set) var installError: String?
    private(set) var installedAppURL: URL?

    var autoCheckEnabled: Bool {
        didSet {
            var prefs = preferences
            prefs.autoCheckEnabled = autoCheckEnabled
        }
    }

    let currentVersion: String
    let installMethod: InstallMethod

    @ObservationIgnored private let checker: AppUpdateChecker
    @ObservationIgnored private let preferences: UserDefaultsAutoUpdatePreferenceStore
    @ObservationIgnored private let environment: SoundworksUpdatePolicy.Environment
    @ObservationIgnored private let installer: BundleInstaller
    @ObservationIgnored private let relauncher: AppLauncher

    init(
        defaults: UserDefaults = .standard,
        updateChecker: UpdateChecker = UpdateChecker(
            owner: SoundworksUpdatePolicy.owner,
            repo: SoundworksUpdatePolicy.repo
        ),
        currentVersion: @escaping () -> String = {
            Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.0"
        },
        environment: SoundworksUpdatePolicy.Environment = .live(),
        installer: BundleInstaller? = nil,
        relauncher: AppLauncher? = nil
    ) {
        let prefs = UserDefaultsAutoUpdatePreferenceStore(
            keyPrefix: SoundworksUpdatePolicy.preferencePrefix,
            defaults: defaults
        )
        self.preferences = prefs
        self.autoCheckEnabled = prefs.autoCheckEnabled
        self.currentVersion = currentVersion()
        self.environment = environment
        self.installMethod = SoundworksUpdatePolicy.resolvedInstallMethod(in: environment)
        self.checker = AppUpdateChecker(
            checker: updateChecker,
            store: UserDefaultsSkippedVersionStore(key: SoundworksUpdatePolicy.skippedTagKey, defaults: defaults),
            currentVersion: currentVersion,
            autoPrefs: prefs
        )
        self.installer = installer ?? Self.liveInstaller
        self.relauncher = relauncher ?? Self.liveRelauncher
    }

    var isHomebrewInstalled: Bool { installMethod == .homebrew }

    var canSelfUpdate: Bool {
        !isHomebrewInstalled && UpdateApplier.isSelfUpdateSupported(installMethod)
    }

    func checkForUpdates() async {
        guard !isChecking, !isInstalling else { return }
        isChecking = true
        installError = nil
        defer { isChecking = false }
        await checker.checkForUpdate(force: true)
        status = checker.status
    }

    func checkOnLaunchIfEnabled() async {
        guard autoCheckEnabled, !isChecking, !isInstalling else { return }
        isChecking = true
        defer { isChecking = false }
        await checker.checkOnLaunchIfEnabled()
        status = checker.status
    }

    func skip(_ release: ReleaseInfo) {
        checker.skip(release)
        status = checker.status
        installError = nil
    }

    func install(_ release: ReleaseInfo) async {
        guard !isInstalling else { return }
        installError = nil
        if isHomebrewInstalled {
            installError = L(
                "Installed via Homebrew. Run %@ to update.",
                SoundworksUpdatePolicy.brewUpgradeCommand
            )
            return
        }
        guard canSelfUpdate else {
            installError = L(
                "This copy cannot update itself. Download the release from GitHub instead."
            )
            return
        }

        isInstalling = true
        installProgress = 0
        status = .installing(progress: 0)
        let filtered = SoundworksUpdatePolicy.releaseForApplier(release)
        let targetPath = environment.appURL.path
        do {
            let destination = try await installer(filtered, targetPath) { [weak self] written, total in
                let fraction = total > 0 ? min(1, max(0, Double(written) / Double(total))) : 0
                Task { @MainActor [weak self] in
                    guard let self, self.isInstalling else { return }
                    self.installProgress = fraction
                    self.status = .installing(progress: fraction)
                }
            }
            installedAppURL = destination
            installProgress = 1
            isInstalling = false
            status = .readyToRelaunch
        } catch let error as UpdateApplierError {
            isInstalling = false
            status = .available(release)
            installError = Self.describe(error)
        } catch {
            isInstalling = false
            status = .available(release)
            installError = error.localizedDescription
        }
    }

    func relaunch() {
        installError = nil
        let target = installedAppURL ?? environment.appURL
        relauncher(target) { [weak self] errorMessage in
            self?.installError = errorMessage
        }
    }

    static let liveInstaller: BundleInstaller = { release, targetPath, progress in
        let cosign = CosignConfig(
            repo: "\(SoundworksUpdatePolicy.owner)/\(SoundworksUpdatePolicy.repo)",
            binaryName: SoundworksUpdatePolicy.binaryName,
            verifier: SoundworksCosignVerifier()
        )
        let applier = UpdateApplier(
            os: "soundworks",
            arch: ".dmg",
            progress: progress,
            checkInstallMethod: true,
            binaryName: SoundworksUpdatePolicy.binaryName,
            cosignConfig: cosign
        )
        return try await applier.applyBundle(release: release, targetPath: targetPath)
    }

    @MainActor
    static let liveRelauncher: AppLauncher = { appURL, onFailure in
        let config = NSWorkspace.OpenConfiguration()
        config.createsNewApplicationInstance = true
        config.activates = true
        NSWorkspace.shared.openApplication(at: appURL, configuration: config) { _, error in
            Task { @MainActor in
                if let error {
                    onFailure(error.localizedDescription)
                } else {
                    NSApplication.shared.terminate(nil)
                }
            }
        }
    }

    static func describe(_ error: UpdateApplierError) -> String {
        switch error {
        case .missingChecksumsAsset, .unparseableChecksums:
            L("The release has no valid checksums file, so the download cannot be verified.")
        case .checksumMismatch:
            L("The downloaded disk image does not match its published checksum.")
        case .cosignVerificationFailed, .cosignVerificationFailedDiagnostic:
            L("The release signature could not be verified. Check that cosign is installed or download from GitHub.")
        case .applicationsNotWritable:
            L("The Applications folder is not writable for this account.")
        case .unsupportedInstallMethod(.homebrew, _):
            L("Installed via Homebrew. Run %@ to update.", SoundworksUpdatePolicy.brewUpgradeCommand)
        case .unsupportedInstallMethod:
            L("This copy cannot update itself. Download the release from GitHub instead.")
        default:
            error.localizedDescription
        }
    }
}
