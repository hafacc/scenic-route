import AppCore
import SwiftUI

/// Settings: the walks remembered, how much of the map to keep offline, and the regions
/// downloaded whole.
struct SettingsView: View {
  let offline: OfflineData
  let regions: Regions
  let walks: WalkHistory
  let recorder: WalkRecorder
  /// Opens scrolled to the downloaded regions, for a debug launch's screenshots.
  let showDownloads: Bool

  @Environment(\.dismiss) private var dismiss
  /// Read once the screen shows, off the main thread.
  @State private var settings: OfflineSettings?
  @State private var askingCellular: Region?
  @State private var askingClear = false

  init(
    offline: OfflineData, regions: Regions, walks: WalkHistory, recorder: WalkRecorder,
    showDownloads: Bool = false
  ) {
    self.offline = offline
    self.regions = regions
    self.walks = walks
    self.recorder = recorder
    self.showDownloads = showDownloads
  }

  var body: some View {
    NavigationStack {
      ScrollViewReader { scroller in
        Form {
          WalksSection(walks: walks, recorder: recorder)
          Section {
            if let settings {
              Picker("Keep", selection: Binding(get: { settings.coverage }, set: settings.choose)) {
                ForEach(CoverageChoice.all) { choice in
                  VStack(alignment: .leading, spacing: 2) {
                    Text(choice.label)
                    Text(choice.detail).font(.footnote).foregroundStyle(.secondary)
                  }
                  .tag(choice.id)
                }
              }
              .pickerStyle(.inline)
              .labelsHidden()
              TextAndButton {
                Text(settings.usageLine)
                  .foregroundStyle(.secondary)
                  .monospacedDigit()
                  .frame(maxWidth: .infinity, alignment: .leading)
                Button(role: .destructive) {
                  askingClear = true
                } label: {
                  Text("Clear stored maps").multilineTextAlignment(.leading)
                }
                .buttonStyle(.borderless)
                .alert("Clear stored maps?", isPresented: $askingClear) {
                  Button("Clear", role: .destructive) { settings.clear() }
                  Button("Cancel", role: .cancel) {}
                } message: {
                  Text(
                    "This erases the maps kept from places you have looked at. Downloaded regions stay."
                  )
                }
              }
            } else {
              ProgressView()
                .frame(maxWidth: .infinity)
            }
          } header: {
            Text("Offline maps")
          } footer: {
            Text(
              "Ground you have looked at is kept, so a walk works with no signal. The routes themselves are always kept."
            )
          }
          Section {
            ForEach(regions.cities) { region in
              row(region)
            }
          } header: {
            Text("Downloaded regions")
          } footer: {
            Text("These settings are kept on this device.")
          }
        }
        .task {
          guard showDownloads, let last = regions.cities.last else { return }
          // Once the sheet has laid its rows out.
          try? await Task.sleep(for: .milliseconds(600))
          scroller.scrollTo(last.id, anchor: .bottom)
        }
      }
      .navigationTitle("Settings")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .cancellationAction) {
          Button(role: .close) { dismiss() }
        }
      }
      .confirmationDialog(
        cellularQuestion, isPresented: askingCellularShown, titleVisibility: .visible,
        presenting: askingCellular
      ) { region in
        Button("Download") { offline.downloads.start(region.id, wifiOnly: false) }
        Button("Wait for Wi-Fi") { offline.downloads.start(region.id, wifiOnly: true) }
      }
    }
    .presentationDetents([.large])
    .task {
      offline.downloads.reload()
      let settings = await OfflineSettings.load(store: offline.store)
      self.settings = settings
      await settings.measure(regions.cities.map(\.id))
    }
    .onChange(of: offline.downloads.running) { settings?.reloadUsage() }
  }

  private var askingCellularShown: Binding<Bool> {
    Binding {
      askingCellular != nil
    } set: {
      if !$0 { askingCellular = nil }
    }
  }

  private var cellularQuestion: String {
    guard let region = askingCellular, let bytes = settings?.sizes[region.id] else {
      return "Download over cellular?"
    }
    return "Download about \(wholeMegabytes(bytes)) MB over cellular?"
  }

  @ViewBuilder private func row(_ region: Region) -> some View {
    let state = DownloadRow.of(
      region.id, downloaded: offline.downloads.downloaded, running: offline.downloads.running,
      sizes: settings?.sizes ?? [:], expensive: offline.expensive)
    switch state {
    case .available:
      Button {
        if offline.expensive {
          askingCellular = region
        } else {
          offline.downloads.start(region.id, wifiOnly: true)
        }
      } label: {
        RegionLine(name: region.name, detail: state.detail, status: .downloads)
      }
      .tint(.primary)
    case .downloading(let received, let total):
      VStack(alignment: .leading, spacing: 6) {
        HStack(alignment: .firstTextBaseline) {
          Text(region.name)
          Spacer()
          Button("Cancel") { offline.downloads.cancel(region.id) }
            .buttonStyle(.borderless)
        }
        ProgressView(value: Double(received), total: Double(max(total, 1)))
        Text(state.detail).font(.footnote).foregroundStyle(.secondary).monospacedDigit()
      }
    case .partial:
      // Finished as an update, so a stop leaves what is kept.
      Button {
        let kept = offline.downloads.downloaded.first { $0.region == region.id }
        offline.downloads.start(region.id, wifiOnly: kept?.wifiOnly ?? true, update: true)
      } label: {
        RegionLine(name: region.name, detail: state.detail, status: .downloads)
      }
      .tint(.primary)
      .swipeActions {
        Button("Remove download", role: .destructive) { offline.downloads.remove(region.id) }
      }
      .contextMenu {
        Button("Remove download", systemImage: "trash", role: .destructive) {
          offline.downloads.remove(region.id)
        }
      }
    case .downloaded, .waitingForWiFi, .updating:
      let whole = if case .downloaded = state { true } else { false }
      RegionLine(name: region.name, detail: state.detail, status: whole ? .downloaded : nil)
        .swipeActions {
          Button("Remove download", role: .destructive) { offline.downloads.remove(region.id) }
        }
        .contextMenu {
          Button("Remove download", systemImage: "trash", role: .destructive) {
            offline.downloads.remove(region.id)
          }
        }
    }
  }
}

