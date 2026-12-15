import Foundation
import SymairaUpdateCheck
import Testing

@testable import VoiceApp

private struct StubHTTPClient: UpdateHTTPClient {
    let payload: Data
    let statusCode: Int

    func data(for request: URLRequest) async throws -> (Data, URLResponse) {
        let response = HTTPURLResponse(
            url: request.url ?? URL(string: "https://api.github.com")!,
            statusCode: statusCode,
            httpVersion: nil,
            headerFields: nil
        )!
        return (payload, response)
    }
}

private func releaseJSON(tag: String = "v0.4.0") -> Data {
    Data(
        """
        {
          "tag_name": "\(tag)",
          "html_url": "https://github.com/danieljustus/symaira-soundworks/releases/tag/\(tag)",
          "body": "Release notes",
          "prerelease": false,
          "draft": false,
          "assets": [
            {
              "name": "Symaira-Soundworks-0.4.0.dmg.sha256",
              "browser_download_url": "https://github.com/danieljustus/symaira-soundworks/releases/download/\(tag)/Symaira-Soundworks-0.4.0.dmg.sha256",
              "size": 95
            },
            {
              "name": "Symaira-Soundworks-0.4.0.dmg",
              "browser_download_url": "https://github.com/danieljustus/symaira-soundworks/releases/download/\(tag)/Symaira-Soundworks-0.4.0.dmg",
              "size": 20000000
            },
            {
              "name": "checksums.txt",
              "browser_download_url": "https://github.com/danieljustus/symaira-soundworks/releases/download/\(tag)/checksums.txt",
              "size": 95
            },
            {
              "name": "symaira-soundworks_0.4.0_checksums.txt.sig",
              "browser_download_url": "https://github.com/danieljustus/symaira-soundworks/releases/download/\(tag)/symaira-soundworks_0.4.0_checksums.txt.sig",
              "size": 96
            },
            {
              "name": "symaira-soundworks_0.4.0_checksums.txt.pem",
              "browser_download_url": "https://github.com/danieljustus/symaira-soundworks/releases/download/\(tag)/symaira-soundworks_0.4.0_checksums.txt.pem",
              "size": 1024
            }
          ]
        }
        """.utf8)
}

private func makeChecker(payload: Data = releaseJSON(), statusCode: Int = 200) -> (UpdateChecker, URL) {
    let cacheDir = FileManager.default.temporaryDirectory
        .appendingPathComponent("symaira-soundworks-update-cache-\(UUID().uuidString)")
    let checker = UpdateChecker(
        owner: SoundworksUpdatePolicy.owner,
        repo: SoundworksUpdatePolicy.repo,
        client: StubHTTPClient(payload: payload, statusCode: statusCode),
        cacheTTL: 0,
        cacheDirectory: cacheDir
    )
    return (checker, cacheDir)
}

@MainActor
@Test func updateCheckDetectsReleaseAndPersistsSkippedVersion() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-updates")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    let (checker, cacheDir) = makeChecker()
    defer { try? FileManager.default.removeItem(at: cacheDir) }

    let env = SoundworksUpdatePolicy.Environment(
        appURL: URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"),
        detectInstallMethod: { _ in .directDownload },
        isCaskManaged: { false }
    )
    let model = UpdateModel(
        defaults: defaults,
        updateChecker: checker,
        currentVersion: { "0.3.0" },
        environment: env
    )

    await model.checkForUpdates()
    guard case .available(let release) = model.status else {
        Issue.record("expected .available, got \(model.status)")
        return
    }
    #expect(release.tagName == "v0.4.0")
    #expect(model.canSelfUpdate)
    #expect(!model.isHomebrewInstalled)

    model.skip(release)
    #expect(defaults.string(forKey: SoundworksUpdatePolicy.skippedTagKey) == "v0.4.0")
    guard case .skipped(let skipped) = model.status else {
        Issue.record("expected .skipped, got \(model.status)")
        return
    }
    #expect(skipped.tagName == "v0.4.0")

    // Automatic launch check respects the skipped version.
    model.autoCheckEnabled = true
    await model.checkOnLaunchIfEnabled()
    guard case .skipped(let stillSkipped) = model.status else {
        Issue.record("expected .skipped on auto check, got \(model.status)")
        return
    }
    #expect(stillSkipped.tagName == "v0.4.0")
}

@MainActor
@Test func directDownloadInstallFiltersSidecarsAndRelaunches() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-updates")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    let (checker, cacheDir) = makeChecker()
    defer { try? FileManager.default.removeItem(at: cacheDir) }

    let env = SoundworksUpdatePolicy.Environment(
        appURL: URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"),
        detectInstallMethod: { _ in .directDownload },
        isCaskManaged: { false }
    )
    final class Box<T>: @unchecked Sendable { var value: T; init(_ v: T) { value = v } }
    let seenAssets = Box<[String]>([])
    var relaunchedURL: URL?

    let model = UpdateModel(
        defaults: defaults,
        updateChecker: checker,
        currentVersion: { "0.3.0" },
        environment: env,
        installer: { release, _, progress in
            seenAssets.value = release.assets.map(\.name)
            progress(50, 100)
            progress(100, 100)
            return URL(fileURLWithPath: "/Applications/Symaira Soundworks.app")
        },
        relauncher: { url, _ in relaunchedURL = url }
    )

    await model.checkForUpdates()
    guard case .available(let release) = model.status else {
        Issue.record("expected .available")
        return
    }

    await model.install(release)
    // Late main-actor progress callbacks must not overwrite .readyToRelaunch.
    await Task.yield()
    #expect(seenAssets.value == ["Symaira-Soundworks-0.4.0.dmg", "checksums.txt"])
    #expect(model.status == .readyToRelaunch)
    #expect(model.installError == nil)

    model.relaunch()
    #expect(relaunchedURL == URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"))
}

