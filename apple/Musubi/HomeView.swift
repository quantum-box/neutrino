import SwiftUI

struct HomeView: View {
    @Environment(Store.self) private var store
    @Environment(\.scenePhase) private var phase
    @State private var selection: String?
    @State private var tab = Part.talk
    private let reminders = Reminders.Taps.shared
    #if os(macOS)
    @State private var active = NSApplication.shared.isActive
    #else
    private var active: Bool { phase == .active }
    #endif

    /// The chat being looked at. Nothing is marked read while another app is in front.
    private var visibleRoom: String? { !active ? nil : tab == .talk ? selection : tab == .secretary ? store.desk?.id : nil }

    enum Part { case talk, plans, secretary }

    var body: some View {
        TabView(selection: $tab) {
            Tab("トーク", systemImage: "message", value: Part.talk) { TalkView(selection: $selection) }
            Tab("予定", systemImage: "calendar", value: Part.plans) {
                PlansView { selection = $0; tab = .talk }
            }
            Tab("秘書", systemImage: "text.bubble", value: Part.secretary) {
                SecretaryView { selection = $0; tab = .talk }
            }
        }
        .onChange(of: store.openedInvite) { _, code in if code != nil { tab = .talk } }
        .onChange(of: store.openedCode) { _, code in if code != nil { tab = .talk } }
        .onChange(of: reminders.opened, initial: true) { _, room in
            guard let room else { return }
            // One about a task belongs to no chat.
            if room.isEmpty { tab = .plans } else { (selection, tab) = (room, .talk) }
            reminders.opened = nil
        }
        #if os(iOS)
        .onChange(of: phase, initial: true) { StickerSet.isAway = phase == .background }
        #endif
        .sheet(isPresented: .init(get: { reminders.openedStickers != nil }, set: { if !$0 { reminders.openedStickers = nil } })) {
            NavigationStack {
                Group {
                    if let order = reminders.openedStickers, store.maker.isTalk(order) || store.maker.set == nil && !store.maker.turns.isEmpty {
                        StickerMakerPage(send: nil) { reminders.openedStickers = nil }
                    } else if let made = store.maker.set { StickerSetPage(set: made) { reminders.openedStickers = nil } }
                    else { ContentUnavailableView("作っているスタンプはありません", systemImage: "face.smiling", description: Text("できたスタンプは、トークのスタンプの画面にあります。")) }
                }
                .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { reminders.openedStickers = nil } } }
            }
            .frame(minWidth: 340, minHeight: 420)
        }
        .onChange(of: visibleRoom, initial: true) {
            store.open(visibleRoom)
            reminders.looking = visibleRoom
        }
        .onChange(of: active) { store.saveNow() }
        #if os(macOS)
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in active = true }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didResignActiveNotification)) { _ in active = false }
        .onDisappear { store.open(nil) }
        #endif
        // iOS suspends the app in the background, so reconnect on return.
        .onChange(of: active) { if active { Reminders.again() } }
        // It does not during a call: see Calls.
        .onChange(of: phase == .background, initial: true) { _, isAway in Connection.want(.screen, !isAway, store) }
        .onDisappear { Connection.want(.screen, false, store) }
        .modifier(WithCalls())
        .sheet(isPresented: .init(get: { store.codeToKeep != nil && !store.accountIsOpen }, set: { _ in })) { KeepCodeView().modifier(IntruderWarning()) }
        .sheet(isPresented: .init(get: { !store.oldDevices.isEmpty && store.codeToKeep == nil && !store.accountIsOpen }, set: { _ in })) { OldDevicesView().modifier(IntruderWarning()) }
        .modifier(IntruderWarning(isSheet: false))
        .alert("うまくいきませんでした", isPresented: .init(get: { store.error != nil }, set: { if !$0 { store.error = nil } })) {
            Button("OK") {}
        } message: { Text(store.error ?? "") }
    }
}

private struct TalkView: View {
    @Environment(\.theme) private var theme
    @Environment(Store.self) private var store
    @Binding var selection: String?
    @State private var sheet: Sheet?
    @State private var search = ""
    /// What was said with these words, and what that was the answer to.
    @State private var hits: [Hit] = []
    @State private var searched = ""
    /// Short breaks pass by themselves. A longer one is for the person to look into.
    @State private var isCutOff = false

