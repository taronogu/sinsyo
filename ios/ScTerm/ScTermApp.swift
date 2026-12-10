import SwiftUI

// The mock app has its own entry (ios/Mock). モックのアプリには、別の入口がある。
#if !SC_MOCK
@main
#endif
struct ScTermApp: SwiftUI.App {
    @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @Environment(\.scenePhase) private var phase
    @State private var away = false
    @State private var recorded = UIScreen.main.isCaptured
    private let model = try? Model()
    @StateObject private var pads = PadHost()
    @StateObject private var shell = Shell()

    var body: some Scene {
        WindowGroup {
            if let model {
                // The sizes are read while drawing: a new look redraws everything.
                // 大きさは描画のときに読む。見た目を変えたら、全てを描き直す。
                Sized()
                    .environmentObject(model)
                    .environmentObject(pads)
                    .environmentObject(shell)
                    .overlay { cover }
                    .preferredColorScheme(.dark)
                    .onAppear { model.start() }
                    .onChange(of: phase) { moved(to: $0, model) }
                    .onReceive(NotificationCenter.default.publisher(for: UIScreen.capturedDidChangeNotification)) { _ in
                        recorded = UIScreen.main.isCaptured
                    }
            } else {
                // Nothing can be tried from here: say what the user can do outside the app.
                // ここから試せることはない。アプリの外でできることを伝える。
                Text(t("起動失敗。端末空容量確認後ー再起動")).font(Term.body).foregroundColor(Term.text).padding()
                    .frame(maxWidth: .infinity, maxHeight: .infinity).background(Term.back)
            }
        }
    }

    // Hides the contents from the app switcher, and from a recording or a
    // mirrored display (spec 7.7). iOS offers no way to stop a still shot.
    // アプリ切り替えの画面、画面収録、ミラーリングに中身を出さない（仕様 7.7）。
    // 静止画の撮影を止める手段は、iOS にない。
    @ViewBuilder private var cover: some View {
        if phase != .active {
            Term.back.ignoresSafeArea()
        } else if hidesFromRecording, recorded {
            ZStack {
                Term.back.ignoresSafeArea()
                Text(R.recordedCover).font(Term.body).foregroundColor(Term.warn)
            }
        }
    }

    // Test builds are recorded on purpose. 試験版は、確認のために収録する。
    private var hidesFromRecording: Bool {
        #if SC_TEST
        return false
        #else
        return true
        #endif
    }

    // The app runs only while open: it locks in the background. A system
    // dialog only makes it inactive, which must not lock it.
    // アプリは開いている間だけ動き、裏に回ると施錠する。OS のダイアログでは
    // 非アクティブになるだけなので、施錠しない。
    private func moved(to phase: ScenePhase, _ model: Model) {
        if phase == .background {
            model.leave()
            away = true
            return
        }
        if phase == .active, away {
            away = false
            model.start()
        }
    }
}

final class AppDelegate: NSObject, UIApplicationDelegate {
    // Other vendors' keyboards could record what is typed.
    // 他社製のキーボードは、入力を記録できる。
    func application(
        _ application: UIApplication,
        shouldAllowExtensionPointIdentifier identifier: UIApplication.ExtensionPointIdentifier
    ) -> Bool {
        identifier != .keyboard
    }
}

/// The screens, drawn again from nothing when the sizes change.
/// 画面。大きさを変えたら、最初から描き直す。
struct Sized: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        let awake = model.staysAwake

        Root().id(model.look).modifier(Crt())
            .onAppear { UIApplication.shared.isIdleTimerDisabled = awake }
            .onChange(of: awake) { UIApplication.shared.isIdleTimerDisabled = $0 }
    }
}

struct Root: View {
    @EnvironmentObject private var model: Model

    var body: some View {
        switch model.screen {
        case .setup: SetupScreen().id(model.setupRound)
        case .lock: LockScreen()
        case let .busy(text): BusyScreen(text: text)
        case .contacts: ContactsScreen()
        case .kxRole: KxRoleScreen()
        case .kxShow: KxShowScreen()
        case .kxPick: KxPickScreen()
        case .kxInput: KxInputScreen()
        case .kxVerify: KxVerifyScreen()
        case .kxName: KxNameScreen()
        case let .chat(contact, label): ChatScreen(contact: contact, label: label)
        case .mailboxes: MailboxScreen()
        case .scan: ScanScreen()
        case .settings: SettingsScreen()
        case .reroute: RerouteScreen()
        case .add: AddScreen()
        case .qrRole: QrRoleScreen()
        case .qrShow: QrShowScreen()
        case .invites: InvitesScreen()
        case let .inviteShow(invite): InviteShowScreen(invite: invite)
        case .inviteOpen: InviteOpenScreen()
        case .inviteDigits: InviteDigitsScreen()
        case .enrolWait: EnrolWaitScreen()
        case let .contact(id): ContactScreen(id: id)
        case let .compare(id): CompareScreen(id: id)
        case let .introduce(id): IntroduceScreen(id: id)
        case .offers: OffersScreen()
        case let .offerName(offer): OfferNameScreen(offer: offer)
        case .groupNew: GroupNewScreen()
        case let .groupInvite(group): GroupInviteScreen(group: group)
        case let .group(chat, name): GroupScreen(chat: chat, name: name)
        case let .groupInfo(chat, name): GroupInfoScreen(chat: chat, name: name)
        case let .groupAdd(chat, name): GroupAddScreen(chat: chat, name: name)
        case .broadcast: BroadcastScreen()
        case let .picture(back): PictureScreen(back: back)
        case .passcode: PasscodeScreen()
        case .publicAdd: PublicAddScreen()
        case let .mailboxDrop(index, mailbox): MailboxDropScreen(index: index, mailbox: mailbox)
        case .keeperSetup: KeeperSetupScreen()
        case .keeper: KeeperScreen()
        case .keeperLeave: KeeperLeaveScreen()
        case .lockErase: LockEraseScreen()
        case .modeChoice: ModeScreen()
        case .relay: RelayScreen()
        case let .help(page): HelpScreen(page: page)
        case let .licenses(at): LicensesScreen(at: at)
        case let .licenseText(index): LicenseTextScreen(index: index)
        case let .voiceSetup(back): VoiceSetupScreen(back: back)
        case let .record(back): RecordScreen(back: back)
        case let .reason(purpose, back): ReasonScreen(purpose: purpose, back: back)
        }
    }
}
