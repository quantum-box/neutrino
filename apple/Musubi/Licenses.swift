import SwiftUI

/// Parts of this app that others made, and the terms that came with them. Written by licenses/collect.py.
struct License: Decodable {
    let names: [String]
    let text: String

    var title: String { names.prefix(3).joined(separator: "、") + (names.count > 3 ? " ほか\(names.count - 3)件" : "") }

    static func all() -> [License] {
        guard let url = Bundle.main.url(forResource: "licenses", withExtension: "json"), let data = try? Data(contentsOf: url) else { return [] }
        return (try? JSONDecoder().decode([License].self, from: data)) ?? []
    }
}

struct LicensesView: View {
    @State private var all: [License] = []

    var body: some View {
        List {
            Section {
                // By place: one part can come with several texts, so its name is there more than once.
                ForEach(all.indices, id: \.self) { place in
                    NavigationLink(all[place].title) { LicenseView(license: all[place]) }
                }
            } header: {
                Text("このアプリは、次のソフトウェアを使っています。").textCase(nil)
            }
        }
        .navigationTitle("ライセンス")
        .inlineTitle()
        .task { if all.isEmpty { all = License.all() } }
    }
}

private struct LicenseView: View {
    let license: License

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                Text(license.names.joined(separator: "、")).font(.headline)
                Text(license.text).font(.footnote)
            }
            .textSelection(.enabled)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding()
        }
        .navigationTitle("ライセンス")
        .inlineTitle()
    }
}