    enum Sheet: Hashable, Identifiable {
        case friend, group, account, devices, invite(Invite.Code), opened(OpenedCode)
        var id: Self { self }
    }

    private var me: String { store.me?.id ?? "" }
    private var rooms: [Room] {
        store.rooms.filter { !$0.isSecretary && (search.isEmpty || $0.name(for: me).localizedStandardContains(search)) }
    }

    var body: some View {
        if theme.theme == .windows { WithDaytime { page($0) } } else { page(nil) }
    }

    /// `time`: where there is a town above the list.
    private func page(_ time: Daytime?) -> some View {
        NavigationSplitView {
            List(selection: $selection) {
                if let time, search.isEmpty {
                    // One house for each chat.
                    Town(lit: rooms.isEmpty ? [false, true] : rooms.map { $0.unread > 0 }, time: time).frame(height: 96)
                        .background(LinearGradient(colors: [time.high, time.low], startPoint: .top, endPoint: .bottom))
                        .listRowInsets(EdgeInsets()).listRowSeparator(.hidden).listRowBackground(Color.clear).selectionDisabled()
                }
                if search.isEmpty {
                    if isCutOff {
                        Label("サーバーにつながりません。通信状況を確認してください。書いたメッセージは、つながってから送ります。", systemImage: "wifi.slash")
                            .font(.callout).fixedSize(horizontal: false, vertical: true).padding(.vertical, 4).selectionDisabled()
                    }
                    RestartNotice().selectionDisabled()
                    LeavingNotice().selectionDisabled()
                    LedgerNotice().selectionDisabled()
                    HistoryNotice().selectionDisabled()
                    if let device = arrival {
                        Section {
                            VStack(alignment: .leading, spacing: 8) {
                                Label("新しい\(device.name)がログインを待っています", systemImage: "iphone.badge.exclamationmark").font(.headline)
                                Text("自分の端末なら、画面の QR コードを読み取って追加してください。覚えがなければ、何もしないでください。").font(.callout)
                                Button("端末を追加") { sheet = .devices }.buttonStyle(.bordered)
                            }
                            .padding(.vertical, 4)
                        }
                        .selectionDisabled()
                    }
                }
                if !store.requests.isEmpty || !store.joined.isEmpty, search.isEmpty {
                    if !store.requests.isEmpty {
                        Section("友だち申請") { ForEach(store.requests) { RequestRow(user: $0).selectionDisabled() } }
                    }
                    if !store.joined.isEmpty {
                        Section("あなたの招待で友だちになった人") {
                            ForEach(store.joined) { user in
                                JoinedRow(user: user) { selection = store.directRoom(with: user.id)?.id }.selectionDisabled()
                            }
                        }
                    }
                    Section("トーク") { rows }
                } else if !hits.isEmpty {
                    if !rooms.isEmpty { Section("トーク") { rows } }
                    Section("メッセージ") {
                        ForEach(hits) { hit in
                            Button { (store.jump, selection) = (.init(room: hit.roomId, seq: hit.seq), hit.roomId) } label: { HitRow(hit: hit, me: me) }
                                .buttonStyle(.plain).selectionDisabled()
                        }
                    }
                } else {
                    rows
                }
            }
            .listStyle(.plain)
            .themed(theme, over: time)
            #if os(iOS)
            // A bar with a colour of its own covers a large title below it.
            .toolbarTitleDisplayMode(time == nil && theme.bar == nil ? .automatic : .inlineLarge)
            #endif
            .overlay { empty }
            .searchable(text: $search, prompt: "検索")
            .task(id: store.online ? nil : store.brokenAt) {
                isCutOff = false
                guard !store.online, (try? await Task.sleep(for: .seconds(10 + store.brokenAt.timeIntervalSinceNow))) != nil else { return }
                isCutOff = true
            }
            .task(id: search) {
                let words = search.trimmingCharacters(in: .whitespaces)
                if words.isEmpty { hits = [] } else {
                    // Not for every letter.
                    try? await Task.sleep(for: .milliseconds(200))
                    guard !Task.isCancelled else { return }
                    let found = await store.search(words)
                    guard !Task.isCancelled else { return }
                    hits = found
                }
                searched = search
            }
            .navigationTitle(!store.online ? "接続中…" : store.catchingUp ? "受信中…" : time?.hello ?? "トーク")
            .navigationSplitViewColumnWidth(min: 280, ideal: 340)
            .toolbar {
                ToolbarItem {
                    Button("アカウント", systemImage: "person.crop.circle") { sheet = .account }
                }
                ToolbarItem(placement: .primaryAction) {
                    Menu("新しいトーク", systemImage: "square.and.pencil") {
                        Button("友だちを追加", systemImage: "person.badge.plus") { sheet = .friend }
                        Button("グループを作成", systemImage: "person.2") { sheet = .group }
                            .disabled(store.friends.allSatisfy(\.isBot))
                    }
                }
            }
        } detail: {
            if let selection, let room = store.room(selection) {
                ChatView(room: room, open: { self.selection = $0 }).id(room.id).modifier(InRoom(room: room))
            } else {
                ContentUnavailableView("トークを選択", systemImage: "message")
            }
        }
        .sheet(item: $sheet) { sheet in
            Group {
                switch sheet {
                case .friend: AddFriendView { selection = $0 }
                case .invite(let code): InviteView(code: code) { selection = $0 }
                case .group: NewGroupView { selection = $0 }
                case .account: AccountView()
                case .devices:
                    NavigationStack {
                        AddDeviceView().toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { self.sheet = nil } } }
                    }
                    .frame(minWidth: 340, minHeight: 420)
                case .opened(let code):
                    NavigationStack {
                        Group {
                            switch code {
                            case .device(let key): AddDeviceView(opened: key)
                            case .bot(let code): AddBotView(opened: code)
                            }
                        }
                        .toolbar { ToolbarItem(placement: .cancellationAction) { Button("閉じる") { self.sheet = nil } } }
                    }
                    .frame(minWidth: 340, minHeight: 420)
                    // Another code while this one is open starts afresh.
                    .id(code)
                    .onDisappear { if store.openedCode == code { store.openedCode = nil } }
                }
            }
            .modifier(IntruderWarning())
        }
        .onChange(of: store.openedInvite, initial: true) { _, code in
            if let code { sheet = .invite(code) }
        }
        .onChange(of: store.openedCode, initial: true) { _, code in
            if let code { sheet = .opened(code) }
        }
    }

    /// A device that signed in within the last hour and is not let in yet.
    private var arrival: MyKeys.Device? {
        store.keys?.devices.last { !$0.active && $0.added > .now.addingTimeInterval(-3600) && $0.key != store.keys?.restart?.device }
    }

    private var rows: some View {
        ForEach(rooms) { RoomRow(room: $0, me: me).tag($0.id) }
    }

    /// What whoever has just come sees first.
    private var beginning: some View {
        let (title, text) = switch theme.theme {
        case .people: ("だれと話す？", "友だちが増えるほど、\n画面に色が増えます。")
        case .sunny: ("最初のひとりを呼ぼう", "QR コードを見せるか、\nリンクを送るだけです。")
        default: ("あなたの窓に、\n灯りがつきました", "友だちが来ると、\nとなりの窓もともります。")
        }
        let words = VStack(spacing: 12) {
            Text(title).font(theme.font(.title2, bold: true)).foregroundStyle(theme.ink).accessibilityAddTraits(.isHeader)
            Text(text).font(theme.font(.body)).lineSpacing(theme.lineSpacing).foregroundStyle(theme.quiet)
            Button("友だちを追加") { sheet = .friend }.buttonStyle(.borderedProminent).controlSize(.large).tint(theme.fill).padding(.top, 4)
        }
        .multilineTextAlignment(.center)
        // At large text sizes there is no room for the picture.
        return ViewThatFits(in: .vertical) {
            if theme.theme != .windows {
                VStack(spacing: 24) {
                    Image(theme.theme == .people ? "empty_people" : "empty_sunny").resizable().scaledToFit().frame(width: 240).accessibilityHidden(true)
                    words
                }
            }
            words
        }
        .padding(24)
        // Below the town.
        .padding(.top, theme.theme == .windows ? 96 : 0)
    }

    @ViewBuilder private var empty: some View {
        if rooms.isEmpty, hits.isEmpty, store.loaded {
            if !search.isEmpty {
                if searched == search { ContentUnavailableView.search(text: search) }
            } else if store.requests.isEmpty, !theme.theme.isPlain {
                beginning
            } else if store.requests.isEmpty {
                ContentUnavailableView {
                    Label("トークはまだありません", systemImage: "message")
                } description: {
                    Text("友だちを追加すると、ここに表示されます。")
                } actions: {
                    Button("友だちを追加") { sheet = .friend }.buttonStyle(.borderedProminent).tint(theme.fill)
                }
            }
        }
    }
}

