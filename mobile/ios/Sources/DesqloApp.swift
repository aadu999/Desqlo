import SwiftUI

@main
struct DesqloApp: App {
    var body: some Scene {
        WindowGroup { InventoryView() }
    }
}

private struct InventoryView: View {
    @Environment(\.scenePhase) private var phase
    @State private var server = ""
    @State private var username = ""
    @State private var password = ""
    @State private var client: MobileClient?
    @State private var devices: [Device] = []
    @State private var busy = false
    @State private var message = ""
    private static let worker = DispatchQueue(label: "io.desqlo.inventory", qos: .userInitiated)

    var body: some View {
        NavigationStack {
            Form {
                if client == nil {
                    Section("Desqlo server") {
                        TextField("https://desk.example.com", text: $server)
                            .keyboardType(.URL)
                        TextField("Username", text: $username).textContentType(.username)
                        SecureField("Password", text: $password).textContentType(.password)
                    }
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    if !message.isEmpty { Text(message).foregroundStyle(.red) }
                    Section {
                        Button("View devices", action: load)
                            .disabled(server.isEmpty || username.isEmpty || password.isEmpty)
                    } footer: {
                        Text("Use a trusted server. Leaving the app signs you out.")
                    }
                } else {
                    Section {
                        Text(verbatim: server)
                        HStack {
                            Button("Refresh", action: load).disabled(busy)
                            Spacer()
                            if busy { ProgressView() }
                            Spacer()
                            Button("Sign out", action: disconnect)
                        }.buttonStyle(.borderless)
                    }
                    if !busy && devices.isEmpty { Text("No enrolled devices") }
                    if !devices.isEmpty {
                        Section("\(devices.filter { $0.online }.count) of \(devices.count) online") {
                            ForEach(devices.indices, id: \.self) { index in
                                let device = devices[index]
                                VStack(alignment: .leading, spacing: 6) {
                                    Text(verbatim: device.label).font(.headline)
                                    Text("\(device.hostname) · \(device.os)").foregroundStyle(.secondary)
                                    Text(device.quarantined ? "Quarantined" : device.online ? "Online" : "Offline")
                                        .font(.subheadline.bold())
                                        .foregroundColor(device.quarantined ? .red : .teal)
                                }.padding(.vertical, 6)
                            }
                        }
                    }
                }
            }
            .navigationTitle(client == nil ? "Sign in" : "Devices")
        }
        .tint(.teal)
        .opacity(phase == .active ? 1 : 0)
        .onChange(of: phase) { if $0 == .background { disconnect() } }
    }

    private func disconnect() {
        if let active = client { Self.worker.async { try? active.signOut() } }
        client = nil
        devices = []
        password = ""
        busy = false
        message = ""
    }

    private func load() {
        guard !busy else { return }
        let login = client == nil
        let user = username
        let secret = password
        password = ""
        guard let active = client ?? (try? MobileClient(server: server)) else {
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
                case .success(let list): devices = list
                case .failure(let error):
                    disconnect()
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
