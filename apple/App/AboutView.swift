import AppCore
import SwiftUI

/// About: what the app does in lens mode, the pollen estimate, the region's data sources, and
/// links to the site and the source code.
struct AboutView: View {
  let region: Region
  let credits: Credits

  @Environment(\.dismiss) private var dismiss

  // The web's lens-mode wording; its dialog's text describes the explorer, which the app lacks.
  private var intro: String {
    "Scenic Route finds nicer ways to walk across \(region.inSentence). Pick a lens — trees, shelter from the rain, history, street life or low pollen — and say where you're going; it offers a few routes that trade a little time for more of what the lens looks for, and shows how much of it each one picks up. The switches beside the lenses add sun or shade, fewer hills, and whether ferries count."
  }

  private static let pollen =
    "The tree pollen overlay is an estimate, not a pollen count. It spreads each inventoried tree's expected pollen over its crown and a few dozen meters around it, colored by the kind of tree, and turns each kind on as its usual flowering season comes round on the date you pick. Canopy the tree inventories don't name is counted as the city's average mix at half weight and drawn in sage. Zoomed in, it also leans that spread up to 300 meters downwind with the hour's forecast wind from the National Weather Service. The forecast is for open ground; real streets steer and block the wind in ways this does not know. Tap a tree in its key to leave it out of the map. The Pollen lens, offered while something is in flower, walks you around the trees still switched on. On a windy hour it also counts pollen blown onto your route from trees upwind."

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
          Text(Self.pollen)
        }
        .listRowSeparator(.hidden)
        Section("\(region.name) data") {
          ForEach(credits.sources(for: region.id), id: \.label) { source in
            SourceRow(source: source)
          }
        }
        Section {
          Link(destination: URL(string: "https://scenic.hafa.cc/about")!) {
            Label("More about Scenic Route", systemImage: "info.circle")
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
