import SwiftUI

/// The looks a person can choose, the same as on Android. Views take every themed colour from `Look`.
enum Theme: String, CaseIterable, Identifiable {
    /// Everybody has a colour, and a chat is in the colour of whoever it is with.
    case people
    case sunny
    /// A town under a sky that follows the clock, where a window lights up for what is unread.
    case windows
    case blue, sky, teal, navy

    static let key = "theme"
    var id: Self { self }

    var name: String {
        switch self {
        case .people: "ひとの色"
        case .sunny: "ひだまり"
        case .windows: "窓あかり"
        case .blue: "シンプル（青）"
        case .sky: "シンプル（水色）"
        case .teal: "シンプル（青緑）"
        case .navy: "シンプル（紺）"
        }
    }

    var isPlain: Bool { ![.people, .sunny, .windows].contains(self) }

    /// The bubble of a message I sent.
    fileprivate var bubble: Color {
        switch self {
        case .people: Color(light: 0xCF3E28, dark: 0xCF3E28)
        case .sunny: Color(light: 0xFFC247, dark: 0xE9A93A)
        case .windows: Color(light: 0x8A2F55, dark: 0xFFCF70)
        case .blue: Color(light: 0x1769E0, dark: 0x1F6FE5)
        case .sky: Color(light: 0xCFE5FF, dark: 0x9CC8FF)
        case .teal: Color(light: 0x0B7A75, dark: 0x0B7A75)
        case .navy: Color(light: 0x26518F, dark: 0x2F62AD)
        }
    }

    fileprivate var accent: Color {
        switch self {
        case .people: Color(light: 0xB93320, dark: 0xFFA08F)
        case .sunny: Color(light: 0xB23C08, dark: 0xFFB259)
        case .windows: Color(light: 0x8A2F55, dark: 0xFFCF70)
        case .blue: Color(light: 0x1460D0, dark: 0x6FAEFF)
        case .sky: Color(light: 0x1460D0, dark: 0x8CC4FF)
        case .teal: Color(light: 0x0A6F6A, dark: 0x5CCFC6)
        case .navy: Color(light: 0x26518F, dark: 0x8FB4EE)
        }
    }

    /// Behind a page.
    fileprivate var ground: Color {
        switch self {
        case .people: Color(light: 0xFFFFFF, dark: 0x141110)
        case .sunny: Color(light: 0xFFF3DE, dark: 0x241A10)
        case .windows: Color(light: 0xFFF8F4, dark: 0x211E3F)
        default: Color(light: 0xFFFFFF, dark: 0x000000)
        }
    }

    fileprivate var received: Color {
        switch self {
        case .people: Color(light: 0xEEE8E6, dark: 0x2E2826)
        case .sunny: Color(light: 0xFFFFFF, dark: 0x3A2C1E)
        case .windows: Color(light: 0xF2E3DC, dark: 0x3B3563)
        default: Color("Received")
        }
    }

    /// Text, and less important text.
    fileprivate var ink: (Color, Color) {
        switch self {
        case .people: (Color(light: 0x1F1715, dark: 0xF6EFED), Color(light: 0x5A5452, dark: 0xB5A9A5))
        case .sunny: (Color(light: 0x40260F, dark: 0xFFEFD9), Color(light: 0x7A5A3C, dark: 0xC9B094))
        case .windows: (Color(light: 0x33202E, dark: 0xF4EFFF), Color(light: 0x6B4F63, dark: 0xBDB4D8))
        default: (.primary, .secondary)
        }
    }
}

/// The chosen theme, with what a chat changes about it.
struct Look: Equatable {
    var theme: Theme
    /// Of whoever the chat is with.
    var tone: Tone?
    /// Over the page, where that is not one colour.
    var sky: Daytime?

    init(_ theme: Theme, tone: Tone? = nil, sky: Daytime? = nil) { (self.theme, self.tone, self.sky) = (theme, tone, sky) }

    /// In a chat. The secretary is nobody.
    func inside(_ room: Room, me: String, time: Daytime) -> Look {
        if room.isSecretary { return self }
        return switch theme {
        case .people: Look(theme, tone: Tone(of: room, me: me))
        case .windows: Look(theme, sky: time)
        default: self
        }
    }

