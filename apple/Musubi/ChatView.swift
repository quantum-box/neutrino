import PhotosUI
import SwiftUI

struct ChatView: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var width
    #endif
    let room: Room
    let open: (String) -> Void

    @State private var sheet: Sheet?
    @State private var deleting = false
    @State private var parting = false
    @State private var choosing = false
    @State private var chosen: [PhotosPickerItem] = []
    @State private var opened: Message?
    @State private var position = ScrollPosition(edge: .bottom)
    @State private var isAtEnd = true
    /// Where to go next.
    @State private var target: Target?
    @State private var unsending: Message?
    /// The one that somebody asked to see.
    @State private var found: Int64?
    /// Where what I had not read begins. It stays while the chat is open.
    @State private var firstNew: Int64?
    @State private var readBefore: Int64?
    @State private var hasLooked = false
    @FocusState private var focused: Bool
    @State private var arrivals = Arrivals()
    /// How often something was sent or reacted to, which the phone answers with a tap.
    @State private var taps = 0

    private struct Target: Equatable { let id: String, anchor: UnitPoint, asked = UUID() }

    enum Sheet: Hashable, Identifiable {
        case members, report, stickers, poll(String), plan(String), change(Card), assist(AssistSheet.What)
        var id: Self { self }
    }

    private var me: String { store.me?.id ?? "" }
    private var bot: User? { room.isSecretary ? nil : room.members.first(where: \.isBot) }
    private var friend: User? { room.kind == "direct" ? store.friends.first { friend in !friend.isBot && room.members.contains { $0.id == friend.id } } : nil }
    private var messages: [Message] {
        // Between two people, who is there goes without saying.
        (store.messages[room.id] ?? []).filter { room.kind == "group" || !["people", "added"].contains($0.kind) }
    }
    private var text: Binding<String> {
        .init(get: { store.drafts[room.id] ?? "" }, set: { store.drafts[room.id] = $0 })
    }
    private var trimmed: String { text.wrappedValue.trimmingCharacters(in: .whitespacesAndNewlines) }
    /// The last message of mine that someone has read. Only that one says so.
    private var lastRead: Int64? {
        messages.last { $0.isSaid && $0.senderId == me && readers(of: $0) > 0 }?.seq
    }

    private var talk: some View {
        ScrollViewReader { list in
            scroll.onChange(of: target) { if let target { list.scrollTo(target.id, anchor: target.anchor) } }
        }
    }

    private var scroll: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                if room.isSecretary, messages.isEmpty, !store.outgoing.contains(where: { $0.roomId == room.id }) {
                    ContentUnavailableView("何を手伝いましょうか", systemImage: "text.bubble", description: Text("例えば「土曜の10時に歯医者」「母への返信を考えて」のように書いてください。"))
                        .padding(.top, 40)
                }
                if store.hasEarlier.contains(room.id) {
                    Button("以前のメッセージを表示") { store.showEarlier(room.id) }.padding().tint(theme.sky?.ink ?? theme.accent)
                }
                let lastRead = lastRead
                // A row may be drawn once more after its chat was emptied, so it keeps what it needs.
                let messages = messages
                let _ = arrivals.look(at: store.messages[room.id], waiting: store.outgoing.filter { $0.roomId == room.id }, isCaughtUp: store.isCaughtUp)
                ForEach(Array(messages.enumerated()), id: \.element.id) { index, message in
                    Arriving(began: arrivals.of(message, me: me), mine: message.senderId == me && message.answer == nil) {
                        row(message, after: index > 0 ? messages[index - 1] : nil, showsRead: message.seq == lastRead)
                    }
                }
                ForEach(store.outgoing.filter { $0.roomId == room.id }) { item in
                    Arriving(began: arrivals.of(item), mine: true) { pending(item) }
                }
                ForEach(store.photos.filter { $0.roomId == room.id }) { SendingPhotoBubble(item: $0) }
                if let who = store.typing[room.id]?.user {
                    Text("\(store.user(who).name)さんが入力中…")
                        .font(.footnote).foregroundStyle(theme.quiet)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10)
                }
                if room.isSecretary, store.thinking != nil {
                    Text("考えています…").font(.footnote).foregroundStyle(theme.quiet)
                        .frame(maxWidth: .infinity, alignment: .leading).padding(.top, 10)
                }
            }
            .padding(.horizontal, 16).padding(.vertical, 10)
            .foregroundStyle(theme.ink, theme.quiet)
        }
        .sensoryFeedback(.impact(weight: .light), trigger: taps)
        .defaultScrollAnchor(.bottom)
        .scrollPosition($position)
        .onScrollGeometryChange(for: Bool.self) { $0.bounds.maxY - $0.contentInsets.bottom > $0.contentSize.height - 20 } action: { isAtEnd = $1 }
        // Rows of different heights and a long draft leave the anchor short of the end.
        .task {
            readBefore = store.room(room.id)?.reads[me] ?? 0
            try? await Task.sleep(for: .milliseconds(50))
            if store.jump?.room == room.id { return jump() }
            lookForNew()
            // Both at once would end at the bottom.
            if target == nil { position.scrollTo(edge: .bottom) }
            // While the page still slides in, now and then that is lost.
            try? await Task.sleep(for: .milliseconds(600))
            guard !isAtEnd, target == nil, !position.isPositionedByUser, !Task.isCancelled, let last = messages.last else { return }
            target = Target(id: last.id, anchor: .bottom)
            // Only from the edge itself does it go along with what comes next.
            try? await Task.sleep(for: .milliseconds(100))
            if !position.isPositionedByUser, !Task.isCancelled { position.scrollTo(edge: .bottom) }
        }
        .onChange(of: store.jump) { jump() }
        .onChange(of: messages.last?.seq) { lookForNew() }
        .onChange(of: store.isCaughtUp) { lookForNew() }
        .onChange(of: store.replying[room.id]?.id) { _, id in
            guard let id else { return }
            focused = true
            // The keyboard must not cover what is being answered.
            Task {
                try? await Task.sleep(for: .milliseconds(400))
                if store.replying[room.id]?.id == id { withAnimation { target = Target(id: id, anchor: .bottom) } }
            }
        }
        // Go to what I just sent, even from further up.
        .onChange(of: store.outgoing.last { $0.roomId == room.id }?.id) { _, id in if id != nil { toBottom() } }
        .onChange(of: store.photos.last { $0.roomId == room.id }?.id) { _, id in if id != nil { toBottom() } }
        .onChange(of: messages.last?.seq) { if messages.last?.senderId == me { toBottom() } }
        #if os(iOS)
        .scrollDismissesKeyboard(.interactively)
        .navigationBarTitleDisplayMode(.inline)
        // A chat opened from the list fills the screen, as in Messages.
        .toolbar(width == .compact && !room.isSecretary ? .hidden : .automatic, for: .tabBar)
        #endif
        .bottomBar {
            VStack(spacing: 0) {
                // A light in the window while somebody is there, and after they spoke last. Makes way for the keyboard.
                if let sky = theme.sky, !focused {
                    Town(lit: [store.typing[room.id] != nil || room.lastMessage.map { $0.senderId != me } == true], time: sky).frame(height: 64)
                }
                Group {
                    if let stop = store.stop(in: room) { StopNotice(room: room, stop: stop) } else {
                        VStack(spacing: 0) {
                            if bot != nil {
                                Text("人ではなくボットです。ここに書いたことは、ボットを動かしている人が読めます。")
                                    .font(.footnote).foregroundStyle(theme.sky == nil ? theme.quiet : .white).multilineTextAlignment(.center)
                                    .padding(.horizontal, 16).padding(.top, 8)
                            }
                            composer
                        }
                    }
                }
                .background { if let sky = theme.sky { sky.near.ignoresSafeArea(edges: .bottom) } }
            }
        }
    }

    // Apart from the rest: all in one is too much for the compiler.
    var body: some View {
        talk
        .navigationTitle(room.name(for: me))
        .toolbar {
            if room.kind == "group" {
                ToolbarItem(placement: .primaryAction) { Button("メンバー", systemImage: "person.2") { sheet = .members } }
            } else if room.isSecretary {
                ToolbarItem(placement: .primaryAction) {
                    Menu("その他", systemImage: "ellipsis") {
                        Button("秘書を使うのをやめる", systemImage: "hand.raised") { store.aiAllowed = false }
                    }
                }
            } else if room.kind == "direct" {
                ToolbarItemGroup(placement: .primaryAction) { CallButtons(room: room) }
                ToolbarItem(placement: .primaryAction) {
                    Menu("その他", systemImage: "ellipsis") {
                        #if os(iOS)
                        MuteButton(room: room)
                        #endif
                        if let bot {
                            if store.bots.contains(bot) { Button("このボットを削除", systemImage: "trash", role: .destructive) { deleting = true } }
                        } else {
                            Button("通報", systemImage: "exclamationmark.bubble") { sheet = .report }
                            if friend != nil { Button("友だちから外す", systemImage: "person.badge.minus", role: .destructive) { parting = true } }
                        }
                    }
                }
            }
        }
        .photosPicker(isPresented: $choosing, selection: $chosen, maxSelectionCount: 10, selectionBehavior: .ordered, matching: .images)
        .onChange(of: chosen) { _, items in
            guard !items.isEmpty else { return }
            chosen = []
            Task { await send(items) }
        }
        #if os(iOS)
        .fullScreenCover(item: $opened) { message in if let photo = message.photo { PhotoPage(message: message, photo: photo) } }
        #else
        .sheet(item: $opened) { message in if let photo = message.photo { PhotoPage(message: message, photo: photo) } }
        #endif
        .alert("送信を取り消しますか？", isPresented: .init(get: { unsending != nil }, set: { if !$0 { unsending = nil } }), presenting: unsending) { message in
            Button("取り消す", role: .destructive) { Task { await store.unsend(message) } }
            Button("やめる", role: .cancel) {}
        } message: { _ in Text("相手の画面からも消え、取り消したことが表示されます。もう読まれたり、コピーされたりしているかもしれません。") }
        .modifier(DeleteBot(bot: deleting ? bot : nil) { deleting = false })
        .modifier(Unfriend(friend: friend, isAsking: $parting))
        // Makes way for an invite opened from outside the app.
        .onChange(of: store.openedInvite) { _, code in if code != nil { (sheet, opened) = (nil, nil) } }
        .onChange(of: store.openedCode) { _, code in if code != nil { (sheet, opened) = (nil, nil) } }
        .sheet(item: $sheet) { sheet in
            Group {
                switch sheet {
                case .members: MembersView(room: store.room(room.id) ?? room, open: open)
                case .report: ReportView(room: room)
                case .stickers: StickerPicker(room: room.id)
                case .assist(let what): AssistSheet(what: what, room: room) { text.wrappedValue += (trimmed.isEmpty ? "" : "\n") + $0 }
                case .poll(let title): PollSheet(room: room.id, title: title)
                case .plan(let title): PlanSheet(room: room.id, card: nil, title: title)
                case .change(let card): PlanSheet(room: room.id, card: card, title: card.title)
                }
            }
            .modifier(IntruderWarning())
        }
    }

    private func toBottom() {
        withAnimation { position.scrollTo(edge: .bottom) }
    }

    private func jump() {
        guard let jump = store.jump, jump.room == room.id, store.messages[room.id] != nil else { return }
        (store.jump, hasLooked) = (nil, true)
        show(jump.seq)
    }

    private func show(_ seq: Int64) {
        guard store.reach(seq, in: room.id), let id = messages.first(where: { $0.seq == seq })?.id else { return }
        Task {
            // The rows before it may only just have come.
            try? await Task.sleep(for: .milliseconds(50))
            target = Target(id: id, anchor: .center)
            withAnimation { found = seq }
            try? await Task.sleep(for: .milliseconds(1600))
            if found == seq { withAnimation { found = nil } }
        }
    }

    private func lookForNew() {
        guard !hasLooked, !room.isSecretary, let readBefore, store.messages[room.id] != nil else { return }
        let first = messages.first { $0.seq > readBefore && $0.isSaid && $0.senderId != me }
        let isNew = first != nil && firstNew == nil
        firstNew = first?.seq
        // More may still come from while the app was closed.
        if store.isCaughtUp { hasLooked = true }
        if isNew, let first { target = Target(id: first.id, anchor: .init(x: 0.5, y: 0.3)) }
    }

    // MARK: Messages

    private var newcomers: [(seq: Int64, who: [String])] {
        (store.messages[room.id] ?? []).filter { $0.kind == "people" }.map { ($0.seq, $0.change?.in ?? []) }
    }

    private func readers(of message: Message) -> Int {
        if room.isSecretary { return 0 }
        let here = Set(room.members.map(\.id))
        // Whoever came later has not seen it, although their place in the chat is further on.
        let later = newcomers.filter { $0.seq > message.seq }.reduce(into: Set<String>()) { $0.formUnion($1.who) }
        return room.reads.filter { $0.key != me && $0.value >= message.seq && here.contains($0.key) && !later.contains($0.key) }.count
    }

    private func row(_ message: Message, after previous: Message?, showsRead: Bool) -> some View {
        let mine = message.senderId == me && message.answer == nil
        let pause = previous.map { message.createdAt - $0.createdAt > 30 * 60_000 || !Calendar.current.isDate(message.date, inSameDayAs: $0.date) } ?? true
        let newSpeaker = pause || previous?.senderId != message.senderId || previous?.isSaid == false || message.answer != nil || previous?.answer != nil || message.missing > 0
        return VStack(spacing: 4) {
            if pause {
                Text("\(Text(message.date.day).bold()) \(message.date.clock)")
                    .font(.footnote).foregroundStyle(theme.quiet).padding(.vertical, 10)
            }
            if message.seq == firstNew {
                HStack(spacing: 12) {
                    VStack { Divider() }
                    Text("ここから未読").font(.caption.weight(.medium)).foregroundStyle(theme.sky == nil ? theme.accent : theme.quiet).fixedSize()
                    VStack { Divider() }
                }
                .padding(.vertical, 8)
                .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
            }
            if message.missing > 0 { event("この前に、届かなかったメッセージが\(message.missing)件あります") }
            if message.isSaid {
                HStack(alignment: .top, spacing: 8) {
                    // In a group, whose words these are.
                    if !mine, room.kind == "group", message.answer == nil {
                        Group { if newSpeaker { Avatar(name: store.user(message.senderId).name, id: message.senderId, base: 32) } else { Color.clear } }.frame(width: 32, height: newSpeaker ? 32 : 1)
                    }
                    said(message, mine: mine, newSpeaker: newSpeaker, showsRead: showsRead)
                        .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
                }
                .padding(mine ? .leading : .trailing, 48)
            } else if message.kind != "lost" {
                event(store.text(of: message, in: room))
            }
        }
        .padding(.top, newSpeaker ? 10 : 2)
        .background(theme.accent.opacity(message.seq == found ? 0.3 : 0), in: .rect(cornerRadius: 18))
    }

    /// Something that happened, rather than something said.
    private func event(_ text: String) -> some View {
        Text(text).font(.footnote).foregroundStyle(theme.quiet).multilineTextAlignment(.center).padding(.vertical, 6)
    }

    private func said(_ message: Message, mine: Bool, newSpeaker: Bool, showsRead: Bool) -> some View {
        // Also when there is none yet, so that the first can be seen to come.
        let reacted = arrivals.ofReaction(to: message)
        return VStack(alignment: mine ? .trailing : .leading, spacing: 4) {
            // Between two people the name goes without saying, unless it is somebody else.
            if !mine, newSpeaker, room.kind == "group" || !room.members.contains(where: { $0.id == message.senderId }) {
                Text(store.user(message.senderId).name)
                    .font(theme.theme == .people ? .footnote.bold() : .footnote).foregroundStyle(theme.theme == .people ? Tone(of: message.senderId).ink : theme.quiet).padding(.leading, 14)
                    .accessibilityHidden(true)
            }
            content(message, mine: mine).frame(maxWidth: 480, alignment: mine ? .trailing : .leading)
                .modifier(Answerable(canPost: canPost && (message.isText || message.photo != nil || message.sticker != nil), mine: mine) { store.replying[room.id] = message })
            if !message.reactions.isEmpty { Reacting(began: reacted) { Reactions(message: message, me: me) } }
            if room.isSecretary, store.thinking == nil, store.online, store.isUnanswered(message) {
                // It failed, or the app was closed, or this was written on another device.
                Button("返事をもらう", systemImage: "arrow.clockwise") { Task { await store.answer(message.clientId) } }.buttonStyle(.bordered)
            }
            if showsRead {
                Text(room.kind == "group" ? "既読 \(readers(of: message))" : "既読")
                    .font(.caption).foregroundStyle(theme.quiet).padding(.trailing, 4)
            }
        }
    }

    /// What it is the answer to, if that does not stand right above.
    private func request(of message: Message, _ answer: Message.Answer) -> String? {
        guard let at = messages.firstIndex(where: { $0.id == message.id }), at > 0 else { return nil }
        let above = messages[at - 1]
        if above.clientId == answer.to || above.answer?.to == answer.to { return nil }
        return messages.last { $0.isText && $0.clientId == answer.to }?.body
    }

    @ViewBuilder private func content(_ message: Message, mine: Bool) -> some View {
        if let card = message.card {
            CardView(card: card, room: room) { sheet = .change(card) }
        } else if let answer = message.answer {
            AnswerView(answer: answer, request: request(of: message, answer), isSettled: messages.contains { $0.answer?.to == answer.to && $0.answer?.wantsChat == false }, open: open)
        } else if let photo = message.photo {
            PhotoBubble(message: message, photo: photo, mine: mine) { opened = message }.contextMenu { menu(message, mine: mine) }
        } else if let drawn = message.drawn {
            DrawnBubble(message: message, drawn: drawn, mine: mine).contextMenu { menu(message, mine: mine) }
        } else if let sticker = message.sticker {
            StickerBubble(message: message, id: sticker, mine: mine).contextMenu { menu(message, mine: mine) }
        } else if let call = message.call {
            CallBubble(message: message, call: call, room: room, mine: mine)
        } else {
            bubble(message, mine: mine)
        }
    }

    private func bubble(_ message: Message, mine: Bool) -> some View {
        let about = message.reply.map { "、\($0.of == me ? "自分" : store.user($0.of).name)の「\($0.words)」への返信" } ?? ""
        return Stacked {
            if let reply = message.reply {
                Button { if let seq = reply.seq { show(seq) } } label: { Quote(reply: reply, mine: mine, roomId: room.id, me: me).contentShape(.rect) }
                    .buttonStyle(.plain).disabled(reply.seq == nil).accessibilityHidden(true)
            }
            Text(message.body.linked(underlined: mine)).padding(.horizontal, message.reply == nil ? 0 : 8)
                .accessibilityLabel("\(mine ? "自分" : store.user(message.senderId).name)\(about)、\(message.body)")
                .accessibilityValue(message.date.clock)
                .accessibilityActions { if let seq = message.reply?.seq { Button("元のメッセージを見る") { show(seq) } } }
        }
        .modifier(Bubble(mine: mine, hasQuote: message.reply != nil))
        .contextMenu { menu(message, mine: mine) }
    }

    /// Everything that can be done about something that was said.
    @ViewBuilder private func menu(_ message: Message, mine: Bool) -> some View {
        if canPost {
            let given = message.reactions.first { $0.who.contains(me) }?.emoji
            ControlGroup {
                ForEach(Emoji.all, id: \.self) { emoji in
                    Button { taps += 1; Task { await store.react(emoji == given ? nil : emoji, to: message) } } label: {
                        Label { Text(emoji) } icon: { Emoji.image(emoji, chosen: emoji == given) }
                    }
                    .accessibilityAddTraits(emoji == given ? .isSelected : [])
                }
            }
            .controlGroupStyle(.palette)
            .menuActionDismissBehavior(.enabled)
        }
        Section(message.date.clock + (message.again ? "・あとから届きました" : "")) {
            if message.photo != nil { Button("開く", systemImage: "photo") { opened = message } }
            if canPost { Button("返信", systemImage: "arrowshape.turn.up.left") { store.replying[room.id] = message } }
            if message.isText { Button("コピー", systemImage: "doc.on.doc") { copyText(message.body) } }
            // It may be from another phone, or from before this one.
            if mine, message.drawn != nil { Button("自分のスタンプに加える", systemImage: "face.smiling") { Task { await store.keep(message) } } }
            if canPost, message.isText {
                Button("投票にする", systemImage: "chart.bar") { sheet = .poll(message.body) }
                Button("予定にする", systemImage: "calendar") { sheet = .plan(message.body) }
            }
            if canPost, mine, message.canBeUnsent { Button("送信を取り消す", systemImage: "arrow.uturn.backward", role: .destructive) { unsending = message } }
        }
    }

    private func pending(_ item: Outgoing) -> some View {
        VStack(alignment: .trailing, spacing: 4) {
            Group {
                if let sticker = item.sticker { StickerImage(id: sticker) } else {
                    Stacked {
                        // From what is on screen: it will be looked up again once it is out.
                        if let about = item.reply {
                            Quote(reply: store.messages[room.id]?.first { $0.clientId == about.to && $0.senderId == about.of }?.quoted
                                  ?? .init(to: about.to, of: about.of, seq: nil, kind: "unknown", body: ""), mine: true, roomId: room.id, me: me)
                        }
                        Text(item.words).padding(.horizontal, item.reply == nil ? 0 : 8)
                    }
                    .modifier(Bubble(mine: true, hasQuote: item.reply != nil))
                }
            }
            .opacity(0.6)
            if item.held {
                Menu {
                    Button("もう一度送信", systemImage: "arrow.clockwise") { store.retry(item) }
                    Button("削除", systemImage: "trash", role: .destructive) { store.discard(item) }
                } label: {
                    Label("未送信", systemImage: "exclamationmark.circle.fill").font(.footnote).foregroundStyle(theme.sky?.ink ?? .red)
                        .frame(minHeight: 32)
                }
                .buttonStyle(.plain).fixedSize()
            } else if !store.online {
                Text(item.isOld ? "時間がたったので、自動では送りません" : "つながったら送ります").font(.footnote).foregroundStyle(theme.quiet)
            } else if let why = store.waitingFor[room.id] {
                Text(why).font(.footnote).foregroundStyle(theme.quiet)
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
        .padding(.leading, 48).padding(.top, 2)
    }

    // MARK: Composer

    private var canPost: Bool { !room.isSecretary && bot == nil && store.stop(in: room) == nil }

    private var composer: some View {
        HStack(alignment: .bottom, spacing: 8) {
            if !room.isSecretary, bot == nil {
                Menu("追加", systemImage: "plus") {
                    Button("写真", systemImage: "photo") { choosing = true }
                    Button("投票", systemImage: "chart.bar") { sheet = .poll("") }
                    Button("予定", systemImage: "calendar") { sheet = .plan("") }
                    Section("AI") {
                        Button("返信の案", systemImage: "text.bubble") { sheet = .assist(.replies) }
                        Button("会話の要約", systemImage: "text.alignleft") { sheet = .assist(.summary) }
                    }
                }
                .labelStyle(.iconOnly).font(.title3).menuIndicator(.hidden).buttonStyle(.plain)
                .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                .frame(width: 42, height: 42).contentShape(.circle)
                .modifier(Floating(shape: .circle))
            }
            // One shape: what is answered belongs to what is being written.
            VStack(spacing: 0) {
                if let about = store.replying[room.id] {
                    answering(about)
                    Divider().padding(.horizontal, 16)
                }
                HStack(alignment: .bottom, spacing: 4) {
                    TextField(room.isSecretary ? "秘書に頼む" : "メッセージ", text: text, axis: .vertical)
                        .textFieldStyle(.plain).lineLimit(1...6)
                        .padding(.leading, 16).padding(.vertical, 10)
                        .focused($focused)
                        .onChange(of: text.wrappedValue) { if focused, !trimmed.isEmpty, !room.isSecretary, bot == nil { store.sayTyping(in: room.id) } }
                        #if os(macOS)
                        .onSubmit(send)
                        #endif
                    if canPost {
                        Button("スタンプ", systemImage: "face.smiling") { sheet = .stickers }
                            .labelStyle(.iconOnly).font(.title2).buttonStyle(.plain).foregroundStyle(.secondary)
                            .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                            .frame(width: 36, height: 42).contentShape(.rect)
                    }
                    Button("送信", systemImage: "arrow.up.circle.fill", action: send)
                        .labelStyle(.iconOnly).font(.title).buttonStyle(.plain)
                        .symbolRenderingMode(.palette).foregroundStyle(.white, theme.fill)
                        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                        .frame(width: 44, height: 42)
                        .opacity(trimmed.isEmpty ? 0 : 1)
                        .disabled(trimmed.isEmpty)
                }
            }
            // Not glass: a blue bubble behind it would swallow the words.
            .background(.background, in: .rect(cornerRadius: 21))
            .overlay { RoundedRectangle(cornerRadius: 21).stroke(.quaternary) }
        }
        .padding(.horizontal, 12).padding(.vertical, 8)
    }

    /// What the text will answer. A tap goes there.
    private func answering(_ message: Message) -> some View {
        HStack(spacing: 4) {
            Button { show(message.seq) } label: {
                HStack(spacing: 10) {
                    Image(systemName: "arrowshape.turn.up.left").foregroundStyle(theme.accent).accessibilityHidden(true)
                        .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                    QuoteWords(reply: message.quoted, title: message.senderId == me ? "自分に返信" : "\(store.user(message.senderId).name)さんに返信", mark: theme.accent, titleLines: 2)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    QuotePicture(reply: message.quoted, roomId: room.id)
                }
                .contentShape(.rect)
            }
            .buttonStyle(.plain).accessibilityHint("元のメッセージを見る")
            Button("返信をやめる", systemImage: "xmark") { store.replying[room.id] = nil }
                .labelStyle(.iconOnly).buttonStyle(.plain).foregroundStyle(.secondary)
                .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                .frame(width: 44, height: 44).contentShape(.rect)
        }
        .padding(.leading, 16).padding(.vertical, 6)
    }

    /// One by one: several large photos at once would take too much memory.
    private func send(_ items: [PhotosPickerItem]) async {
        var failed = 0
        for item in items {
            guard let data = try? await item.loadTransferable(type: Data.self), let picture = await Task.detached(operation: { Picture(data) }).value else {
                failed += 1
                continue
            }
            store.send(picture, to: room.id)
        }
        if failed > 0 { store.error = "\(failed)枚の写真を読み込めませんでした。" }
    }

    private func send() {
        let body = trimmed
        guard !body.isEmpty else { return }
        taps += 1
        store.say(body, to: room.id)
    }

}

private extension View {
    /// The system's bar softens what scrolls behind it; before that, a plain inset.
    @ViewBuilder func bottomBar(@ViewBuilder _ content: () -> some View) -> some View {
        if #available(iOS 26, macOS 26, *) {
            safeAreaBar(edge: .bottom, spacing: 0, content: content)
        } else {
            safeAreaInset(edge: .bottom, spacing: 0, content: content)
        }
    }
}