/// A region's name over its download state, and a sign of what a tap does or that it is all here.
private struct RegionLine: View {
  enum Status {
    case downloads, downloaded
  }

  let name: String
  let detail: String
  let status: Status?

  var body: some View {
    HStack(spacing: 8) {
      VStack(alignment: .leading, spacing: 2) {
        Text(name)
        Text(detail).font(.footnote).foregroundStyle(.secondary)
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      Group {
        switch status {
        case .downloads:
          Image(systemName: "arrow.down.circle").foregroundStyle(Color.accentColor)
        case .downloaded:
          Image(systemName: "checkmark.circle.fill").foregroundStyle(.secondary)
        case nil: EmptyView()
        }
      }
      .imageScale(.large)
      .accessibilityHidden(true)
    }
    .contentShape(.rect)
  }
}

/// A row's text and its button side by side, or one over the other when the text is too large.
private struct TextAndButton<Content: View>: View {
  @ViewBuilder let content: Content

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(alignment: .firstTextBaseline) { content }
      VStack(alignment: .leading, spacing: 8) { content }
    }
  }
}

/// The History section, as the web's settings-walks-section.svelte: the switch, whether walks are
/// remembered with the app closed too, the count, and Forget.
private struct WalksSection: View {
  private static let caption =
    "The streets you walk are remembered on this iPhone alone — never synced or sent — so a route can prefer familiar streets or new ones. Allow location Always and they are remembered with the app closed too, only while your iPhone senses you walking."

  let walks: WalkHistory
  let recorder: WalkRecorder
  @State private var askingForget = false

  var body: some View {
    Section {
      Toggle(
        "Remember where I walk",
        isOn: Binding(get: { walks.remembering }, set: { walks.setRemembering($0) }))
      if walks.remembering {
        TextAndButton {
          Text(stateLine)
            .font(.footnote)
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
          if let action = recorder.access.action {
            Button(buttonTitle(action)) {
              if action == .ask {
                recorder.ask()
              } else {
                UIApplication.shared.open(URL(string: UIApplication.openSettingsURLString)!)
              }
            }
            .font(.footnote.weight(.semibold))
            .buttonStyle(.borderless)
          }
        }
      }
      TextAndButton {
        Text(rememberedLine(walks.count))
          .foregroundStyle(.secondary)
          .monospacedDigit()
          .frame(maxWidth: .infinity, alignment: .leading)
        Button(role: .destructive) {
          askingForget = true
        } label: {
          Text("Forget my walks").multilineTextAlignment(.leading)
        }
        .buttonStyle(.borderless)
        .disabled(walks.count == 0 && walks.waiting == 0)
        .alert("Forget your walk history?", isPresented: $askingForget) {
          Button("Forget", role: .destructive) { walks.forget() }
          Button("Cancel", role: .cancel) {}
        } message: {
          Text("This erases every street remembered on this device. It can't be undone.")
        }
      }
      if walks.forgetFailed {
        Text("Your walks couldn't be forgotten. Try again.")
          .font(.footnote)
          .foregroundStyle(.red)
      }
    } header: {
      Text("History")
    } footer: {
      Text(Self.caption)
    }
  }

  private var stateLine: String {
    if recorder.access.background {
      "Remembering with the app closed too, while you walk."
    } else if recorder.access.location == .refused {
      "Location is off for Scenic Route, so nothing is remembered."
    } else {
      "Remembering only while the app is open."
    }
  }

  private func buttonTitle(_ action: WalkAccess.Action) -> String {
    if action == .openSettings {
      "Open Settings"
    } else if recorder.access.next == .motion {
      "Allow Motion"
    } else {
      "Allow Always"
    }
  }
}