    /// The bubble of a message I sent, its text, and the links in it.
    var bubble: Color { tone?.strong ?? theme.bubble }
    var bubbleText: Color {
        switch theme {
        case .sky: .black
        case .sunny: Color(light: 0x40260F, dark: 0x2A1905)
        case .windows: Color(light: 0xFFFFFF, dark: 0x33202E)
        default: .white
        }
    }
    var bubbleLink: Color { theme == .sky ? Color(light: 0x0B4AA8, dark: 0x0A3F91) : bubbleText }

    /// Behind white text: prominent buttons, badges, the send button.
    var fill: Color {
        switch theme {
        case .sky: Theme.blue.bubble
        case .sunny: Color(light: 0xC8470F, dark: 0xC8470F)
        case .windows: Color(light: 0x8A2F55, dark: 0x9C4A74)
        default: bubble
        }
    }

    /// Icons, links and plain buttons on the app's own backgrounds.
    var accent: Color { tone?.ink ?? theme.accent }
    /// The bubble of what others wrote.
    var received: Color {
        if let tone { return tone.received }
        // Light enough to stand out from the night.
        return sky == nil ? theme.received : Color(light: 0xFFFFFF, dark: 0x574D8A)
    }
    /// Words on the page itself.
    var ink: Color { sky?.ink ?? theme.ink.0 }
    var quiet: Color { sky?.ink ?? theme.ink.1 }
    /// Words in a bubble or a card.
    var cardInk: Color { theme.ink.0 }
    var cardQuiet: Color { sky == nil ? theme.ink.1 : Color(light: 0x6B4F63, dark: 0xCFC7E6) }

    /// Behind a page.
    var ground: AnyShapeStyle {
        if let sky { return AnyShapeStyle(LinearGradient(colors: [sky.high, sky.low], startPoint: .top, endPoint: .bottom)) }
        return AnyShapeStyle(tone?.tint ?? theme.ground)
    }
    /// The bar above it, where that has a colour of its own.
    var bar: Color? {
        if let tone { return tone.strong }
        if let sky { return sky.high }
        return theme == .sunny ? Color(light: 0xFFC05C, dark: 0x3A2916) : nil
    }
    /// What the bar needs to be readable, where it does not follow the system.
    var barScheme: ColorScheme? {
        if tone != nil { return .dark }
        return sky.map { $0 == .night ? .dark : .light }
    }

    /// Round letters for the sunny theme. They grow with the system's text size.
    func font(_ style: Font.TextStyle, bold: Bool = false) -> Font {
        guard theme == .sunny else { return bold ? .system(style).bold() : .system(style) }
        let size: CGFloat = switch style {
        case .title2: 22
        case .headline, .body: 17
        case .subheadline: 15
        case .footnote: 13
        default: 17
        }
        return .custom("HiraMaruProN-W4", size: size, relativeTo: style)
    }

    /// The round letters have lines without any space between them.
    var lineSpacing: CGFloat { theme == .sunny ? 5 : 0 }

    /// With a corner that points to whoever speaks, in the theme with the strongest forms.
    func bubbleShape(mine: Bool) -> UnevenRoundedRectangle {
        switch theme {
        case .people: .rect(topLeadingRadius: mine ? 20 : 8, bottomLeadingRadius: 20, bottomTrailingRadius: 20, topTrailingRadius: mine ? 8 : 20)
        case .sunny: .rect(cornerRadii: .init(topLeading: 22, bottomLeading: 22, bottomTrailing: 22, topTrailing: 22))
        default: .rect(cornerRadii: .init(topLeading: 18, bottomLeading: 18, bottomTrailing: 18, topTrailing: 18))
        }
    }
}

extension EnvironmentValues {
    @Entry var theme = Look(.people)
}

/// `.received` in the colour of the theme.
struct Received: ShapeStyle {
    func resolve(in environment: EnvironmentValues) -> some ShapeStyle { environment.theme.received }
}
extension ShapeStyle where Self == Received { static var received: Received { Received() } }

/// The colour of a person or a group.
struct Tone: Equatable {
    private let hex: Int
    private static let all = [0x7A4BC8, 0x14796A, 0x2568C8, 0xC9306A, 0x4D7C1F, 0xCF3E28, 0x9A5B00, 0x0B7490]