/// The ones on offer. Others show too, if a newer app sends them.
private enum Emoji {
    static let all = ["👍", "❤️", "😂", "😮", "😢", "🙏"]

    /// Menus only take pictures.
    @MainActor static func image(_ emoji: String, chosen: Bool) -> Image {
        let key = emoji + (chosen ? "*" : "")
        if let known = drawn[key] { return known }
        let renderer = ImageRenderer(content: Text(emoji).font(.system(size: chosen ? 22 : 26)).padding(chosen ? 4 : 0).background(chosen ? Color.accentColor.opacity(0.35) : .clear, in: .circle))
        renderer.scale = 3
        guard let picture = renderer.cgImage else { return Image(systemName: "face.smiling") }
        let image = Image(decorative: picture, scale: 3).renderingMode(.original)
        drawn[key] = image
        return image
    }
    @MainActor private static var drawn: [String: Image] = [:]
}

/// Asks first, then ends the friendship.
private struct Unfriend: ViewModifier {
    @Environment(Store.self) private var store
    let friend: User?
    @Binding var isAsking: Bool

    func body(content: Content) -> some View {
        content.alert("\(friend?.name ?? "")さんを友だちから外しますか？", isPresented: $isAsking, presenting: friend) { friend in
            Button("外す", role: .destructive) { Task { await store.attempt { try await store.remove(friend) } } }
            Button("キャンセル", role: .cancel) {}
        } message: { _ in Text("お互いにメッセージを送れなくなります。これまでの会話は残ります。") }
    }
}

