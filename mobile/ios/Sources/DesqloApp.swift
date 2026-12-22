import SwiftUI

@main
struct DesqloApp: App {
    var body: some Scene {
        WindowGroup { InventoryView() }
    }
}

private enum Palette {
    static let navy = Color(red: 0.046, green: 0.09, blue: 0.15)
    static let mint = Color(red: 0.37, green: 0.94, blue: 0.80)
    static let accent = Color(uiColor: UIColor { trait in
        trait.userInterfaceStyle == .dark ? UIColor(mint) : UIColor(red: 0, green: 0.39, blue: 0.36, alpha: 1)
    })
}

private struct Brand: View {
    var body: some View {
        HStack(spacing: 10) {
            Canvas { context, _ in
                for i in 0...1 {
                    let x = CGFloat(i * 16)
                    var p = Path()
                    p.move(to: CGPoint(x: x, y: 10))
                    p.addLine(to: CGPoint(x: x + 14, y: 1))
                    p.addLine(to: CGPoint(x: x + 14, y: 26))
                    p.addLine(to: CGPoint(x: x, y: 35))
                    p.closeSubpath()
                    context.fill(p, with: .color(i == 1 ? Palette.mint : .cyan))
                }
            }.frame(width: 30, height: 36).accessibilityHidden(true)
            Text("Desqlo").font(.title.bold()).foregroundColor(.white)
        }
    }
}

private enum Scope: String, CaseIterable {
    case all = "All", online = "Online", offline = "Offline", quarantined = "Quarantined"
    var symbol: String {
        switch self {
        case .online: return "checkmark.circle.fill"
        case .offline: return "minus.circle"
        case .quarantined: return "exclamationmark.shield.fill"
        case .all: return "square.grid.2x2"
        }
    }
}

private extension Device {
    var status: Scope { quarantined ? .quarantined : online ? .online : .offline }
    var name: String { label.isEmpty ? hostname : label }
    var statusLabel: some View {
        HStack(spacing: 5) {
            Image(systemName: status.symbol).accessibilityHidden(true)
            Text(verbatim: status.rawValue).fixedSize(horizontal: false, vertical: true)
        }
        .font(.subheadline.weight(.medium))
        .foregroundColor(quarantined ? .red : online ? Palette.accent : .secondary)
    }
    static var examples: [Device] {
        [
            Device(id: "1", label: "Studio Mac", hostname: "studio.local", os: "macOS", online: true,
                   quarantined: false, capabilities: ["Desktop", "Clipboard", "Files"]),
            Device(id: "2", label: "Build server", hostname: "build.local", os: "Ubuntu", online: true,
                   quarantined: false, capabilities: ["Terminal", "Files"]),
            Device(id: "3", label: "Travel laptop", hostname: "travel.local", os: "Linux", online: false,
                   quarantined: false, capabilities: []),
            Device(id: "4", label: "Lab workstation", hostname: "lab.local", os: "Ubuntu", online: false,
                   quarantined: true, capabilities: [])
        ]
    }
}

private struct InventoryView: View {
    @Environment(\.scenePhase) private var phase
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var server = ""
    @State private var username = ""
    @State private var password = ""
    @State private var client: MobileClient?
    @State private var devices: [Device] = []
    @State private var busy = false
    @State private var message = ""
    @State private var demo = false
    @State private var scope = Scope.all
    @State private var query = ""
    @State private var refreshed: Date?
    private static let worker = DispatchQueue(label: "io.desqlo.inventory", qos: .userInitiated)

    init() {
        if ProcessInfo.processInfo.arguments.contains("--demo") {
            _devices = State(initialValue: Device.examples)
            _demo = State(initialValue: true)
        }
    }

    var body: some View {
        Group {
            if demo || refreshed != nil {
                NavigationStack { fleet }
            } else {
                login
            }
        }
        .tint(Palette.accent)
        .opacity(phase == .active ? 1 : 0)
        .onChange(of: phase) { if $0 == .background { disconnect() } }
    }