    /// Always the same for the same id, on every device. FNV-1a, as on Android.
    init(of id: String) {
        let sum = id.utf8.reduce(UInt32(0x811C_9DC5)) { ($0 ^ UInt32($1)) &* 0x0100_0193 }
        hex = Self.all[Int(sum % UInt32(Self.all.count))]
    }
    init(of room: Room, me: String) { self.init(of: Self.key(room, me: me)) }

    /// Of the other one where there are two, and else of the group.
    static func key(_ room: Room, me: String) -> String {
        room.kind == "group" ? room.id : room.members.first { $0.id != me }?.id ?? room.id
    }

    /// Goes behind white text.
    var strong: Color { Color(hex: hex) }
    /// On `strong` itself.
    var deep: Color { Color(hex: mix(hex, 0x000000, 0.25)) }
    /// Behind a chat.
    var tint: Color { Color(light: mix(hex, 0xFFFFFF, 0.86), dark: darkTint) }
    private var darkTint: Int { mix(hex, 0x120E0D, 0.84) }
    var received: Color { Color(light: 0xFFFFFF, dark: mix(darkTint, 0xFFFFFF, 0.1)) }
    /// For words on `tint`.
    var ink: Color { Color(light: mix(hex, 0x000000, 0.2), dark: mix(hex, 0xFFFFFF, 0.55)) }
}

enum Daytime {
    case morning, day, evening, night

    init(hour: Int) {
        self = switch hour {
        case 5...9: .morning
        case 10...15: .day
        case 16...18: .evening
        default: .night
        }
    }
    /// With dark colours it is always night.
    init(_ date: Date, _ scheme: ColorScheme) { self = scheme == .dark ? .night : .init(hour: Calendar.current.component(.hour, from: date)) }

    var hello: String {
        switch self {
        case .morning: "おはよう"
        case .day: "こんにちは"
        case .evening: "おかえり"
        case .night: "こんばんは"
        }
    }
    private var colors: (high: Int, low: Int, hill: Int, near: Int) {
        switch self {
        case .morning: (0xFFC4AE, 0xD7EDF4, 0x93BD94, 0x3F7257)
        case .day: (0x7CC7EF, 0xE2F5FB, 0x82C47F, 0x2F7A45)
        case .evening: (0xF2805F, 0xFFD7A0, 0xA65A72, 0x6E3B5E)
        case .night: (0x1F2350, 0x3E3470, 0x332C58, 0x1B1838)
        }
    }
    var high: Color { Color(hex: colors.high) }
    var low: Color { Color(hex: colors.low) }
    var hill: Color { Color(hex: colors.hill) }
    /// The ground in front. White can be read on it.
    var near: Color { Color(hex: colors.near) }
    var ink: Color { self == .night ? .white : Color(hex: 0x33202E) }
}

/// Gives its content the time of day, and again when that changes.
struct WithDaytime<Content: View>: View {
    @Environment(\.colorScheme) private var scheme
    @State private var now = Date.now
    @ViewBuilder let content: (Daytime) -> Content
    // Not a TimelineView: inside of one, a split view on iPhone does not open what was chosen.
    var body: some View {
        content(Daytime(now, scheme)).task {
            while (try? await Task.sleep(for: .seconds(60 - Date.now.timeIntervalSince1970.truncatingRemainder(dividingBy: 60)))) != nil { now = .now }
        }
    }
}

extension View {
    /// The background and the bar of a page with a list or a chat. `over`: the bar is part of this sky.
    func themed(_ look: Look, over time: Daytime? = nil) -> some View {
        modifier(ThemedPage(look: look, bar: time?.high ?? look.bar, scheme: time.map { $0 == .night ? .dark : .light } ?? look.barScheme))
    }

    /// The same for a page with cards on it. Those are white, so that a white page would hide them.
    @ViewBuilder func themedForm(_ look: Look) -> some View {
        if look.theme == .sunny || look.theme == .windows { themed(look) } else { self }
    }
}