/// Who said what is answered, and the beginning of it, set apart from the answer.
private struct Quote: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let reply: Message.Reply, mine: Bool, roomId: String, me: String

    var body: some View {
        HStack(spacing: 8) {
            QuoteWords(reply: reply, title: reply.of == me ? "自分" : store.user(reply.of).name, mark: mark)
                .frame(maxWidth: .infinity, alignment: .leading)
            QuotePicture(reply: reply, roomId: roomId)
        }
        .padding(.leading, 12).padding(.trailing, 6).padding(.vertical, 6)
        .background(mine ? AnyShapeStyle(theme.bubbleText.opacity(0.16)) : AnyShapeStyle(.background.opacity(0.6)))
        .overlay(alignment: .leading) { Rectangle().fill(mark).frame(width: 4) }
        .clipShape(.rect(cornerRadius: 12))
    }

    private var mark: Color { mine ? theme.bubbleText : theme.accent }
}

private struct QuoteWords: View {
    let reply: Message.Reply, title: String, mark: Color
    var titleLines = 1

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(.caption.bold()).foregroundStyle(mark).lineLimit(titleLines)
            Text(reply.words).font(.footnote).lineLimit(2).opacity(0.8)
        }
        .fixedSize(horizontal: false, vertical: true)
    }
}

