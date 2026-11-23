import SwiftUI
import VoiceApp

@main
struct SymairaSoundworksApp: App {
    init() {
        // Settings of the app before the renaming (com.symaira.voice) are taken over once.
        // ponytail: remove one version after the renaming.
        let defaults = UserDefaults.standard
        if !defaults.bool(forKey: "migrated_from_voice") {
            let former = defaults.persistentDomain(forName: "com.symaira.voice") ?? [:]
            for (key, value) in former where defaults.object(forKey: key) == nil {
                defaults.set(value, forKey: key)
            }
            defaults.set(true, forKey: "migrated_from_voice")
        }
    }

    var body: some Scene {
        VoiceAppScene()
    }
}