private struct ThemedPage: ViewModifier {
    let look: Look, bar: Color?, scheme: ColorScheme?
    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .scrollContentBackground(.hidden)
            .background { Rectangle().fill(look.ground).ignoresSafeArea() }
            .toolbarBackground(bar.map { AnyShapeStyle($0) } ?? look.ground, for: .navigationBar)
            .toolbarBackgroundVisibility(bar == nil ? .automatic : .visible, for: .navigationBar)
            .toolbarColorScheme(scheme, for: .navigationBar)
        #else
        content.background { Rectangle().fill(look.ground).ignoresSafeArea() }
        #endif
    }
}

// MARK: The town

/// One house for each of the first chats, with light in the windows of those in `lit`. Nothing that is not also said in words.
struct Town: View {
    let lit: [Bool], time: Daytime

    private static let houses: [(x: Double, top: Double, wide: Double, tall: Double, wall: Int, roof: Int)] = [
        (22, 70, 34, 44, 0xF7E6D6, 0xC95B45), (74, 60, 40, 54, 0xFFF3E3, 0x7B4A6B), (132, 72, 32, 42, 0xF2CFAE, 0xA63F48),
        (180, 58, 36, 56, 0xFDF1E6, 0x3F6F73), (232, 70, 32, 44, 0xEECBB8, 0x8A4A3A)]

    var body: some View {
        Canvas { context, size in
            // It is drawn 280 by 90 and keeps its form: on a wide screen there are more houses.
            let scale = size.height / 90
            context.scaleBy(x: scale, y: scale)
            context.translateBy(x: 0, y: -30)
            for part in 0...Int(size.width / (280 * scale)) {
                if part > 0 { context.translateBy(x: 280, y: 0) }
                context.fill(Path {
                    $0.move(to: .init(x: 0, y: 62))
                    $0.addCurve(to: .init(x: 126, y: 54), control1: .init(x: 40, y: 28), control2: .init(x: 84, y: 32))
                    $0.addCurve(to: .init(x: 280, y: 62), control1: .init(x: 168, y: 76), control2: .init(x: 224, y: 20))
                    $0.addLine(to: .init(x: 281, y: 121))
                    $0.addLine(to: .init(x: 0, y: 121))
                }, with: .color(time.hill))
                for (index, house) in Self.houses.enumerated() {
                    context.fill(Path {
                        $0.move(to: .init(x: house.x - 5, y: house.top))
                        $0.addLine(to: .init(x: house.x + house.wide / 2, y: house.top - house.wide * 0.45))
                        $0.addLine(to: .init(x: house.x + house.wide + 5, y: house.top))
                    }, with: .color(Color(hex: house.roof)))
                    context.fill(Path(CGRect(x: house.x, y: house.top, width: house.wide, height: house.tall)), with: .color(Color(hex: house.wall)))
                    context.fill(Path(CGRect(x: house.x + house.wide * 0.72, y: house.top, width: house.wide * 0.28, height: house.tall)), with: .color(.black.opacity(0.13)))
                    let isLit = part == 0 && index < lit.count && lit[index]
                    for at in [0.18, 0.56] {
                        context.fill(Path(CGRect(x: house.x + house.wide * at, y: house.top + house.tall * 0.2, width: house.wide * 0.24, height: house.tall * 0.28)),
                                     with: .color(Color(hex: isLit ? 0xFFD873 : 0x3C2238)))
                    }
                }
                context.fill(Path {
                    $0.move(to: .init(x: 0, y: 104))
                    $0.addCurve(to: .init(x: 160, y: 104), control1: .init(x: 60, y: 92), control2: .init(x: 110, y: 108))
                    $0.addCurve(to: .init(x: 280, y: 104), control1: .init(x: 210, y: 100), control2: .init(x: 250, y: 96))
                    $0.addLine(to: .init(x: 281, y: 121))
                    $0.addLine(to: .init(x: 0, y: 121))
                }, with: .color(time.near))
            }
        }
        .accessibilityHidden(true)
    }
}

// MARK: How things come in

/// Which messages and reactions came while a chat was open, and when. Not what was only loaded, nor what was waiting before.
@MainActor final class Arrivals {
    private var began: [String: Date] = [:]
    private var waited: Set<String>?
    private var knownUntil: Int64?
    private var reactions: [String: (count: Int, began: Date?)] = [:]