/// The photo or sticker that is answered, if this device has it. The words beside it say what it is.
private struct QuotePicture: View {
    @Environment(Store.self) private var store
    let reply: Message.Reply, roomId: String
    @State private var image: CGImage?

    private var about: Message? {
        guard reply.kind == "photo" || reply.kind == Sticker.kind && reply.body == Sticker.own else { return nil }
        return store.messages[roomId]?.first { $0.clientId == reply.to && $0.senderId == reply.of }
    }

    var body: some View {
        if reply.kind == Sticker.kind, Sticker.known(reply.body) != nil {
            Image("Stickers/\(reply.body)").resizable().scaledToFit().frame(width: 40, height: 40).accessibilityHidden(true)
        } else if let picture = about?.drawn?.picture {
            Color.clear
                .overlay { if let image { Image(decorative: image, scale: 1).resizable().scaledToFit() } }
                .frame(width: 40, height: 40).accessibilityHidden(true)
                .task(id: "\(picture.file):\(store.online)") {
                    if let found = try? await Photos.sticker(picture, room: roomId, token: store.token) { image = found }
                }
        } else if let photo = about?.photo {
            // It keeps its place while the photo loads.
            Rectangle().fill(.received)
                .overlay { if let image { Image(decorative: image, scale: 1).resizable().scaledToFill() } }
                .frame(width: 40, height: 40).clipShape(.rect(cornerRadius: 8)).accessibilityHidden(true)
                .task(id: "\(photo.file):\(store.online)") {
                    if let found = try? await Photos.image(photo, room: roomId, token: store.token, longest: 200) { image = found }
                }
        }
    }
}

