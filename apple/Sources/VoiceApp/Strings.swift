import Foundation

/// Localized text of the app (English source, German in `Localizable.xcstrings`).
func L(_ key: String) -> String {
    Bundle.module.localizedString(forKey: key, value: key, table: nil)
}

/// Localized text with values filled in, e.g. `L("%d of %d sentences done", 3, 12)`.
func L(_ key: String, _ arguments: CVarArg...) -> String {
    String(format: L(key), locale: .current, arguments: arguments)
}