    func look(at messages: [Message]?, waiting: [Outgoing], isCaughtUp: Bool) {
        if waited == nil { waited = Set(waiting.map(\.id)) }
        if let messages, knownUntil == nil || !isCaughtUp { knownUntil = messages.last?.seq ?? 0 }
    }

    func of(_ item: Outgoing) -> Date? {
        if waited?.contains(item.id) == true { return nil }
        return start(item.id)
    }

    /// What I sent goes on with the movement that began before it was out.
    func of(_ message: Message, me: String) -> Date? {
        if let known = began[message.clientId] { return known }
        guard let knownUntil, message.seq > knownUntil, message.senderId != me || message.answer != nil else { return nil }
        return start(message.clientId)
    }

    func ofReaction(to message: Message) -> Date? {
        let count = message.reactions.reduce(0) { $0 + $1.who.count }
        let before = reactions[message.id]
        if before?.count != count { reactions[message.id] = (count, before.map { $0.count < count } == true ? .now : nil) }
        return reactions[message.id]?.began
    }

    private func start(_ id: String) -> Date {
        if let known = began[id] { return known }
        began[id] = .now
        return .now
    }
}

/// Draws its content again and again for as long as something moves, and then no more.
private struct Moving<Content: View>: View {
    @Environment(\.accessibilityReduceMotion) private var isCalm
    let began: Date?, lasts: Double
    /// With the seconds since it began.
    @ViewBuilder let content: (Double) -> Content

    var body: some View {
        if let began, !isCalm {
            TimelineView(.explicit(stride(from: 0, through: lasts, by: 1.0 / 60).map { began.addingTimeInterval($0) } + [began.addingTimeInterval(lasts)])) {
                content(min(max($0.date.timeIntervalSince(began), 0), lasts))
            }
        } else { content(lasts) }
    }
}

/// The way a message comes in, which each theme has of its own.
struct Arriving<Content: View>: View {
    @Environment(\.theme) private var theme
    let began: Date?, mine: Bool
    @ViewBuilder let content: Content

    private static var lasts: Double { 1.2 }

    var body: some View {
        if let began {
            Moving(began: began, lasts: Self.lasts) { seconds in
                let now = seconds >= Self.lasts ? 1 : part(seconds), rest = 1 - now
                switch theme.theme {
                // Out of the text field, or in from the side.
                case .people:
                    content.scaleEffect(x: 1, y: mine ? 1 + 0.5 * max(rest, 0) : 1).rotationEffect(.degrees((mine ? 6 : -4) * rest)).offset(x: mine ? 0 : -240 * rest, y: mine ? 150 * rest : 0)
                // Swells up from its corner.
                case .sunny:
                    content.scaleEffect(0.2 + 0.8 * now, anchor: mine ? .bottomTrailing : .bottomLeading).opacity(min(now * 3, 1))
                case .windows:
                    content.offset(y: 46 * rest).opacity(now)
                        // A light that comes and goes.
                        .background(alignment: mine ? .trailing : .leading) {
                            RadialGradient(colors: [Color(hex: 0xFFE9A8).opacity(0.9 * sin(now * .pi)), .clear], center: .center, startRadius: 0, endRadius: 130)
                                .frame(width: 260, height: 260).offset(x: mine ? 65 : -65).allowsHitTesting(false)
                        }
                default:
                    content.offset(y: 14 * rest).opacity(now)
                }
            }
        } else { content }
    }

    private func part(_ seconds: Double) -> Double {
        switch theme.theme {
        case .people: Spring(response: 0.31, dampingRatio: 0.68).value(target: 1.0, time: seconds)
        case .sunny: Spring(response: 0.31, dampingRatio: 0.5).value(target: 1.0, time: seconds)
        case .windows: 1 - pow(1 - min(seconds, 1), 3)
        default: 1 - pow(1 - min(seconds / 0.22, 1), 3)
        }
    }
}

/// Something happens where a reaction is added.
struct Reacting<Content: View>: View {
    @Environment(\.theme) private var theme
    let began: Date?
    @ViewBuilder let content: Content

    private static var lasts: Double { 1.8 }
    private static var confetti: [Int] { [0x7A4BC8, 0xF5B52E, 0x14796A, 0xE2452F, 0x2568C8] }