/// One above the other, both as wide as the wider one.
private struct Stacked: Layout {
    private let spacing: CGFloat = 6

    private func width(_ proposal: ProposedViewSize, _ parts: Subviews) -> CGFloat {
        min(proposal.width ?? .infinity, parts.map { $0.sizeThatFits(.unspecified).width.rounded(.up) }.max() ?? 0)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        // As narrow as its lines, where it stands alone.
        if subviews.count == 1 { return subviews[0].sizeThatFits(proposal) }
        let width = width(proposal, subviews)
        let heights = subviews.map { $0.sizeThatFits(.init(width: width, height: nil)).height }
        return CGSize(width: width, height: heights.reduce(0, +) + spacing * CGFloat(max(heights.count - 1, 0)))
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        var y = bounds.minY
        for part in subviews {
            let given = ProposedViewSize(width: bounds.width, height: nil)
            part.place(at: CGPoint(x: bounds.minX, y: y), proposal: given)
            y += part.sizeThatFits(given).height + spacing
        }
    }
}

/// Pulled to the left, it is answered. The other way is how one goes back.
private struct Answerable: ViewModifier {
    @Environment(\.theme) private var theme
    let canPost: Bool, mine: Bool
    let answer: () -> Void
    @State private var pulled: CGFloat = 0
    private static let enough: CGFloat = 56

