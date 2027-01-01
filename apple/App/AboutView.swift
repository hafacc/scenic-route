import AppCore
import SwiftUI

/// About: what the app does in lens mode, every region's data sources, and links to the
/// site and the source code.
struct AboutView: View {
  /// Every region.
  let regions: [Region]
  /// The data sources.
  let credits: Credits

  @Environment(\.dismiss) private var dismiss
  // Held here, since a row scrolled out of the list would forget it was open.
  @State private var unfolded: Set<String> = []

  // Lens mode in the web's words; its dialog's text describes the explorer, which the app lacks.
  private var intro: String {
    // British, as the web's, for a list with no comma before "and".
    let names = regions.map(\.inSentence).formatted(
      .list(type: .and).locale(Locale(identifier: "en_GB")))
    return
      "Pick a lens — trees, shelter from the rain, history, street life or low pollen — and say where you're going. Scenic Route offers a few routes that trade a little time for more of what the lens looks for, and shows how much of it each one picks up. The switches beside the lenses add sun or shade, fewer hills, and whether ferries count. It works in \(names)."
  }

  private var version: String {
    let info = Bundle.main.infoDictionary
    let marketing = info?["CFBundleShortVersionString"] as? String ?? "?"
    let build = info?["CFBundleVersion"] as? String ?? "?"
    return "Version \(marketing) (\(build))"
  }

  var body: some View {
    NavigationStack {
      List {
        Section {
          HStack(spacing: 12) {
            Image("BrandMark")
              .resizable()
              .frame(width: 48, height: 48)
              .clipShape(.rect(cornerRadius: 11))
              .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
              Text("Scenic Route").font(.title3.weight(.semibold))
              Text("Nicer ways to walk the city").font(.subheadline).foregroundStyle(.secondary)
            }
          }
          .accessibilityElement(children: .combine)
          Text(intro)
        }
        .listRowSeparator(.hidden)
        Section("Data sources") {
          ForEach(regions) { city in
            DisclosureGroup(city.name, isExpanded: isUnfolded(city)) {
              ForEach(credits.regions[city.id] ?? [], id: \.label) { SourceRow(source: $0) }
            }
          }
        }
        Section("All regions") {
          ForEach(credits.shared, id: \.label) { SourceRow(source: $0) }
        }
        Section {
          Link(destination: URL(string: "https://scenic.hafa.cc/about")!) {
            Label("More about Scenic Route", systemImage: "info.circle")
          }
          Link(destination: URL(string: "https://scenic.hafa.cc/privacy")!) {
            Label("Privacy policy", systemImage: "hand.raised")
          }
          Link(destination: URL(string: "https://github.com/hafacc/scenic-route")!) {
            Label("Source code", systemImage: "chevron.left.forwardslash.chevron.right")
          }
        } footer: {
          Text(version)
        }
      }
      .navigationTitle("About")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(role: .close) { dismiss() }
        }
      }
    }
    .presentationDetents([.large])
  }

  private func isUnfolded(_ city: Region) -> Binding<Bool> {
    Binding(
      get: { unfolded.contains(city.id) },
      set: { open in
        if open { unfolded.insert(city.id) } else { unfolded.remove(city.id) }
      })
  }
}

/// A source's label over its detail; a detail with a license file links to it.
private struct SourceRow: View {
  let source: Credits.Source

  var body: some View {
    VStack(alignment: .leading, spacing: 2) {
      Text(source.label).font(.subheadline.weight(.medium))
      if let url = source.licenseURL {
        Link(destination: url) {
          Text(source.detail).underline()
        }
        .font(.footnote)
        .foregroundStyle(.secondary)
      } else {
        Text(source.detail).font(.footnote).foregroundStyle(.secondary)
      }
    }
  }
}