    var body: some View {
        if let began {
            Moving(began: began, lasts: Self.lasts) { seconds in
                let isOver = seconds >= Self.lasts
                switch theme.theme {
                case .people:
                    let now = isOver ? 1 : 1 - pow(1 - min(seconds / 0.65, 1), 3)
                    content.scaleEffect(1 + 1.6 * max(1 - now * 4, 0), anchor: .leading).overlay(alignment: .leading) {
                        if now < 1 {
                            ZStack {
                                ForEach(0..<16, id: \.self) { index in
                                    let angle = Double(index) / 16 * 2 * .pi
                                    Rectangle().fill(Color(hex: Self.confetti[index % 5])).frame(width: 10, height: 10).rotationEffect(.degrees(220 * now))
                                        .offset(x: cos(angle) * 84 * now, y: sin(angle) * 64 * now).opacity(1 - now)
                                }
                            }
                            .frame(width: 48, height: 0).allowsHitTesting(false).accessibilityHidden(true)
                        }
                    }
                case .sunny:
                    let now = isOver ? 1 : Spring(response: 0.31, dampingRatio: 0.45).value(target: 1.0, time: seconds)
                    content.scaleEffect(isOver ? 1 : 0.3 + 0.7 * now + 1.1 * sin(min(max(now, 0), 1) * .pi), anchor: .leading)
                case .windows:
                    content.opacity(isOver ? 1 : min(seconds * 3, 1)).overlay(alignment: .bottomLeading) {
                        ZStack(alignment: .bottomLeading) {
                            ForEach(0..<9, id: \.self) { index in
                                // One after the other.
                                let own = min(max((seconds - Double(index) * 0.07) / 1.2, 0), 1)
                                Circle().fill(Color(hex: 0xFFD873)).frame(width: 7, height: 7)
                                    .offset(x: 5 + Double(index) * 15 + Double(index % 3 - 1) * 14 * own, y: -Double(110 + index % 4 * 24) * own).opacity(own > 0 ? 1 - own : 0)
                            }
                        }
                        .frame(width: 0, height: 0, alignment: .bottomLeading).allowsHitTesting(false).accessibilityHidden(true)
                    }
                default:
                    content.scaleEffect(isOver ? 1 : 0.4 + 0.6 * Spring(response: 0.2, dampingRatio: 0.6).value(target: 1.0, time: seconds), anchor: .leading)
                }
            }
        } else { content }
    }
}

// MARK: Choosing

/// A chat in small, to choose a theme by.
struct ThemeSample: View {
    @Environment(\.colorScheme) private var scheme
    let theme: Theme

    var body: some View {
        let look = theme == .windows ? Look(theme, sky: scheme == .dark ? .night : .evening) : Look(theme)
        VStack(spacing: 5) {
            switch theme {
            // Three people.
            case .people: HStack(spacing: 0) { ForEach([0xCF3E28, 0x7A4BC8, 0x2568C8], id: \.self) { Color(hex: $0) } }.frame(height: 12)
            case .sunny: (look.bar ?? .clear).frame(height: 12)
            default: Color.clear.frame(height: 4)
            }
            Capsule().fill(theme == .people ? Color(light: 0xFFFFFF, dark: 0x3A2C29) : look.received).frame(width: 40, height: 11).frame(maxWidth: .infinity, alignment: .leading).padding(.leading, 7)
            Capsule().fill(look.bubble).frame(width: 34, height: 11).frame(maxWidth: .infinity, alignment: .trailing).padding(.trailing, 7)
            Spacer(minLength: 0)
        }
        .frame(width: 84, height: 56)
        .background(theme == .people ? AnyShapeStyle(Color(light: 0xF9E5E2, dark: 0x301611)) : look.ground)
        .clipShape(.rect(cornerRadius: 12))
        .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(.quaternary) }
        .accessibilityHidden(true)
    }
}

private func mix(_ from: Int, _ to: Int, _ part: Double) -> Int {
    [16, 8, 0].reduce(0) { sum, shift in
        let (a, b) = (Double(from >> shift & 0xFF), Double(to >> shift & 0xFF))
        return sum | Int((a + (b - a) * part).rounded()) << shift
    }
}

extension Color {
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
