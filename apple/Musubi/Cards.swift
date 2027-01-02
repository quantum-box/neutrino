import SwiftUI
import UserNotifications

/// A poll or a plan inside a chat. A poll turns into its plan in the same place.
struct CardView: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    let card: Card
    let room: Room
    let edit: () -> Void
    @State private var cancelling = false
    @State private var busy = false

    private var me: String { store.me?.id ?? "" }
    private var isMine: Bool { card.by == me }
    /// Until whoever is in this chat is confirmed, nothing goes there.
    private var stopped: Bool { store.stop(in: room) != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(alignment: .top) {
                Label(card.isPlan ? "予定" : "投票", systemImage: card.isPlan ? "calendar" : "chart.bar")
                    .font(.footnote).foregroundStyle(.secondary)
                Spacer()
                if isMine, !card.cancelled {
                    Menu {
                        if card.isPlan { Button("変更", systemImage: "pencil", action: edit).disabled(stopped) }
                        Button("取り消す", systemImage: "trash", role: .destructive) { cancelling = true }.disabled(stopped)
                    } label: {
                        Image(systemName: "ellipsis").dynamicTypeSize(...DynamicTypeSize.xxxLarge).frame(width: 44, height: 32).contentShape(.rect)
                    }
                    .menuIndicator(.hidden).buttonStyle(.plain).foregroundStyle(.secondary)
                    .padding(.top, -8).padding(.trailing, -12)
                    .accessibilityLabel("その他")
                }
            }
            if card.cancelled {
                Text(card.title).strikethrough().foregroundStyle(.secondary)
                Text("取り消されました").font(.footnote).foregroundStyle(.secondary)
            } else if card.isPlan {
                Text(card.title).font(.headline)
                if let date = card.date { Text("\(date.day) \(date.clock)") }
            } else {
                poll
            }
            if card.unsure == true, !card.cancelled, card.date.map({ $0 > .now }) ?? true {
                Text("この後に、変わったか取り消されたかもしれません。").font(.footnote).foregroundStyle(.secondary)
            } else if let who = card.toldBy, !card.cancelled {
                Text("あなたが参加する前の内容です。\(store.user(who).name)さんの端末から届きました。").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .padding(14)
        .frame(maxWidth: 320, alignment: .leading)
        .foregroundStyle(theme.cardInk, theme.cardQuiet)
        .background(.received, in: .rect(cornerRadius: 18))
        .animation(.default, value: card)
        .confirmationDialog("「\(card.title)」を取り消しますか？", isPresented: $cancelling, titleVisibility: .visible) {
            Button("取り消す", role: .destructive) { Task { await store.cancel(card, in: room.id) } }
            Button("やめる", role: .cancel) {}
        } message: { Text("トークの全員に「取り消されました」と表示されます。") }
    }

    @ViewBuilder private var poll: some View {
        Text(card.title).font(.headline)
        ForEach(Array(card.options.enumerated()), id: \.offset) { index, option in
            let chosen = option.voters.contains(me)
            Button {
                busy = true
                Task {
                    await store.vote(chosen ? nil : index, on: card, in: room.id)
                    busy = false
                }
            } label: {
                HStack(spacing: 10) {
                    Image(systemName: chosen ? "checkmark.circle.fill" : "circle")
                        .font(.title3).foregroundStyle(chosen ? AnyShapeStyle(.tint) : AnyShapeStyle(.secondary))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(option.text)
                        if room.kind == "group", !option.voters.isEmpty {
                            Text(option.voters.map { store.user($0).name }.joined(separator: "、"))
                                .font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    Spacer()
                    Text("\(option.voters.count)").monospacedDigit().foregroundStyle(.secondary)
                }
                .frame(minHeight: 36).contentShape(.rect)
            }
            .buttonStyle(.plain).disabled(busy || stopped)
            .accessibilityElement(children: .ignore)
            .accessibilityLabel((["\(option.text)、\(option.voters.count)票"]
                + (room.kind == "group" ? option.voters.map { store.user($0).name } : [])).joined(separator: "、"))
            .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : .isButton)
        }
        if isMine {
            Divider()
            Button(action: edit) { Text("予定にする").frame(maxWidth: .infinity, minHeight: 44).contentShape(.rect) }
                .buttonStyle(.borderless).disabled(stopped)
                .padding(.vertical, -8)
        }
    }
}

struct PollSheet: View {
    @Environment(Store.self) private var store
    let room: String
    @State var title: String
    @State private var options = ["", ""]

    private var filled: [String] {
        options.map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }

    var body: some View {
        SendSheet(name: "投票", action: "送信", ready: !title.isBlank && title.unicodeScalars.count <= 500 && filled.count >= 2 && filled.allSatisfy { $0.unicodeScalars.count <= 200 }) {
            Section { TextField("質問", text: $title, axis: .vertical) }
            Section("選択肢") {
                ForEach(options.indices, id: \.self) { TextField("選択肢\($0 + 1)", text: $options[$0]) }
                if options.count < 10 {
                    Button("選択肢を追加", systemImage: "plus") { options.append("") }
                }
            }
        } send: { tries in
            try await store.postPoll(title, options: filled, in: room, tries: tries)
        }
    }
}