    private var login: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                Brand().padding(.bottom, 4)
                Text("Find your computers").font(.title2.bold()).foregroundColor(.white)
                Text("Use a trusted test server only. This preview displays devices but signs in with owner access. Backgrounding clears this app’s session.")
                    .font(.subheadline).foregroundColor(.white.opacity(0.86)).fixedSize(horizontal: false, vertical: true)
                VStack(alignment: .leading, spacing: 12) {
                    field("Server address", icon: "globe") {
                        TextField("Server address", text: $server, prompt: Text(verbatim: "https://desk.example.com"))
                            .keyboardType(.URL).accessibilityLabel("Server address")
                    }
                    field("Username", icon: "person") {
                        TextField("Username", text: $username).textContentType(.username)
                    }
                    field("Password", icon: "lock") {
                        SecureField("Password", text: $password).textContentType(.password)
                            .onSubmit { if ready { load() } }
                    }
                }
                .textInputAutocapitalization(.never).autocorrectionDisabled()
                .disabled(busy)
                if !message.isEmpty {
                    Label(message, systemImage: "exclamationmark.circle")
                        .foregroundStyle(.white).font(.callout)
                }
                Button(action: load) {
                    HStack {
                        if busy { ProgressView().tint(Palette.navy) }
                        Text(busy ? "Connecting…" : "View devices").font(.headline)
                    }.frame(maxWidth: .infinity, minHeight: 48)
                        .foregroundColor(Palette.navy)
                        .background(Palette.mint.opacity(ready || busy ? 1 : 0.65), in: RoundedRectangle(cornerRadius: 14))
                }.disabled(!ready)
                Button {
                    disconnect()
                    devices = Device.examples
                    demo = true
                } label: {
                    Label("Explore offline demo", systemImage: "play.circle")
                        .frame(maxWidth: .infinity, minHeight: 44).foregroundColor(Palette.mint)
                }.disabled(busy)
            }
            .frame(maxWidth: 460).padding(22).frame(maxWidth: .infinity)
        }
        .scrollDismissesKeyboard(.interactively)
        .background(LinearGradient(colors: [Color(red: 0.05, green: 0.21, blue: 0.25), Palette.navy, Palette.navy],
                                   startPoint: .topTrailing, endPoint: .bottomLeading).ignoresSafeArea())
    }

    private var ready: Bool { !busy && !server.isEmpty && !username.isEmpty && !password.isEmpty }

    private func field<Content: View>(_ name: String, icon: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 5) {
            Text(name).font(.subheadline.bold()).foregroundColor(.white).accessibilityHidden(true)
            HStack {
                Image(systemName: icon).foregroundColor(.secondary).frame(width: 24).accessibilityHidden(true)
                content().frame(minHeight: 46)
            }.padding(.horizontal, 12).background(Color(uiColor: .secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 12))
        }
    }

    private var matches: [Device] {
        devices.filter { item in
            (scope == .all || item.status == scope) &&
            (query.isEmpty || [item.name, item.hostname, item.os].contains { $0.localizedCaseInsensitiveContains(query) })
        }
    }

    private var fleet: some View {
        let results = matches
        return List {
            Section {
                VStack(alignment: .leading, spacing: 8) {
                    Label(demo ? "Offline demo · Sample data" : server, systemImage: demo ? "play.circle" : "lock.fill")
                        .font(.subheadline).foregroundColor(Palette.mint)
                    Text("\(devices.filter { $0.status == .online }.count) of \(devices.count) online")
                        .font(.title2.bold()).foregroundColor(.white)
                    if let refreshed {
                        Text("Updated \(refreshed, style: .time)").font(.footnote).foregroundColor(.white)
                    }
                }.padding(16).frame(maxWidth: .infinity, alignment: .leading)
                    .listRowInsets(EdgeInsets()).listRowBackground(Palette.navy)
            }
            Section {
                Menu {
                    Picker("Status", selection: $scope) {
                        ForEach(Scope.allCases, id: \.self) { item in
                            Label(item.rawValue, systemImage: item.symbol).tag(item)
                        }
                    }
                } label: {
                    HStack {
                        Label(scope.rawValue, systemImage: "line.3.horizontal.decrease.circle")
                        Spacer()
                        Text("\(results.count)")
                        Image(systemName: "chevron.down")
                    }.frame(minHeight: 44)
                }.accessibilityLabel("Filter devices").accessibilityValue(scope.rawValue)
                if results.isEmpty {
                    if devices.isEmpty {
                        Text("No devices enrolled. Add a computer from Desqlo Server.")
                    } else {
                        Button("No matches. Clear filters") { scope = .all; query = "" }.frame(minHeight: 44)
                    }
                } else {
                    ForEach(results, id: \.id) { device in
                        NavigationLink {
                            DeviceDetails(
                                device: device,
                                dashboard: demo ? nil : URL(string: server.trimmingCharacters(in: .whitespacesAndNewlines)),
                                disconnect: disconnect
                            )
                        } label: {
                            VStack(alignment: .leading, spacing: 4) {
                                Text(verbatim: device.name).font(.headline)
                                if typeSize.isAccessibilitySize {
                                    device.statusLabel
                                    Text(verbatim: device.os).font(.subheadline).foregroundColor(.secondary)
                                } else {
                                    HStack(spacing: 10) {
                                        device.statusLabel.layoutPriority(1)
                                        Text(verbatim: device.os).font(.subheadline).foregroundColor(.secondary)
                                    }
                                }
                            }
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.vertical, 3)
                        }
                    }
                }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            // Allow the final row to scroll clear of the floating search field.
            if #available(iOS 26, *) {
                Color.clear.frame(height: 52).accessibilityHidden(true)
            }
        }
        .searchable(text: $query, prompt: "Search devices")
        .navigationTitle("Devices")
        .toolbar {
            ToolbarItem(placement: .navigationBarLeading) {
                Button(demo ? "Exit demo" : "Sign out", action: disconnect)
            }
            if !demo {
                ToolbarItem(placement: .navigationBarTrailing) {
                    if busy { ProgressView() }
                    else { Button(action: load) { Label("Refresh", systemImage: "arrow.clockwise") } }
                }
            }
        }
    }

    private func disconnect() {
        if let active = client { Self.worker.async { try? active.signOut() } }
        client = nil
        devices = []
        server = ""
        username = ""
        password = ""
        busy = false
        message = ""
        query = ""
        scope = .all
        demo = false
        refreshed = nil
    }

    private func load() {
        guard !busy else { return }
        let login = client == nil
        let user = username
        let secret = password
        password = ""
        guard let active = client ?? (try? MobileClient(server: server)) else {
            server = ""
            message = "Enter an HTTPS address without a path or credentials."
            return
        }
        client = active
        busy = true
        message = ""
        Self.worker.async {
            let result = Result {
                if login { try active.signIn(username: user, password: secret) }
                return try active.devices()
            }
            DispatchQueue.main.async {
                guard client === active else { return }
                busy = false
                switch result {
                case .success(let list): devices = list; refreshed = Date()
                case .failure(let error):
                    let address = server
                    disconnect()
                    server = address
                    username = user
                    switch error {
                    case ClientError.Unauthorized: message = "Check your credentials and sign in again."
                    case ClientError.RateLimited: message = "Too many attempts. Try again later."
                    case ClientError.Transport: message = "Check the network and HTTPS certificate."
                    default: message = "Unable to load devices. Check the Desqlo server address."
                    }
                }
            }
        }
    }
}