    func body(content: Content) -> some View {
        #if os(iOS)
        if canPost {
            content
                .offset(x: pulled)
                // As wide as the chat, so that a short message is as easy to catch as a long one.
                .frame(maxWidth: .infinity, alignment: mine ? .trailing : .leading)
                .background(alignment: .trailing) { if pulled < 0 { arrow } }
                .contentShape(.rect)
                .gesture(PullLeft { pulled = max(min($0, 0), -Self.enough * 1.25) } ended: { isDone in
                    if isDone, isEnough { answer() }
                    withAnimation(.snappy) { pulled = 0 }
                })
                .sensoryFeedback(.impact, trigger: isEnough) { _, now in now }
        } else { content }
        #else
        content
        #endif
    }

    private var isEnough: Bool { pulled <= -Self.enough }

    private var arrow: some View {
        let part = min(-pulled / Self.enough, 1)
        return Image(systemName: "arrowshape.turn.up.left.fill").font(.system(size: 15))
            .foregroundStyle(isEnough ? AnyShapeStyle(.white) : AnyShapeStyle(.secondary))
            .frame(width: 36, height: 36)
            .background(isEnough ? theme.fill : theme.received, in: .circle)
            .scaleEffect(0.6 + 0.4 * part).opacity(part).accessibilityHidden(true)
    }
}

#if os(iOS)
/// Leaves up and down to the list.
private struct PullLeft: UIGestureRecognizerRepresentable {
    let moved: (CGFloat) -> Void
    let ended: (Bool) -> Void

    init(moved: @escaping (CGFloat) -> Void, ended: @escaping (Bool) -> Void) { (self.moved, self.ended) = (moved, ended) }

    final class Coordinator: NSObject, UIGestureRecognizerDelegate {
        func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
            guard let pan = recognizer as? UIPanGestureRecognizer else { return true }
            let speed = pan.velocity(in: pan.view)
            return speed.x < 0 && -speed.x > abs(speed.y) * 1.5
        }
    }

    func makeCoordinator(converter: CoordinateSpaceConverter) -> Coordinator { Coordinator() }

    func makeUIGestureRecognizer(context: Context) -> UIPanGestureRecognizer {
        let pan = UIPanGestureRecognizer()
        pan.maximumNumberOfTouches = 1
        pan.delegate = context.coordinator
        return pan
    }

    func handleUIGestureRecognizerAction(_ pan: UIPanGestureRecognizer, context: Context) {
        switch pan.state {
        case .began, .changed: moved(pan.translation(in: pan.view).x)
        case .ended: ended(true)
        case .cancelled, .failed: ended(false)
        default: break
        }
    }
}
#endif