/// A new plan, or a change to `card`.
struct PlanSheet: View {
    @Environment(Store.self) private var store
    let room: String
    let card: Card?
    @State var title: String
    @State private var date: Date

    init(room: String, card: Card?, title: String) {
        self.room = room
        self.card = card
        _title = State(initialValue: title)
        let hour = Calendar.current.dateInterval(of: .hour, for: .now)?.end ?? .now
        _date = State(initialValue: card?.date ?? hour)
    }

    var body: some View {
        SendSheet(name: card?.isPlan == true ? "予定を変更" : "予定", action: "送信", ready: !title.isBlank && title.unicodeScalars.count <= 500) {
            Section { TextField("タイトル", text: $title, axis: .vertical) }
            Section { DatePicker("日時", selection: $date) }
        } send: { tries in
            if let card {
                try await store.setPlan(card, title: title, at: date, in: room, tries: tries)
            } else {
                try await store.postPlan(title, at: date, in: room, tries: tries)
            }
        }
    }
}

/// The standard form with キャンセル and 送信. Nothing reaches the chat until 送信.
private struct SendSheet<Fields: View>: View {
    @Environment(\.dismiss) private var dismiss
    let name: String
    let action: String
    let ready: Bool
    @ViewBuilder let fields: Fields
    let send: ([String]) async throws -> Void
    @State private var busy = false
    @State private var tries: [String] = []
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                fields
                if let problem { Section { Text(problem).foregroundStyle(.red) } }
            }
            .formStyle(.grouped)
            .navigationTitle(name)
            .inlineTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("キャンセル") { dismiss() }.disabled(busy) }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else { Button(action) {
                        busy = true
                        tries.append(UUID().uuidString)
                        problem = nil
                        Task {
                            defer { busy = false }
                            do { try await send(tries); dismiss() } catch { problem = error.localizedDescription }
                        }
                    }
                    .disabled(!ready) }
                }
            }
        }
        // It is on its way, so closing would not stop it.
        .interactiveDismissDisabled(busy)
        .presentationDetents([.medium, .large])
        .frame(minWidth: 320, minHeight: 300)
    }
}

/// Everything that was agreed on, in all chats.
struct PlansView: View {
    @Environment(Store.self) private var store
    @Environment(\.theme) private var theme
    @Environment(\.scenePhase) private var phase
    @State private var permission: UNAuthorizationStatus?
    /// Ticked off since this came on screen.
    @State private var finished: [UserTask] = []
    let open: (String) -> Void

    private var days: [(day: Date, plans: [Plan])] {
        Dictionary(grouping: store.plans) { Calendar.current.startOfDay(for: $0.date) }
            .sorted { $0.key < $1.key }
            .map { ($0.key, $0.value) }
    }

    var body: some View {
        let days = days
        // Those just ticked off keep their place.
        let tasks = (store.tasks.filter { t in !finished.contains { $0.id == t.id } } + finished).sorted { ($0.dueAt ?? .max, $0.id) < ($1.dueAt ?? .max, $1.id) }
        NavigationStack {
            List {
                // Whoever only received plans was never asked.
                let empty = days.isEmpty && !store.tasks.contains { $0.date != nil }
                if !empty, permission == .notDetermined {
                    Section {
                        Button("お知らせをオンにする") {
                            Task {
                                await Reminders.ask()
                                permission = await Reminders.permission()
                            }
                        }
                    } footer: { Text("予定の1時間前と、用事の時刻に、この端末でお知らせします。") }
                } else if !empty, permission == .denied {
                    Section { Text("お知らせはオフになっています。OS の設定の「通知」でオンにできます。").foregroundStyle(.secondary) }
                }
                if !tasks.isEmpty {
                    Section("用事") {
                        ForEach(tasks) { task in
                            TaskRow(task: task, isDone: finished.contains { $0.id == task.id }) { done in
                                if done { finished.append(task) }
                                // Whatever failed is as it was.
                                if await store.finish(task.id, done) != done { finished.removeAll { $0.id == task.id } }
                            }
                        }
                    }
                }
                ForEach(days, id: \.day) { day, plans in
                    Section(day.day) {
                        ForEach(plans) { plan in
                            Button { open(plan.room) } label: { row(plan) }.buttonStyle(.plain)
                        }
                    }
                }
            }
            .overlay {
                if !store.loaded {
                    ProgressView()
                } else if days.isEmpty, tasks.isEmpty {
                    ContentUnavailableView("予定はありません", systemImage: "calendar", description: Text("トークで決めた予定と、秘書に頼んだ用事が、ここに表示されます。"))
                }
            }
            .themedForm(theme)
            .navigationTitle(store.online ? "予定" : "接続中…")
            .task(id: phase) { permission = await Reminders.permission() }
            .onDisappear { finished = [] }
        }
    }

    private func row(_ plan: Plan) -> some View {
        HStack(spacing: 16) {
            Text(plan.date.clock).font(.body.monospacedDigit()).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(plan.card.title)
                Text(store.room(plan.room)?.name(for: store.me?.id ?? "") ?? "").font(.subheadline).foregroundStyle(.secondary)
            }
            Spacer()
            Image(systemName: "chevron.right").font(.footnote.bold()).foregroundStyle(.tertiary).accessibilityHidden(true)
        }
        .contentShape(.rect)
    }
}