private struct DeviceDetails: View {
    let device: Device
    let dashboard: URL?
    let disconnect: () -> Void
    @Environment(\.openURL) private var openURL
    @State private var confirming = false

    var body: some View {
        List {
            Section {
                Text(verbatim: device.name).font(.title2.bold())
                device.statusLabel
                LabeledContent("Hostname", value: device.hostname)
                LabeledContent("System", value: device.os)
                LabeledContent("Device ID", value: device.id)
            }
            Section("Reported capabilities") {
                if device.capabilities.isEmpty { Text("None reported").foregroundColor(.secondary) }
                ForEach(device.capabilities.indices, id: \.self) { index in
                    Text(verbatim: device.capabilities[index])
                }
            }
            if let dashboard, dashboard.scheme == "https", dashboard.host != nil, dashboard.user == nil,
               dashboard.password == nil, dashboard.query == nil, dashboard.fragment == nil,
               dashboard.path.isEmpty || dashboard.path == "/" {
                Section {
                    Button { confirming = true } label: {
                        Label("Open dashboard in browser", systemImage: "safari").frame(minHeight: 44)
                    }
                    .confirmationDialog("Leave Desqlo?", isPresented: $confirming, titleVisibility: .visible) {
                        Button("Clear session and open browser") {
                            let open = openURL
                            disconnect()
                            open(dashboard)
                        }
                        Button("Cancel", role: .cancel) {}
                    } message: {
                        Text("This clears your local session and opens \(dashboard.absoluteString) with the browser’s own sign-in.")
                    }
                } footer: {
                    Text("The browser uses a separate sign-in. The app requests server logout, which requires a connection.")
                }
            }
        }.navigationTitle(dashboard == nil ? "Demo device" : "Device details").navigationBarTitleDisplayMode(.inline)
    }
}