/// Something that was said. A tap goes there.
private struct HitRow: View {
    @Environment(Store.self) private var store
    let hit: Hit
    let me: String

    var body: some View {
        if let room = store.room(hit.roomId) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline) {
                    Text(room.name(for: me)).font(.subheadline.weight(.semibold)).lineLimit(1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Text(hit.date.short).font(.subheadline).foregroundStyle(.secondary)
                }
                Text((hit.senderId == me ? "自分：" : room.kind == "group" ? "\(store.user(hit.senderId).name)：" : "") + hit.body)
                    .font(.subheadline).foregroundStyle(.secondary).lineLimit(2)
            }
            .contentShape(.rect)
            .accessibilityElement(children: .combine)
        }
    }
}

private struct RoomRow: View {
    @Environment(\.theme) private var theme
    @Environment(Store.self) private var store
    @Environment(\.dynamicTypeSize) private var typeSize
    let room: Room
    let me: String

    var body: some View {
        // At the largest text sizes the words need the whole width.
        let large = typeSize.isAccessibilitySize
        let line = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2)) : AnyLayout(HStackLayout(alignment: .firstTextBaseline))
        HStack(spacing: 12) {
            if !large {
                Avatar(name: room.name(for: me), symbol: room.kind == "group" ? "person.2.fill" : nil, id: Tone.key(room, me: me), base: theme.theme.isPlain ? 46 : 50, isLit: isLit)
            }
            VStack(alignment: .leading, spacing: 2) {
                line {
                    Text(room.name(for: me)).font(theme.font(.headline)).foregroundStyle(isLit ? .white : theme.ink).lineLimit(large ? 2 : 1)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if room.muted == true {
                        Image(systemName: "bell.slash.fill").font(.footnote).foregroundStyle(quiet).accessibilityLabel("通知オフ")
                    }
                    if let date = room.lastMessage?.date {
                        Text(date.short).font(.subheadline).foregroundStyle(quiet)
                    }
                }
                HStack(alignment: .top) {
                    Text(preview).font(theme.font(.subheadline)).lineSpacing(theme.lineSpacing).foregroundStyle(quiet).lineLimit(2)
                    Spacer()
                    if isInvited {
                        Image(systemName: "envelope.badge.fill").foregroundStyle(isLit ? .white : theme.accent).accessibilityHidden(true)
                    } else if room.unread > 0 {
                        Text(room.unread > 99 ? "99+" : "\(room.unread)")
                            .font(.footnote.bold()).foregroundStyle(isLit ? Color(hex: 0x1F1715) : .white)
                            .padding(.horizontal, 7).padding(.vertical, 2)
                            .background(isLit ? .white : theme.fill, in: .capsule)
                            .accessibilityLabel("未読 \(room.unread)件")
                    }
                }
            }
            .alignmentGuide(.listRowSeparatorLeading) { $0[.leading] }
        }
        .padding(.vertical, theme.theme == .sunny ? 8 : isLit ? 10 : 4)
        #if os(iOS)
        .padding(.horizontal, theme.theme == .sunny ? 8 : 0)
        .listRowSeparator(theme.theme.isPlain ? .automatic : .hidden)
        .listRowBackground(behind)
        #endif
    }

    /// In their colour, until it is read. On a Mac the row that is open has a colour of its own.
    private var isLit: Bool {
        #if os(iOS)
        theme.theme == .people && room.unread > 0
        #else
        false
        #endif
    }
    private var quiet: Color { isLit ? .white : theme.quiet }

    @ViewBuilder private var behind: some View {
        if isLit { Tone(of: room, me: me).strong }
        // A card each.
        else if theme.theme == .sunny { RoundedRectangle(cornerRadius: 24).fill(.received).padding(.horizontal, 12).padding(.vertical, 4) }
        else { Color.clear }
    }

    private var isInvited: Bool { if case .invited = store.stop(in: room) { true } else { false } }

    private var preview: String {
        if let draft = store.drafts[room.id], !draft.isEmpty { return "下書き：\(draft)" }
        if let waiting = store.outgoing.last(where: { $0.roomId == room.id }) { return (waiting.held ? "未送信：" : "送信待ち：") + waiting.words }
        if isInvited { return "招待が届いています" }
        if case .another = store.stop(in: room) { return "この端末では、まだ使えません" }
        return room.lastMessage.map { store.text(of: $0, in: room) } ?? "まだメッセージはありません"
    }
}