@MainActor
@Test func relaunchFailureSurfacesErrorInsteadOfSwallowingIt() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-updates")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    let (checker, cacheDir) = makeChecker()
    defer { try? FileManager.default.removeItem(at: cacheDir) }

    let env = SoundworksUpdatePolicy.Environment(
        appURL: URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"),
        detectInstallMethod: { _ in .directDownload },
        isCaskManaged: { false }
    )
    let model = UpdateModel(
        defaults: defaults,
        updateChecker: checker,
        currentVersion: { "0.3.0" },
        environment: env,
        relauncher: { _, onFailure in onFailure("could not open app") }
    )

    model.relaunch()
    #expect(model.installError == "could not open app")
}

@MainActor
@Test func homebrewInstallDefersToBrewUpgradeInsteadOfSelfUpdating() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-updates")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    let (checker, cacheDir) = makeChecker()
    defer { try? FileManager.default.removeItem(at: cacheDir) }

    let env = SoundworksUpdatePolicy.Environment(
        appURL: URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"),
        detectInstallMethod: { _ in .directDownload },
        isCaskManaged: { true }
    )
    final class Flag: @unchecked Sendable { var called = false }
    let flag = Flag()

    let model = UpdateModel(
        defaults: defaults,
        updateChecker: checker,
        currentVersion: { "0.3.0" },
        environment: env,
        installer: { _, _, _ in
            flag.called = true
            return URL(fileURLWithPath: "/Applications/Symaira Soundworks.app")
        }
    )

    #expect(model.isHomebrewInstalled)
    #expect(!model.canSelfUpdate)

    await model.checkForUpdates()
    guard case .available(let release) = model.status else {
        Issue.record("expected .available")
        return
    }

    await model.install(release)
    #expect(!flag.called)
    #expect(model.installError?.contains("brew upgrade --cask symsoundworks") == true)
}

@MainActor
@Test func checksumOrCosignFailureShowsErrorAndDoesNotAdvanceToRelaunch() async throws {
    let scratch = ScratchDefaults("symaira-soundworks-updates")
    defer { scratch.remove() }
    let defaults = scratch.defaults
    let (checker, cacheDir) = makeChecker()
    defer { try? FileManager.default.removeItem(at: cacheDir) }

    let env = SoundworksUpdatePolicy.Environment(
        appURL: URL(fileURLWithPath: "/Applications/Symaira Soundworks.app"),
        detectInstallMethod: { _ in .directDownload },
        isCaskManaged: { false }
    )
    let model = UpdateModel(
        defaults: defaults,
        updateChecker: checker,
        currentVersion: { "0.3.0" },
        environment: env,
        installer: { _, _, _ in
            throw UpdateApplierError.cosignVerificationFailed("bad signature")
        }
    )

    await model.checkForUpdates()
    guard case .available(let release) = model.status else {
        Issue.record("expected .available")
        return
    }

    await model.install(release)
    #expect(model.status == .available(release))
    #expect(model.installError != nil)
    #expect(model.installedAppURL == nil)
}

@Test func cosignVerifierUsesCoreKitWithTheReleaseAssetNamesAndAStrictSigner() {
    let verifier = SoundworksUpdatePolicy.cosignVerifier()
    #expect(verifier.repo == "danieljustus/symaira-soundworks")
    #expect(verifier.identityRegexp == SoundworksUpdatePolicy.signerIdentityRegexp)
    #expect(verifier.fallbackSearchDirectories.contains("/opt/homebrew/bin"))
    let config = CosignConfig(repo: verifier.repo, binaryName: verifier.binaryName, verifier: verifier)
    #expect(config.signatureFileName(tag: "v0.4.0") == "symaira-soundworks_0.4.0_checksums.txt.sig")
    #expect(config.certificateFileName(tag: "v0.4.0") == "symaira-soundworks_0.4.0_checksums.txt.pem")
}

@Test func signerIdentityAcceptsOnlyTheReleaseWorkflowAtAVersionTag() throws {
    let regex = try NSRegularExpression(pattern: SoundworksUpdatePolicy.signerIdentityRegexp)
    func accepts(_ identity: String) -> Bool {
        regex.firstMatch(in: identity, range: NSRange(identity.startIndex..., in: identity)) != nil
    }
    let workflow = "https://github.com/danieljustus/symaira-soundworks/.github/workflows/release.yml"
    #expect(accepts(workflow + "@refs/tags/v0.5.0"))
    #expect(!accepts(workflow + "@refs/heads/main"))
    #expect(!accepts(workflow + "@refs/tags/v0.5.0-rc1"))
    #expect(!accepts("https://github.com/someone/symaira-soundworks/.github/workflows/release.yml@refs/tags/v0.5.0"))
    #expect(!accepts("https://github.com/danieljustus/symaira-soundworks/.github/workflows/ci.yml@refs/tags/v0.5.0"))
    #expect(!accepts("x" + workflow + "@refs/tags/v0.5.0"))
}

@MainActor
@Test func aTimeoutSaysWhatToDoWithoutShowingTheCommand() {
    let cosign = UpdateModel.describe(.subprocessTimeout("cosign verify-blob --certificate /tmp/x/certificate.pem"))
    #expect(cosign == L("The release signature could not be verified. Check that cosign is installed or download from GitHub."))
    let copy = UpdateModel.describe(.subprocessTimeout("ditto /tmp/x/Symaira Soundworks.app"))
    #expect(copy == L("The update took too long and was stopped. Try again or download the release from GitHub."))
    #expect(!copy.contains("/tmp"))
}