/// Below what they are about. A tap tells who they are from.
private struct Reactions: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let message: Message, me: String
    @State private var showsWho = false

    var body: some View {
        Button { showsWho = true } label: {
            HStack(spacing: 4) {
                ForEach(message.reactions, id: \.emoji) { given in
                    HStack(spacing: 4) {
                        Text(given.emoji)
                        if given.who.count > 1 { Text("\(given.who.count)").font(.footnote.weight(.medium)) }
                    }
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(given.who.contains(me) ? AnyShapeStyle(theme.accent.opacity(0.2)) : AnyShapeStyle(.received), in: .capsule)
                }
            }
            .font(.subheadline).foregroundStyle(theme.cardInk)
        }
        .buttonStyle(.plain).fixedSize()
        .popover(isPresented: $showsWho) {
            VStack(alignment: .leading, spacing: 10) {
                ForEach(message.reactions, id: \.emoji) { given in
                    HStack(alignment: .firstTextBaseline, spacing: 12) { Text(given.emoji); Text(names(given)) }
                }
            }
            .padding(16).frame(maxWidth: 280).presentationCompactAdaptation(.popover)
        }
        .accessibilityLabel("リアクション、" + message.reactions.map { "\($0.emoji) \(names($0))" }.joined(separator: "、"))
    }

    private func names(_ given: Message.Reaction) -> String {
        given.who.map { $0 == me ? "自分" : store.user($0).name }.joined(separator: "、")
    }
}

private struct Bubble: ViewModifier {
    @Environment(\.theme) private var theme
    let mine: Bool
    var hasQuote = false
    func body(content: Content) -> some View {
        content
            .padding(.horizontal, hasQuote ? 6 : 14).padding(.top, hasQuote ? 6 : 8).padding(.bottom, 8)
            .font(theme.font(.body)).lineSpacing(theme.lineSpacing)
            .foregroundStyle(mine ? theme.bubbleText : theme.cardInk)
            .tint(mine ? theme.bubbleLink : theme.accent)
            .background(mine ? theme.bubble : theme.received, in: theme.bubbleShape(mine: mine))
            #if os(iOS)
            .contentShape(.contextMenuPreview, theme.bubbleShape(mine: mine))
            #endif
    }
}

/// The system's glass where it exists, a plain material before that.
private struct Floating<S: Shape>: ViewModifier {
    let shape: S
    func body(content: Content) -> some View {
        if #available(iOS 26, macOS 26, *) {
            content.glassEffect(.regular.interactive(), in: shape)
        } else {
            content.background(.regularMaterial, in: shape).overlay { shape.stroke(.quaternary) }
        }
    }
}

private extension String {
    private static let detector = try? NSDataDetector(
        types: NSTextCheckingResult.CheckingType.link.rawValue | NSTextCheckingResult.CheckingType.phoneNumber.rawValue)

    /// Web addresses and phone numbers become links. The text itself always stays as written.
    func linked(underlined: Bool) -> AttributedString {
        var out = AttributedString(self)
        for match in Self.detector?.matches(in: self, range: NSRange(startIndex..., in: self)) ?? [] {
            let phone = match.phoneNumber.flatMap { URL(string: "tel:" + $0.filter { $0.isNumber || $0 == "+" }) }
            guard let url = match.url ?? phone, let range = Range(match.range, in: out) else { continue }
            out[range].link = url
            if underlined { out[range].underlineStyle = .single }
        }
        return out
    }
}

/// Takes the place of the text field until what changed is confirmed.
private struct StopNotice: View {
    @Environment(Store.self) private var store
    /// What the person was asked about, so that the answer cannot be used for anything else.
    @State private var asked: Store.Stop?
    @State private var busy = false
    @State private var refusing = false
    @Environment(\.theme) private var theme
    let room: Room
    let stop: Store.Stop

    var body: some View {
        // At the largest text sizes it may take more than there is room for.
        ViewThatFits(in: .vertical) {
            words
            ScrollView { words }
        }
        .frame(maxHeight: 360).fixedSize(horizontal: false, vertical: true)
        .background(.regularMaterial, in: .rect(cornerRadius: 16))
        .padding(12)
        .confirmationDialog(question, isPresented: .init(get: { asked != nil }, set: { if !$0 { asked = nil } }), titleVisibility: .visible, presenting: asked) { stop in
            Button(!isAboutBot ? "確かめた" : isAboutName(stop) ? "この名前で使う" : "同じだった") { Task { await store.accept(stop, in: room) } }
        } message: { stop in Text(isAboutBot ? isAboutName(stop) ? "鍵は前と同じです。心当たりがないときは、続けないでください。" : "違うときは、続けないでください。" : "このアプリのメッセージではなく、電話や対面で確かめてください。") }
    }

    private var words: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(title, systemImage: symbol).font(.headline)
            Text(explanation).font(.callout)
            if let number {
                Text(number).font(.title3.monospacedDigit().weight(.medium)).textSelection(.enabled)
                    .accessibilityLabel("確認番号").accessibilityValue(number.map(String.init).joined(separator: " "))
            }
            if case .invited(let users) = stop {
                HStack {
                    Button("参加する") { decide(users, yes: true) }.buttonStyle(.borderedProminent).tint(theme.fill)
                    Button("断る", role: .destructive) { refusing = true }.buttonStyle(.bordered)
                }
                .disabled(busy)
                .confirmationDialog("招待を断りますか？", isPresented: $refusing, titleVisibility: .visible) {
                    Button("断る", role: .destructive) { decide(users, yes: false) }
                } message: { Text("断ったことは、グループに表示されます。ほかの端末でも、このグループには参加しません。") }
            } else if case .another(let users) = stop {
                HStack {
                    Button("この端末で使う") { decide(users, yes: true) }.buttonStyle(.borderedProminent).tint(theme.fill)
                    if !room.isSecretary { Button("グループから退出", role: .destructive) { refusing = true }.buttonStyle(.bordered) }
                }
                .disabled(busy)
                .confirmationDialog("グループから退出しますか？", isPresented: $refusing, titleVisibility: .visible) {
                    Button("退出する", role: .destructive) { decide(users, yes: false) }
                } message: { Text("この端末だけでなく、あなたのすべての端末で退出します。") }
            } else if canAccept {
                Button(isAboutBot ? "確かめた" : "本人に確かめた") { asked = stop }.buttonStyle(.bordered)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(16)
    }