private struct RequestRow: View {
    @Environment(\.theme) private var theme
    @Environment(Store.self) private var store
    @State private var asking = false
    let user: User

    var body: some View {
        let anew = store.isAnew(user)
        PersonRow(user: user, note: anew ? "前と同じ ID の、新しいアカウントです。電話などで、本人に確かめてから承認してください。" : nil) {
            Button("承認") { if anew { asking = true } else { Task { await store.accept(user) } } }.buttonStyle(.borderedProminent).tint(theme.fill)
                .accessibilityLabel("\(user.name)さんを承認")
                .confirmationDialog("\(user.name)さん本人と話して確かめましたか？", isPresented: $asking, titleVisibility: .visible) {
                    Button("確かめたので承認する") { Task { await store.accept(user) } }
                } message: { Text("名前と ID は、別の人でも同じにできます。このアプリのメッセージではなく、電話や対面で確かめてください。") }
            Menu("\(user.name)さんのその他の操作", systemImage: "ellipsis") {
                Button("申請を断る", role: .destructive) { Task { await store.attempt { try await store.remove(user) } } }
            }
        }
    }
}

/// Tells me who used my invite, with a way to undo it.
private struct JoinedRow: View {
    @Environment(Store.self) private var store
    let user: User
    let open: () -> Void

