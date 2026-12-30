import SwiftUI

/// The colours a person can choose. Views take every themed colour from here.
enum Theme: String, CaseIterable, Identifiable {
    case blue, sky, teal, navy

    static let key = "theme"
    var id: Self { self }

    var name: String {
        switch self {
        case .blue: "青"
        case .sky: "水色"
        case .teal: "青緑"
        case .navy: "紺"
        }
    }

    /// The bubble of a message I sent, its text, and the links in it.
    var bubble: Color {
        switch self {
        case .blue: Color(light: 0x1769E0, dark: 0x1F6FE5)
        case .sky: Color(light: 0xCFE5FF, dark: 0x9CC8FF)
        case .teal: Color(light: 0x0B7A75, dark: 0x0B7A75)
        case .navy: Color(light: 0x26518F, dark: 0x2F62AD)
        }
    }
    var bubbleText: Color { self == .sky ? .black : .white }
    var bubbleLink: Color { self == .sky ? Color(light: 0x0B4AA8, dark: 0x0A3F91) : .white }

    /// Behind white text: prominent buttons, badges, the send button.
    var fill: Color { self == .sky ? Theme.blue.fill : bubble }

    /// Icons, links and plain buttons on the app's own backgrounds.
    var accent: Color {
        switch self {
        case .blue: Color(light: 0x1460D0, dark: 0x6FAEFF)
        case .sky: Color(light: 0x1460D0, dark: 0x8CC4FF)
        case .teal: Color(light: 0x0A6F6A, dark: 0x5CCFC6)
        case .navy: Color(light: 0x26518F, dark: 0x8FB4EE)
        }
    }
}

extension EnvironmentValues {
    @Entry var theme = Theme.blue
}

private extension Color {
    init(light: Int, dark: Int) {
        #if os(macOS)
        self.init(nsColor: NSColor(name: nil) { look in
            NSColor(Color(hex: look.bestMatch(from: [.aqua, .darkAqua]) == .darkAqua ? dark : light))
        })
        #else
        self.init(uiColor: UIColor { UIColor(Color(hex: $0.userInterfaceStyle == .dark ? dark : light)) })
        #endif
    }

    init(hex: Int) {
        self.init(.sRGB, red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}