    private func decide(_ users: [User], yes: Bool) {
        busy = true
        Task {
            await store.decide(users, in: room, yes: yes)
            busy = false
        }
    }

    private var canAccept: Bool {
        switch stop {
        case .person(_, .mismatch), .person(_, .closed), .broken, .invited, .another, .starting, .out: false
        default: true
        }
    }

    private var number: String? {
        guard case .person(let user, .newKey(let list)) = stop else { return nil }
        return store.number(of: user, list)
    }

    private var symbol: String {
        switch stop {
        case .person(_, .closed): "person.slash"
        case .person, .broken: "exclamationmark.shield"
        case .invited: "person.2"
        case .another: "iphone.badge.exclamationmark"
        case .starting: "hourglass"
        case .out: "rectangle.portrait.and.arrow.right"
        }
    }

    private var title: String {
        switch stop {
        case .person(let user, .newKey) where user.isBot: "\(user.name)か確かめてください"
        case .person(let user, .closed) where user.isBot: "このボットは削除されました"
        case .person(let user, let doubt) where user.isBot && doubt == .mismatch: "\(user.name)の情報を確かめられません"
        case .person(let user, .newKey): store.isAnew(user) ? "\(user.name)さんの新しいアカウントです" : "\(user.name)さんか確かめてください"
        case .person(let user, .renamed(let before)) where user.isBot: "\(before)の名前が「\(user.name)」に変わりました"
        case .person(_, .closed): "このアカウントは、もう使われていません"
        case .person(let user, .renamed(let before)): "\(before)さんの名前が「\(user.name)」に変わりました"
        case .person(let user, .mismatch): "\(user.name)さんの情報を確かめられません"
        case .invited: "参加しますか？"
        case .another: "この端末でも使いますか？"
        case .starting: "準備しています"
        case .out: "このグループには、もう参加していません"
        case .broken: "このトークの情報を確かめられません"
        }
    }

    private var explanation: String {
        switch stop {
        case .person(let user, .closed) where user.isBot: "これまでの会話は残っています。"
        case .person(let user, .newKey) where user.isBot: "ボットの鍵が、この端末にまだ届いていません。追加した端末でアプリを開くと、自動で確かめます。急ぐときは、ボットの画面に出ている「確認番号」が下と同じか見てください。"
        case .person(let user, .closed(let anew)): anew ? "\(user.name)さんは、アカウントをはじめ直しました。新しいアカウントから友だち申請が届きます。これまでの会話は残っています。" : "これまでの会話は残っています。"
        case .person(let user, .newKey): (store.isAnew(user) ? "前と同じ ID です。はじめ直したのかもしれませんが、別の人のおそれもあります。" : store.isUnlisted(user.id) ? "サーバーの公開の記録と合わない鍵です。別の人のおそれがあります。" : "この端末が知っている情報と違います。別の人のおそれがあります。") + "電話で、相手のアカウントの画面にある「確認番号」が下と同じか聞いてください。会えるなら、QR コードを読み取っても確かめられます。"
        case .person(let user, .renamed) where user.isBot: "鍵は前と同じです。追加したときの名前と違うので、確かめてください。"
        case .person(let user, .renamed): "ID は @\(user.handle) です。別の人と入れ替わっていないか、電話などで本人に確かめてください。"
        case .person(_, .mismatch), .broken: "サーバーから届いた情報が、前と食い違っています。直るまで、このトークには送れません。"
        case .another where room.isSecretary: "前の端末を外したため、確かめています。この部屋にいるのは、あなただけです。"
        case .another(let users): "あなたのアカウントは、このグループに入っています。\(names(users))がいます。心当たりがあれば、この端末でも使えます。"
        case .invited(let users): "\(names(users))がいます。知らない人がいるときは、断れます。断ったことは、グループに表示されます。"
        case .starting: "ほかの端末か、グループを作った人の端末がつながると、使えるようになります。"
        case .out: "これまでの会話は、この端末に残っています。"
        }
    }

    private func names(_ users: [User]) -> String {
        users.map { $0.handle.isEmpty ? $0.name : "\($0.name)（@\($0.handle)）" }.joined(separator: "、")
    }

    private func isAboutName(_ stop: Store.Stop) -> Bool { if case .person(_, .renamed) = stop { true } else { false } }

    private var isAboutBot: Bool { if case .person(let user, _) = stop { user.isBot } else { false } }

    private var question: String {
        if case .person(let user, .newKey) = asked, user.isBot { return "ボットの画面の確認番号と同じでしたか？" }
        if case .person(let user, _) = asked, user.isBot { return "「\(user.name)」という名前で使いますか？" }
        if case .person(let user, _) = asked { return "\(user.name)さん本人と話して確かめましたか？" }
        return ""
    }
}

/// What a chat looks like: in the colour of whoever it is with, or under the sky.
struct InRoom: ViewModifier {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let room: Room

    func body(content: Content) -> some View {
        if theme.theme == .windows { WithDaytime { dressed(content, $0) } } else { dressed(content, .day) }
    }

    private func dressed(_ content: Content, _ time: Daytime) -> some View {
        let look = theme.inside(room, me: store.me?.id ?? "", time: time)
        return content.themed(look).environment(\.theme, look).tint(look.accent)
    }
}