    var body: some View {
        PersonRow(user: user) {
            Button("開く") {
                open()
                Task { await store.seen(user) }
            }
            .accessibilityLabel("\(user.name)さんとのトークを開く")
            .buttonStyle(.bordered)
            Menu("\(user.name)さんのその他の操作", systemImage: "ellipsis") {
                Button("このお知らせを消す") { Task { await store.seen(user) } }
                Button("友だちから外す", role: .destructive) { Task { await store.attempt { try await store.remove(user) } } }
            }
        }
    }
}

private struct PersonRow<Actions: View>: View {
    @Environment(\.dynamicTypeSize) private var typeSize
    let user: User
    var note: String?
    @ViewBuilder let actions: Actions

    var body: some View {
        let large = typeSize.isAccessibilitySize
        let line = large ? AnyLayout(VStackLayout(alignment: .leading, spacing: 8)) : AnyLayout(HStackLayout(spacing: 12))
        line {
            if !large { Avatar(name: user.name, id: user.id) }
            VStack(alignment: .leading) {
                Text(user.name).font(.headline)
                Text("@\(user.handle)").font(.subheadline).foregroundStyle(.secondary)
                if let note { Text(note).font(.footnote).fixedSize(horizontal: false, vertical: true) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            HStack { actions }.menuStyle(IconMenu())
        }
    }
}

private struct IconMenu: MenuStyle {
    func makeBody(configuration: Configuration) -> some View {
        Menu(configuration).labelStyle(.iconOnly).buttonStyle(.borderless).frame(minWidth: 44, minHeight: 44)
    }
}

struct Avatar: View {
    var name: String?
    var symbol: String?
    /// Whose colour.
    var id: String?
    var base = 46.0
    /// On a row in the same colour.
    var isLit = false
    @Environment(\.theme) private var theme
    @ScaledMetric(relativeTo: .headline) private var scale = 1.0
    private var size: Double { base * min(scale, 1.4) }

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: size * (theme.theme == .people ? 0.3 : 0.5)).fill(isLit ? Tone(of: id ?? name ?? "").deep : Tone(of: id ?? name ?? "").strong)
            if let symbol { Image(systemName: symbol) } else { Text(String(name?.prefix(1) ?? "")).font(.system(size: size * 0.43, weight: .bold)) }
        }
        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
        .foregroundStyle(.white)
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}
