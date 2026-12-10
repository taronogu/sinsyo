package app.sc.term

import android.app.KeyguardManager
import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import uniffi.sc_ffi.TorProgress
import uniffi.sc_ffi.torProgress
import uniffi.sc_ffi.ActivityRow
import uniffi.sc_ffi.App
import uniffi.sc_ffi.AppException
import uniffi.sc_ffi.BridgeHelper
import uniffi.sc_ffi.Change
import uniffi.sc_ffi.ChangeListener
import uniffi.sc_ffi.ContactRow
import uniffi.sc_ffi.EnrolPhase
import uniffi.sc_ffi.Fallback
import uniffi.sc_ffi.GroupRow
import uniffi.sc_ffi.KeeperReach
import uniffi.sc_ffi.ImeDict
import uniffi.sc_ffi.InboxState
import uniffi.sc_ffi.KanaKeys
import uniffi.sc_ffi.InviteRow
import uniffi.sc_ffi.JoinProgress
import uniffi.sc_ffi.KeeperStatus
import uniffi.sc_ffi.OfficialEntry
import uniffi.sc_ffi.OwnedMailbox
import uniffi.sc_ffi.MemberRow
import uniffi.sc_ffi.MessageRow
import uniffi.sc_ffi.OfferRow
import uniffi.sc_ffi.Phase
import uniffi.sc_ffi.LocalStatus
import uniffi.sc_ffi.Mode
import uniffi.sc_ffi.PictureRow
import uniffi.sc_ffi.ReceiptMode
import uniffi.sc_ffi.ScanRow
import uniffi.sc_ffi.VoicePreset
import uniffi.sc_ffi.VoiceRecorder
import uniffi.sc_ffi.ScannedKind
import uniffi.sc_ffi.isOnionAddress
import uniffi.sc_ffi.Delivery
import uniffi.sc_ffi.scannedKind
import uniffi.sc_ffi.snowflakeBridges
import uniffi.sc_ffi.textMaxBytes
import java.nio.ByteBuffer
import java.util.UUID

/** A device function the OS asks the user about. OS が利用者に尋ねる端末の機能。 */
enum class Purpose {
    CAMERA,
    MICROPHONE,
}

/** A wait the user may end with "stop". 利用者が「中止」で打ち切れる待ち。 */
enum class Stoppable {
    /** The first connection to Tor: a new device, or the mailbox. Tor への最初の接続。新しい端末と、預かり役。 */
    CONNECTION,

    /** The other device of a key exchange. 鍵交換の相手の端末。 */
    EXCHANGE,

    /** A registration at a public mailbox, until its solution is sent. 公開の預かり役への登録。解を送るまで。 */
    JOIN,
}

/** Which screen is shown. 表示する画面。 */
sealed interface Screen {
    data object Setup : Screen
    data object Lock : Screen
    data class Busy(val text: String) : Screen
    data object Contacts : Screen
    data object KxRole : Screen
    data object KxShow : Screen
    data object KxPick : Screen
    data object KxInput : Screen
    data object KxVerify : Screen
    data object KxName : Screen
    data class Chat(val contact: Long, val label: String) : Screen
    data object Mailboxes : Screen
    data object Settings : Screen
    data object Reroute : Screen

    /** The ways to register a contact (spec 14). 連絡先の登録方法の一覧。 */
    data object Add : Screen
    data object QrRole : Screen

    /** QR codes on show; see [Model.qrCodes]. QR を表示中。 */
    data object QrShow : Screen

    /** The camera reads QR codes. カメラで QR を読む。 */
    data object Scan : Screen
    data object Invites : Screen
    data class InviteShow(val invite: InviteRow) : Screen
    data object InviteOpen : Screen
    data object InviteDigits : Screen

    /** An exchange over Tor runs; see [Model.enrolText]. Tor の上の交換が進行中。 */
    data object EnrolWait : Screen
    data class Contact(val contact: Long) : Screen
    data class Compare(val contact: Long) : Screen
    data class Introduce(val contact: Long) : Screen
    data object Offers : Screen
    data class OfferName(val offer: OfferRow) : Screen
    data object GroupNew : Screen
    data class GroupInvite(val group: GroupRow) : Screen
    data class Group(val chat: Long, val name: String) : Screen
    data class GroupInfo(val chat: Long, val name: String) : Screen
    data class GroupAdd(val chat: Long, val name: String) : Screen
    data object Broadcast : Screen
    data class Picture(val back: Screen) : Screen
    data object Passcode : Screen

    data class Help(val page: Int) : Screen

    /** The components shipped with the app; `at` is the row to return to. 同梱した部品の一覧。`at` は、戻ったときに見せる行。 */
    data class Licenses(val at: Int?) : Screen

    /** Why the app wants a device function, before the OS asks. 端末の機能を使う理由。OS が尋ねる前に出す。 */
    data class Reason(val purpose: Purpose, val back: Screen) : Screen

    /** The licence texts of one component. 部品 1 つのライセンス文。 */
    data class LicenseText(val index: Int) : Screen
    data object ShareApp : Screen

    /** A public mailbox is added by its address (spec 6.5). 公開の預かり役を、アドレスで追加する。 */
    data object PublicAdd : Screen

    /** Asks before a mailbox is given up. 預かり役をやめる前に確かめる。 */
    data class MailboxDrop(val index: Int, val mailbox: OwnedMailbox) : Screen

    /** The device is set up as a mailbox only (spec 6.1). この端末を、預かり専用にする。 */
    data object KeeperSetup : Screen

    /** The mailbox this device keeps. この端末が動かしている預かり役。 */
    data object Keeper : Screen

    /** Asks before the mailbox is erased. 預かり役を消す前に確かめる。 */
    data object KeeperLeave : Screen

    /** Asks before a vault that cannot be opened is erased. 開けなくなった保存領域を消す前に確かめる。 */
    data object LockErase : Screen

    /** Tor or local mode (spec 18.1). Tor か、ローカルモードか。 */
    data object ModeChoice : Screen

    /** What this device carries in local mode (spec 18.5). ローカルモードで、この端末が運んでいるもの。 */
    data object Relay : Screen

    /** The voice to send in is chosen, at first use or from the settings. 送る声を選ぶ。初回、または設定から。 */
    data class VoiceSetup(val back: Screen) : Screen

    /** A voice message is being recorded for the chat behind. 後ろのトークのために、音声を録音中。 */
    data class Record(val back: Screen) : Screen
}

/**
 * What the reader was opened for: a code of another kind is refused, so a
 * swapped code cannot pair a mailbox or start an exchange unasked.
 * 読み取りを開いた用途。別の種類の QR は断る（すり替えで預かり役を組ませない）。
 */
enum class ScanFor { Exchange, Invite, Mailbox }

/** Where the peer of an exchange is. 鍵交換の相手の居場所。 */
enum class PeerPlace { InPerson, Remote }

/** How a QR code on show goes on. 表示中の QR の、続きの進め方。 */
enum class QrNext {
    /** Bluetooth carries the rest by itself. 続きは Bluetooth が自動で運ぶ。 */
    Bluetooth,

    /** The user reads the peer's code next. 次は、利用者が相手の QR を読む。 */
    ReadPeer,

    /** The emoji are ready: on to comparing them. 絵記号ができた。照合へ進む。 */
    Compare,
}

private const val BRIDGE_HELPER = "liblyrebird.so"

/** How the app reaches the Tor network (spec 9). Tor のネットワークへのつなぎ方（仕様 9）。 */
enum class Route { Direct, Snowflake, Obfs4 }

/**
 * The bridge program shipped in the native library folder, the only place an
 * app may run a program from.
 * ネイティブライブラリのフォルダーに同梱したブリッジ用プログラム。アプリがプログラムを
 * 実行できるのは、この場所だけ。
 */
private fun bridgeHelper(context: Context): BridgeHelper {
    val helper = File(context.applicationInfo.nativeLibraryDir, BRIDGE_HELPER)
    if (!helper.canExecute()) {
        return BridgeHelper.None
    }

    return BridgeHelper.Program(helper.path)
}

private const val DISPLAY_PREFS = "display"
private const val LOOK_KEY = "look"
private const val TALK_GROUND_KEY = "talk_ground"
private const val KEY_SOUND_KEY = "key_sound"

/** Bluetooth is off, or the device has none. Bluetooth が切ってある。または、端末にない。 */
private class NoBluetooth : Exception()

/**
 * Screen state and the calls into the shared core. Core calls that touch the
 * network run on a background thread.
 * 画面の状態と、共通部品の呼び出し。ネットワークを使う呼び出しは、裏のスレッドで行う。
 *
 * The state is read and written on the UI thread only:
 *
 *   UI thread:   state ── busy ──────────────▶ then (state)
 *   IO thread:              └─▶ work (core) ──┘
 *
 * 状態を読み書きするのは、画面のスレッドだけ。
 */
class Model(private val context: Context) : ChangeListener, KxEvents {
    // The core belongs to the process, not to this screen: see [Shell].
    // 共通部品は、この画面ではなくプロセスのもの。[Shell] を参照。
    private val core = Shell.core(context, bridgeHelper(context))
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private val netWatch = NetWatch(context) { now -> scope.launch { reach = now } }
    private var peripheral: KxPeripheral? = null
    private var central: KxCentral? = null
    private var firstMessage: ByteArray? = null
    private val heldMessages = ArrayDeque<ByteArray>()
    private var kxStarted = false
    private var kxWatch: Job? = null

    /** What runs once the reason on show is read. 表示中の理由を読んだあとに実行すること。 */
    private var afterReason: (() -> Unit)? = null

    // The passcode, kept only while Tor is connecting after an unlock, so the
    // way to Tor can be changed without typing it again.
    // 解錠後、Tor に接続している間だけ持つパスコード。打ち直さずに、つなぎ方を変えるため。
    private var typed: String? = null

    // Counts the locks: tells work that began before a lock from the present.
    // 施錠の回数。施錠の前に始めた処理を、今の処理と区別する。
    private var session = 0

    var screen by mutableStateOf<Screen>(Screen.Busy(""))
        private set

    /** Tor or local mode. Tor か、ローカルモードか。 */
    var mode by mutableStateOf(Mode.INTERNET)
        private set

    /** What local mode carries, for the relay screen. ローカルモードで運んでいるもの。中継の画面用。 */
    var relay by mutableStateOf<LocalStatus?>(null)
        private set

    /** The mailbox this device keeps, in mailbox-only mode. 預かり専用のモードで、この端末が動かす預かり役。 */
    var keeper by mutableStateOf<KeeperStatus?>(null)
        private set
    var notice by mutableStateOf("")
        private set

    /**
     * The device has no screen lock: the hardware key cannot be tied to an
     * unlocked device (spec 7.1). Shown once, at first-run set-up.
     * 端末に画面ロックがない。ハードウェアの鍵を、ロック解除中だけ使える鍵にできない。
     * 初回設定で 1 回だけ知らせる。
     */
    var screenLockMissing by mutableStateOf(false)
        private set

    /**
     * The device's key store or storage failed at the last unlock. It fails the same way
     * each time, so the lock screen offers the erase.
     * 直前の解錠で、端末の鍵保管庫か保存が失敗した。毎回同じに失敗するので、施錠の画面に
     * 全消去を出す。
     */
    var vaultBroken by mutableStateOf(false)
        private set

    /** Bridge lines being typed on the set-up screen. 初回設定の画面で入力中のブリッジの行。 */
    var bridgeDraft by mutableStateOf("")
        private set
    var contacts by mutableStateOf(listOf<ContactRow>())
        private set
    var messages by mutableStateOf(listOf<MessageRow>())
        private set
    var mailboxes by mutableStateOf(listOf<OwnedMailbox>())

    /** The operator's public mailboxes (spec 6.5.6). 運営者の公開の預かり役。 */
    var officials by mutableStateOf(listOf<OfficialEntry>())
    var officialsLoading by mutableStateOf(false)
        private set

    /** How far a registration at a public mailbox is, while one runs. 公開の預かり役への登録の進み具合。 */
    var joinText by mutableStateOf("")
        private set
    var kxDigits by mutableStateOf("")
        private set
    var kxPseudoId by mutableStateOf("")
        private set
    var kxPeers by mutableStateOf(listOf<KxPeer>())
        private set
    var kxSas by mutableStateOf(listOf<Int>())
        private set

    /** Where the peer is: only side by side can the emoji be compared. 相手の居場所。絵記号を照合できるのは対面だけ。 */
    var kxPeer by mutableStateOf(PeerPlace.InPerson)
        private set
    var wipeDays by mutableStateOf(DEFAULT_WIPE_DAYS)
        private set
    /** Longest random delay before a message leaves, in seconds; 0 sends at once. 送る前に置く時間差の上限（秒）。0 はすぐ送る。 */
    var sendDelay by mutableStateOf(0)
        private set
    var route by mutableStateOf(Route.Direct)
        private set

    /** True when the direct way got no answer and Snowflake is in use. 直接では応答がなく、Snowflake を使っているなら真。 */
    var detoured by mutableStateOf(false)
        private set

    /** What the core is busy with, for the progress lines. 共通部品が今していること。進み具合の表示に使う。 */
    var activity by mutableStateOf<ActivityRow?>(null)
        private set
    var fallback by mutableStateOf(Fallback.SNOWFLAKE)
        private set

    /** True while an unlock waits for Tor: the way to Tor may be changed. 解錠が Tor を待っている間は真。 */
    /** How far the start of Tor has come; it does not wait. Tor の起動の進み具合。待たない。 */
    fun torStatus(): TorProgress = torProgress()

    var connecting by mutableStateOf(false)
        private set

    /**
     * What "stop" ends on the wait on screen; `null` when the wait has to run out.
     * 待ちの画面の「中止」が打ち切るもの。打ち切れない待ちでは `null`。
     */
    var stoppable by mutableStateOf<Stoppable?>(null)
        private set
    var reach by mutableStateOf(Reach.Online)
        private set

    /** Texts of the QR codes on show, in turn. 順に表示する QR の文字列。 */
    var qrCodes by mutableStateOf(listOf<String>())
        private set
    var qrNext by mutableStateOf(QrNext.ReadPeer)
        private set

    /** Codes read of how many, while the camera collects a set. カメラが QR の組を集めている間の、読めた枚数。 */
    var scanProgress by mutableStateOf("")
        private set
    var invites by mutableStateOf(listOf<InviteRow>())
        private set

    /** An invitation's text being typed or pasted. 入力中の招待の文字列。 */
    var inviteDraft by mutableStateOf("")
        private set
    var enrolText by mutableStateOf("")
        private set
    var offers by mutableStateOf(listOf<OfferRow>())
        private set
    var groups by mutableStateOf(listOf<GroupRow>())
        private set
    var members by mutableStateOf(listOf<MemberRow>())
        private set
    var receipts by mutableStateOf(ReceiptMode.RETURNED)
        private set

    /** The picture on show. 表示中の画像。 */
    var picture by mutableStateOf<PictureRow?>(null)
        private set
    private var lastScanned = ""
    private var scanFor = ScanFor.Exchange
    /** The wait the user ended, until its call returns. 利用者が打ち切った待ち。その呼び出しが戻るまで。 */
    private var gaveUp: Stoppable? = null

    /** The voice messages are sent in; `null` until the user has chosen. 音声を送る声。選ぶまでは `null`。 */
    var voicePreset by mutableStateOf<VoicePreset?>(null)
        private set
    var recordSeconds by mutableStateOf(0f)
        private set
    var recordLevel by mutableStateOf(0f)
        private set

    /** True once the longest message is reached. 上限に達したら真。 */
    var recordFull by mutableStateOf(false)
        private set
    private var mic: Mic? = null
    private var recording: VoiceRecorder? = null
        set(recorder) {
            field = recorder
            Sounds.recording = recorder != null
        }
    private val speaker = Speaker()

    /** The conversion dictionary; `null` until it is loaded, or when it is missing. 変換の辞書。読み込むまで、または無いときは `null`。 */
    var dict by mutableStateOf<ImeDict?>(null)
        private set
    var kanaKeys by mutableStateOf(KanaKeys.ROMAJI)
        private set

    // Kept outside the vault: the lock screen is drawn before it opens.
    // 保管庫の外に置く。施錠の画面は、保管庫を開く前に描く。
    private val display = context.getSharedPreferences(DISPLAY_PREFS, Context.MODE_PRIVATE)

    init {
        Term.look = Look.entries.firstOrNull { it.name == display.getString(LOOK_KEY, null) } ?: Look.Roomy
        Term.talkGround = TalkGround.entries.firstOrNull { it.name == display.getString(TALK_GROUND_KEY, null) }
            ?: TalkGround.Shown
        Sounds.setting = KeySound.entries.firstOrNull { it.name == display.getString(KEY_SOUND_KEY, null) } ?: KeySound.On
        Sounds.start(context)
    }

    init {
        netWatch.start()
        scope.launch { dict = withContext(Dispatchers.IO) { runCatching { loadDict() }.getOrNull() } }
    }

    /** The screen is gone for good: ends what it started. 画面がなくなった。始めたものを終える。 */
    fun close() {
        netWatch.stop()
        scope.cancel()
        if (Shell.screen === this) {
            Shell.screen = null
        }
    }

    // The core reads the dictionary from a file; assets have no path.
    // 共通部品は、辞書をファイルから読む。アセットにはパスがない。
    private fun loadDict(): ImeDict {
        val file = File(context.filesDir, DICT_FILE)
        val shipped = context.assets.openFd(DICT_FILE).use { it.length }
        if (file.length() != shipped) {
            context.assets.open(DICT_FILE).use { source -> file.outputStream().use(source::copyTo) }
        }

        return ImeDict.open(file.path)
    }

    fun changeKanaKeys(keys: KanaKeys) = quiet {
        core.setKanaKeys(keys)
        kanaKeys = keys
    }

    fun start() {
        Shell.screen = this
        mode = core.mode()
        notice = ""
        vaultBroken = false
        screenLockMissing = !context.getSystemService(KeyguardManager::class.java).isDeviceSecure
        when (core.phase()) {
            Phase.FRESH -> screen = Screen.Setup
            Phase.LOCKED -> screen = Screen.Lock
            Phase.OPEN -> {
                screen = Screen.Contacts
                refresh()
            }
            // The start has its own screen, with a way out. 起動中は別の画面。そこから抜けられる。
            Phase.KEEPER -> {
                screen = Screen.Keeper
                resumeKeeper()
            }
        }
        // On screen now: a mailbox that came up while the app was away gets its service here.
        // 今は画面が出ている。離れている間に起動した保管役は、ここで常駐を始める。
        Shell.followMode(context)
    }

    // ---- mailbox-only mode (spec 6.1) ----

    /** Makes this device a mailbox and nothing else. この端末を、預かり専用にする。 */
    fun startKeeper(route: Route) {
        val bridges = bridgesFor(route)
        busy(R_KEEPER_STARTING, back = Screen.KeeperSetup, work = { core.keeperStart(bridges) }) {
            bridgeDraft = ""
            keeperUp()
        }
        stoppable = Stoppable.CONNECTION
    }

    // After the app was closed, the mailbox starts again by itself.
    // アプリを閉じた後は、預かり役を自動で動かし直す。
    private fun resumeKeeper() {
        keeper = core.keeperStatus()
        if (keeper?.running == true) {
            return
        }
        busy(R_KEEPER_STARTING, back = Screen.Keeper, work = { core.keeperStart(null) }) { keeperUp() }
        stoppable = Stoppable.CONNECTION
    }

    private fun keeperUp() {
        keeper = core.keeperStatus()
        Shell.followMode(context)
        screen = Screen.Keeper
    }

    fun pollKeeper() {
        val now = core.keeperStatus()
        // Test builds only: a test cannot point a camera at the code.
        // 試験版だけ。試験では、QR にカメラを向けられない。
        val ready = now.qr.takeIf { now.reach == KeeperReach.REACHABLE }
        if (BuildConfig.TEST_HOOKS && ready != null && keeper?.reach != KeeperReach.REACHABLE) {
            android.util.Log.i(TEST_TAG, "keeper $ready")
        }
        keeper = now
    }


    /** Locks at once, as the 施錠 key asks. 施錠キーで、すぐに施錠する。 */
    fun lockNow() {
        Sounds.chime(Chime.Lock)
        leave()
        start()
    }

    /** The app left the foreground: it runs only while open (spec 2). アプリは、開いている間だけ動く。 */
    fun leave() {
        // A mailbox goes on while the app is closed (spec 6.1). 預かり役は、アプリを閉じても動き続ける。
        if (core.phase() == Phase.KEEPER) {
            return
        }
        cancelRecording(null)
        speaker.stop()
        endExchange()
        typed = null
        connecting = false
        core.stopConnecting()
        core.lock()
        session += 1
        forget()
    }

    /**
     * Drops what the screens showed. Nothing of the last session may show
     * again without the passcode, whatever screen comes up.
     * 画面に出していたものを捨てる。どの画面が出ても、前回の内容をパスコードなしで見せない。
     */
    private fun forget() {
        contacts = emptyList()
        groups = emptyList()
        members = emptyList()
        messages = emptyList()
        mailboxes = emptyList()
        officials = emptyList()
        invites = emptyList()
        offers = emptyList()
        picture = null
        activity = null
        inviteDraft = ""
        kxSas = emptyList()
    }

    fun now(): ULong = core.now()

    /** Shows one line of feedback on the current screen. 今の画面に、1 行の知らせを出す。 */
    fun say(text: String) {
        notice = text
    }

    fun go(target: Screen) {
        notice = ""
        screen = target
        if (target == Screen.Mailboxes || target == Screen.Settings || target == Screen.Contacts) {
            refresh()
        }
        if (target == Screen.PublicAdd) {
            loadOfficials()
        }
    }

    /**
     * Shows the list held, then asks the operator's mailboxes for a newer one.
     * 持っている一覧を出してから、運営者の預かり役に新しい一覧を求める。
     */
    private fun loadOfficials() {
        officials = runCatching { core.officialMailboxes() }.getOrDefault(emptyList())
        officialsLoading = true
        scope.launch {
            officials = withContext(Dispatchers.IO) {
                runCatching { core.refreshOfficialMailboxes() }
                runCatching { core.officialMailboxes() }.getOrDefault(emptyList())
            }
            officialsLoading = false
        }
    }

    /** True when the operator is closing this mailbox. 運営者が終了を予定している預かり役なら真。 */
    fun isClosing(mailbox: OwnedMailbox): Boolean =
        officials.any { it.isClosing && it.onion == mailbox.onion }

    // ---- set-up and unlock ----

    fun editBridges(text: String) {
        bridgeDraft = text
    }

    /**
     * Why the bridge lines typed at the first set-up cannot be taken; `null` when they can.
     * Asked before the passcode steps, not after them.
     * 初回設定で入力したブリッジの行を、受け付けられない理由。受け付けられるなら `null`。
     * パスコードの手順の後ではなく、前に確かめる。
     */
    fun bridgeDraftRefusal(): String? {
        if (bridgeDraft.isBlank()) {
            return R_NOTHING_TYPED
        }

        return if (core.bridgesOk(bridgeDraft)) null else R_INVALID
    }

    fun setUp(passcode: String, panicPin: String, route: Route) {
        val bridges = bridgesFor(route)

        val days = DEFAULT_WIPE_DAYS.toUByte()
        busy(R_CONNECTING, work = { core.create(passcode, panicPin.ifEmpty { null }, days, bridges) }) {
            bridgeDraft = ""
            opened()
        }
        stoppable = Stoppable.CONNECTION
    }

    /**
     * Ends the wait on screen. A connection given up goes back to where it was asked for,
     * and another way can be chosen; an exchange is dropped; a registration leaves nothing.
     * 画面の待ちを打ち切る。接続をやめると、求めた画面に戻り、別のつなぎ方を選べる。交換は捨てる。
     * 登録は、何も残さない。
     */
    fun stopWait() {
        val ended = stoppable
        stoppable = null
        when (ended) {
            Stoppable.CONNECTION -> {
                gaveUp = Stoppable.CONNECTION
                core.stopConnecting()
            }
            Stoppable.EXCHANGE -> cancelExchange()
            Stoppable.JOIN -> {
                gaveUp = Stoppable.JOIN
                core.stopPublicJoin()
            }
            null -> Unit
        }
    }

    /** Seconds until a passcode may be tried again. 次にパスコードを試せるまでの秒数。 */
    fun passcodeWait(): Long = core.passcodeWait().toLong()

    fun unlock(passcode: String) {
        typed = passcode
        connecting = true
        vaultBroken = false
        busy(R_CONNECTING, back = Screen.Lock, work = { core.unlock(passcode) }) {
            typed = null
            connecting = false
            Sounds.chime(Chime.Unlock)
            opened()
        }
    }

    // ---- local mode (spec 18) ----

    /**
     * Changes the mode. The app locks: the next unlock opens in the new mode.
     * While Tor is being waited for, the passcode typed is used at once.
     * モードを変える。アプリは施錠され、次の解錠から新しいモードで開く。Tor を待っている間なら、
     * 入力済みのパスコードで、すぐに開く。
     */
    fun changeMode(wanted: Mode) {
        val passcode = typed
        connecting = false
        // Ending the running Tor client takes a moment.
        // 動いている Tor のクライアントを終えるのに、少し時間がかかる。
        busy(R_WORKING, work = { core.setMode(wanted) }) {
            mode = wanted
            Shell.followMode(context)
            if (passcode == null) start() else unlock(passcode)
        }
    }

    fun showRelay() {
        relay = core.localStatus()
        go(Screen.Relay)
    }

    /** Every envelope held, for a file (spec 19). 持っている封筒の全て。ファイル用。 */
    fun exportEnvelopes(): ByteArray? = runCatching { core.localExport() }.getOrNull()

    fun importEnvelopes(bytes: ByteArray) = quiet {
        val read = core.localImport(bytes)
        relay = core.localStatus()
        notice = t("読込 {0} 通 · 重複 {1} · 新規 {2} · 自分宛 {3}。{4}", read.read, read.known, read.stored, read.ours, R_FILE_DELETE)
    }

    /** The longest voice message now, in seconds. 今送れる音声の上限（秒）。 */
    fun voiceLimit(): Int = core.voiceLimit().toInt()

    // ---- the way to Tor ----

    /** Stops waiting for Tor and offers another way. Tor を待つのをやめ、別のつなぎ方を選ばせる。 */
    fun chooseRoute() {
        connecting = false
        notice = ""
        screen = Screen.Reroute
        core.stopConnecting()
    }

    /** Leaves the choice: connect as before, or return to the settings. 選ばずに戻る。 */
    fun keepRoute() {
        val passcode = typed
        if (passcode == null) go(Screen.Settings) else unlock(passcode)
    }

    /**
     * Stores the chosen way. From the settings the app then locks, and the
     * next unlock connects the new way.
     * 選んだつなぎ方を保存する。設定から変えたときは施錠し、次の解錠から新しい方法でつなぐ。
     */
    fun reroute(chosen: Route) {
        val bridges = bridgesFor(chosen)
        val passcode = typed
        if (passcode != null) {
            busy(R_CONNECTING, back = Screen.Reroute, work = { core.setRoute(passcode, bridges) }) {
                bridgeDraft = ""
                unlock(passcode)
            }
            return
        }

        // Ending the running Tor client takes a moment.
        // 動いている Tor のクライアントを終えるのに、少し時間がかかる。
        busy(R_SAVING, back = Screen.Reroute, work = { core.setRoute(null, bridges) }) {
            bridgeDraft = ""
            start()
            notice = R_ROUTE_SAVED
        }
    }

    private fun bridgesFor(chosen: Route): String = when (chosen) {
        Route.Direct -> ""
        Route.Snowflake -> snowflakeBridges()
        Route.Obfs4 -> bridgeDraft
    }

    /** The sizes of the screens. 画面の大きさ。 */
    fun changeLook(look: Look) {
        display.edit().putString(LOOK_KEY, look.name).apply()
        Term.look = look
    }

    /** Whether a chat draws its moving backdrop. トークに、動く背景を描くか。 */
    fun changeTalkGround(ground: TalkGround) {
        display.edit().putString(TALK_GROUND_KEY, ground.name).apply()
        Term.talkGround = ground
    }

    /** Whether keys make a sound. キーが音を出すか。 */
    fun changeKeySound(sound: KeySound) {
        display.edit().putString(KEY_SOUND_KEY, sound.name).apply()
        Sounds.setting = sound
    }

    fun wipeNow() {
        // Stopping Tor and the engine takes a moment. Tor と窓口を止めるのに、少し時間がかかる。
        busy(R_WORKING, work = { core.wipe() }) { erased() }
    }

    /** Everything is erased: local mode and its radio ended with it. 全て消えた。ローカルモードと、その無線も終わっている。 */
    private fun erased() {
        display.edit().clear().apply()
        Term.look = Look.Roomy
        Term.talkGround = TalkGround.Shown
        Sounds.setting = KeySound.On
        Shell.followMode(context)
        start()
    }

    fun changeWipeDays(days: Int) = quiet { core.setWipeDays(days.toUByte()) }

    fun changeSendDelay(seconds: Int) = quiet { core.setSendDelay(seconds.toUInt()) }

    fun changeFallback(chosen: Fallback) = quiet { core.setFallback(chosen) }

    fun setPanicPin(pin: String, passcode: String) = quiet {
        core.setPanicPin(pin, passcode)
        notice = R_SAVED
    }

    // ---- key exchange ----

    /** Side A: show the passcode and wait to be found. A: パスコードを表示し、見つけられるのを待つ。 */
    fun exchangeAsA() = quiet {
        val start = core.kxStartA()
        val link = KxPeripheral(context, this)
        if (!link.start()) {
            throw NoBluetooth()
        }

        peripheral = link
        firstMessage = start.message
        kxStarted = true
        kxDigits = start.digits
        kxPseudoId = KxBle.pseudoId(link.advUuid)
        screen = Screen.KxShow
    }

    /** Side B: list nearby exchanges. B: 近くの交換を一覧にする。 */
    fun exchangeAsB() = quiet {
        val link = KxCentral(context, this) { kxPeers = it }
        if (!link.startScan()) {
            throw NoBluetooth()
        }

        central = link
        kxPeers = emptyList()
        screen = Screen.KxPick
    }

    fun pick(peer: KxPeer) {
        kxPseudoId = peer.pseudoId
        central?.connect(peer)
        awaitPeer(R_CONNECTING_PEER)
    }

    // The other device may never answer: this wait can be ended.
    // 相手の端末は、応答しないこともある。この待ちは打ち切れる。
    private fun awaitPeer(text: String) {
        stoppable = Stoppable.EXCHANGE
        screen = Screen.Busy(text)
    }

    /** Side B typed the passcode: handle what arrived in the meantime. B がパスコードを入力した。 */
    fun enterDigits(digits: String) = quiet {
        core.kxStartB(digits)
        kxStarted = true
        awaitPeer(R_EXCHANGING)
        watchExchange()
        while (heldMessages.isNotEmpty()) {
            step(heldMessages.removeFirst())
        }
    }

    fun emojiMatch() = go(Screen.KxName)

    fun emojiDiffer() {
        endExchange()
        go(Screen.Contacts)
        notice = R_EXCHANGE_REFUSED
    }

    fun nameContact(label: String) = quiet {
        core.kxConfirm(label.ifBlank { R_DEFAULT_NAME })
        endExchange()
        screen = Screen.Contacts
        refresh()
    }

    fun cancelExchange() {
        endExchange()
        go(Screen.Contacts)
    }

    override fun onReady() {
        val first = firstMessage
        if (first != null) {
            peripheral?.send(first)
            firstMessage = null
            return
        }

        // After a QR code the exchange has begun: there are no digits to type.
        // QR を読んだ後は、交換が始まっている。入力する番号はない。
        if (kxStarted) {
            awaitPeer(R_EXCHANGING)
            watchExchange()
        } else {
            screen = Screen.KxInput
        }
    }

    override fun onMessage(message: ByteArray) {
        if (!kxStarted) {
            heldMessages.addLast(message)
            return
        }

        quiet { step(message) }
    }

    override fun onClosed() {
        // After the emoji are on screen the link is no longer needed.
        // 絵記号が出た後は、接続は要らない。
        if (screen == Screen.KxVerify || screen == Screen.KxName || screen == Screen.Contacts) {
            return
        }
        // QR codes alone use no link. QR だけの交換は、接続を使わない。
        if (screen == Screen.QrShow && qrNext != QrNext.Bluetooth) {
            return
        }

        endExchange()
        screen = Screen.Contacts
        notice = R_EXCHANGE_FAILED
    }

    private fun step(message: ByteArray) {
        val result = core.kxReceive(message)
        result.send.forEach { reply ->
            peripheral?.send(reply)
            central?.send(reply)
        }

        val sas = result.sas
        if (sas == null) {
            watchExchange()
            return
        }

        kxWatch?.cancel()
        kxSas = sas.map { it.toInt() and 0xff }
        screen = Screen.KxVerify
    }

    // The peer's next message must come in time (spec 11, KX_BLE_STEP): the
    // OS does not always say that a link is dead.
    // 相手の次のメッセージは、時間内に届かなければならない。OS は、切れた接続を知らせないことがある。
    private fun watchExchange() {
        kxWatch?.cancel()
        kxWatch = scope.launch {
            delay(KX_STEP_MAX_MS)
            onClosed()
        }
    }

    private fun endExchange() {
        kxWatch?.cancel()
        peripheral?.stop()
        central?.stop()
        peripheral = null
        central = null
        firstMessage = null
        heldMessages.clear()
        if (kxStarted) {
            runCatching { core.kxCancel() }
        }
        kxStarted = false
        kxPeer = PeerPlace.InPerson
        qrCodes = emptyList()
        scanProgress = ""
        lastScanned = ""
    }

    // ---- QR codes (spec 14.2) ----

    /** Shows a QR code in place of the digits; Bluetooth carries the rest. 番号の代わりに QR を見せる。続きは Bluetooth で運ぶ。 */
    fun showQrWithBluetooth() = quiet {
        val shown = core.kxShowQr()
        val link = KxPeripheral(context, this, uuidOf(shown.svc))
        if (!link.start()) {
            throw NoBluetooth()
        }

        peripheral = link
        firstMessage = shown.message
        kxStarted = true
        showCodes(shown.codes, QrNext.Bluetooth)
    }

    /** Starts the exchange by QR codes alone. QR だけの交換を始める。 */
    fun showQrAlone() = quiet {
        val codes = core.scanShow()
        kxStarted = true
        showCodes(codes, QrNext.ReadPeer)
    }

    private fun showCodes(codes: List<String>, next: QrNext) {
        qrCodes = codes
        qrNext = next
        screen = Screen.QrShow
        // Test builds only: an automated test cannot point a camera at the screen.
        // 試験版だけ。自動の試験は、カメラを画面に向けられない。
        if (BuildConfig.TEST_HOOKS) {
            codes.forEach { android.util.Log.i(TEST_TAG, "qr $it") }
        }
    }

    fun openScanner(purpose: ScanFor) {
        scanFor = purpose
        runCatching { core.scanReset() }
        scanProgress = ""
        lastScanned = ""
        go(Screen.Scan)
    }

    /** The camera read a text; it reads the same code many times a second. カメラが文字列を読んだ。同じ QR を 1 秒に何度も読む。 */
    fun scanned(text: String) {
        if (text == lastScanned) {
            return
        }
        lastScanned = text

        val kind = scannedKind(text)
        if (kind != ScannedKind.UNKNOWN && kind != scanFor.kind()) {
            notice = R_QR_OTHER_KIND
            return
        }

        when (kind) {
            ScannedKind.EXCHANGE_PART -> quiet { onPart(core.scanAdd(text)) }
            ScannedKind.INVITE -> {
                inviteDraft = text
                go(Screen.InviteDigits)
            }
            ScannedKind.MAILBOX -> pairMailbox(text)
            ScannedKind.UNKNOWN -> notice = R_QR_UNKNOWN
        }
    }

    /** Test builds only: a code as if the reader for its kind were open. 試験版だけ。その種類の読み取りを開いていたものとして扱う。 */
    fun testScanned(text: String) {
        val kind = scannedKind(text)
        scanFor = ScanFor.entries.firstOrNull { it.kind() == kind } ?: scanFor
        scanned(text)
    }

    /** Nothing from the contact on screen can be read any more (spec 8.1). 表示中の相手からのものは、もう読めない。 */
    fun receiveBroken(): Boolean {
        val chat = screen as? Screen.Chat ?: return false

        return contact(chat.contact)?.receiveBroken ?: false
    }

    /** The contact on screen sent what only a newer version reads (spec 10). 表示中の相手が、新しい版でしか読めないものを送ってきた。 */
    fun peerNewer(): Boolean {
        val chat = screen as? Screen.Chat ?: return false

        return contact(chat.contact)?.peerNewer ?: false
    }

    /** Takes back a message that has not left the device. まだ端末を出ていないメッセージを取り消す。 */
    fun takeBack(message: MessageRow) {
        val chat = chatOf(screen) ?: return
        quiet {
            core.takeBack(chat, message.id)
            loadChat(chat)
        }
    }

    /** A message of one's own is still on this device. 自分のメッセージが、まだ端末にある。 */
    fun hasUnsent() = messages.any { it.outgoing && it.delivery == Delivery.WAITING }

    /**
     * Work that stops when the display goes dark is running: the display
     * stays on meanwhile.
     * 画面が消えると止まる作業の最中。その間は、画面を消さない。
     */
    fun staysAwake() = when (screen) {
        is Screen.Busy, Screen.EnrolWait, Screen.QrShow, Screen.Scan, is Screen.InviteShow,
        Screen.KxShow, Screen.KxPick, Screen.KxInput, Screen.KxVerify -> true
        is Screen.Chat, is Screen.Group -> hasUnsent()
        else -> false
    }

    private fun ScanFor.kind() = when (this) {
        ScanFor.Exchange -> ScannedKind.EXCHANGE_PART
        ScanFor.Invite -> ScannedKind.INVITE
        ScanFor.Mailbox -> ScannedKind.MAILBOX
    }

    private fun onPart(row: ScanRow) {
        if (!row.whole) {
            scanProgress = "$R_QR_PROGRESS ${row.have}/${row.total}"
            return
        }
        kxStarted = true
        scanProgress = ""
        row.sas?.let { sas -> kxSas = sas.map { it.toInt() and 0xff } }

        val svc = row.svc
        when {
            svc != null -> seekPeer(uuidOf(svc))
            row.show.isNotEmpty() -> showCodes(row.show, if (row.sas == null) QrNext.ReadPeer else QrNext.Compare)
            else -> screen = Screen.KxVerify
        }
    }

    private fun seekPeer(uuid: UUID) {
        val link = KxCentral(context, this) {}
        if (!link.seek(uuid)) {
            throw NoBluetooth()
        }

        central = link
        awaitPeer(R_CONNECTING_PEER)
    }

    private fun uuidOf(bytes: ByteArray): UUID = ByteBuffer.wrap(bytes).let { UUID(it.long, it.long) }

    // ---- invitations (spec 14.3) ----

    fun createInvite() = quiet {
        val invite = core.inviteCreate()
        screen = Screen.InviteShow(invite)
        if (BuildConfig.TEST_HOOKS) {
            android.util.Log.i(TEST_TAG, "invite ${invite.text} ${invite.digits}")
        }
    }

    fun showInvites() = quiet {
        invites = core.invites()
        screen = Screen.Invites
    }

    fun dropInvite(invite: InviteRow) = quiet {
        core.inviteDrop(invite.id)
        showInvites()
    }

    fun waitForInvited(invite: InviteRow) = quiet {
        core.inviteWait(invite.id)
        kxStarted = true
        enrolText = R_INVITE_WAITING
        screen = Screen.EnrolWait
    }

    fun editInvite(text: String) {
        inviteDraft = text
    }

    fun answerInvite(digits: String) = quiet {
        core.inviteOpen(inviteDraft.trim(), digits)
        inviteDraft = ""
        kxStarted = true
        enrolText = R_INVITE_WAITING
        screen = Screen.EnrolWait
    }

    private fun onEnrol() {
        if (screen != Screen.EnrolWait) {
            return
        }
        val row = core.enrol()
        when (row.phase) {
            EnrolPhase.WAITING, EnrolPhase.IDLE -> enrolText = R_INVITE_WAITING
            EnrolPhase.CONNECTED -> enrolText = R_INVITE_CONNECTED
            EnrolPhase.DONE -> {
                kxSas = (row.sas ?: ByteArray(0)).map { it.toInt() and 0xff }
                kxPeer = PeerPlace.Remote
                screen = Screen.KxVerify
            }
            EnrolPhase.FAILED -> {
                endExchange()
                screen = Screen.Contacts
                notice = R_EXCHANGE_FAILED
            }
        }
    }

    // ---- one contact: name, comparing, introducing (spec 14.1, 14.4) ----

    fun contact(id: Long): ContactRow? = contacts.firstOrNull { it.id == id }

    fun rename(contact: Long, label: String) = quiet {
        core.renameContact(contact, label.ifBlank { R_DEFAULT_NAME })
        refresh()
        notice = R_SAVED
    }

    fun emojiCompared(contact: Long) = quiet {
        core.verifyContact(contact)
        refresh()
        screen = Screen.Contact(contact)
    }

    fun introduce(first: Long, second: Long, note: String) = quiet {
        core.introduce(first, second, note)
        screen = Screen.Contact(first)
        notice = R_INTRO_SENT
    }

    fun acceptOffer(offer: OfferRow, label: String) = quiet {
        core.introAccept(offer.id, label.ifBlank { R_DEFAULT_NAME })
        go(Screen.Contacts)
    }

    fun declineOffer(offer: OfferRow) = quiet {
        core.introDecline(offer.id)
        refresh()
        screen = if (offers.isEmpty()) Screen.Contacts else Screen.Offers
    }

    // ---- groups and sending to many (spec 15, 16) ----

    fun createGroup(name: String, chosen: List<Long>) = quiet {
        core.groupCreate(name.ifBlank { R_GROUP_NAME }, chosen)
        go(Screen.Contacts)
    }

    fun acceptGroup(group: GroupRow) = quiet {
        core.groupAccept(group.chat)
        refresh()
        openGroup(group.chat, group.name)
    }

    fun leaveGroup(chat: Long) = quiet {
        core.closeChat()
        core.groupLeave(chat)
        go(Screen.Contacts)
    }

    fun openGroup(chat: Long, name: String) = quiet {
        core.openGroup(chat)
        members = core.groupMembers(chat)
        screen = Screen.Group(chat, name)
        loadChat(chat)
    }

    fun showGroupInfo(chat: Long, name: String) = quiet {
        members = core.groupMembers(chat)
        screen = Screen.GroupInfo(chat, name)
    }

    fun addMember(chat: Long, name: String, contact: Long) = quiet {
        core.groupAdd(chat, contact)
        showGroupInfo(chat, name)
    }

    fun removeMember(chat: Long, name: String, contact: Long) = quiet {
        core.groupRemove(chat, contact)
        showGroupInfo(chat, name)
    }

    fun sendToGroup(chat: Long, text: String) = fits(text) && quiet {
        core.groupSendText(chat, text)
        loadChat(chat)
    }

    fun broadcast(chosen: List<Long>, text: String) = fits(text) && quiet {
        core.broadcast(chosen, text)
        go(Screen.Contacts)
        notice = R_SAVED
    }

    // Said with its reason here: the core would only call the text invalid.
    // 理由をつけて、ここで断る。共通部品は「入力不正」としか言わない。
    private fun fits(text: String): Boolean {
        val fits = text.toByteArray().size <= textMaxBytes().toInt()
        if (!fits) {
            say(R_TEXT_TOO_LONG)
        }

        return fits
    }

    /** The name shown for a group member. グループのメンバーの表示名。 */
    fun memberName(id: ByteArray?): String {
        val member = members.firstOrNull { it.id.contentEquals(id) } ?: return R_MEMBER_UNLINKED
        if (member.me) {
            return R_ME
        }

        return member.contact?.let { contact(it)?.label } ?: R_MEMBER_UNLINKED
    }

    // ---- pictures (spec 8.3) ----

    /** Sends a picture given as RGBA pixels to the chat on screen. 表示中のトークに、RGBA の画素で渡した画像を送る。 */
    fun sendPicture(rgba: ByteArray, width: Int, height: Int) {
        val origin = screen
        val sending = {
            when (origin) {
                is Screen.Chat -> core.sendPicture(origin.contact, rgba, width.toUInt(), height.toUInt())
                is Screen.Group -> core.groupSendPicture(origin.chat, rgba, width.toUInt(), height.toUInt())
                else -> {}
            }
        }
        busy(R_SENDING, back = origin, work = sending) {
            screen = origin
            chatOf(origin)?.let(::loadChat)
        }
    }

    fun showPicture(message: MessageRow) {
        val origin = screen
        val chat = chatOf(origin) ?: return
        busy(R_WORKING, back = origin, work = { core.picture(chat, message.id) }) { shown ->
            picture = shown
            screen = Screen.Picture(origin)
        }
    }

    fun closePicture(back: Screen) {
        picture = null
        screen = back
    }

    private fun chatOf(screen: Screen): Long? = when (screen) {
        is Screen.Chat -> screen.contact
        is Screen.Group -> screen.chat
        else -> null
    }

    // ---- before the OS asks ----

    /** Shows why the app wants `purpose`; `ask` runs once it is read. 理由を出す。読んだあとに `ask` を実行する。 */
    fun explain(purpose: Purpose, ask: () -> Unit) {
        afterReason = ask
        go(Screen.Reason(purpose, screen))
    }

    /** The reason was read: the screen behind returns and the OS asks. 理由を読んだ。元の画面に戻り、OS が尋ねる。 */
    fun reasonRead(back: Screen) {
        val ask = afterReason
        afterReason = null
        go(back)
        ask?.invoke()
    }

    // ---- voice (spec 8.3.1) ----

    /** Opens the recording screen; the first time, the voice is chosen before. 録音の画面を開く。初回は、先に声を選ぶ。 */
    fun record() {
        val origin = screen
        if (voicePreset == null) {
            go(Screen.VoiceSetup(origin))
            return
        }
        startRecording(origin)
    }

    fun chooseVoice(preset: VoicePreset, back: Screen) = quiet {
        core.setVoicePreset(preset)
        voicePreset = preset
        if (chatOf(back) == null) go(back) else startRecording(back)
    }

    private fun startRecording(origin: Screen) = quiet {
        val preset = voicePreset ?: return@quiet
        val recorder = VoiceRecorder(preset, Mic.RATE.toUInt(), core.voiceLimit())
        recording = recorder
        recordSeconds = 0f
        recordLevel = 0f
        recordFull = false
        // The microphone reports from its own thread. マイクは、自分のスレッドから知らせる。
        mic = Mic(
            recorder,
            onFull = { scope.launch { recordFull = true } },
            onFailed = { scope.launch { notice = R_MIC_BUSY } },
        )
        notice = ""
        screen = Screen.Record(origin)
    }

    /** Refreshes the time and the level while recording. 録音中の時間と大きさを更新する。 */
    fun pollRecording() {
        val recorder = recording ?: return
        recordSeconds = recorder.seconds()
        recordLevel = recorder.level()
    }

    fun sendRecording(back: Screen) {
        val recorder = recording ?: return
        mic?.stop()
        mic = null
        recording = null
        // Changing the voice takes a moment. 声の加工には、少し時間がかかる。
        val sending = {
            val packed = recorder.finish()
            when (back) {
                is Screen.Chat -> core.sendVoice(back.contact, packed)
                is Screen.Group -> core.groupSendVoice(back.chat, packed)
                else -> {}
            }
        }
        busy(R_VOICE_ENCODING, back = back, work = sending) {
            screen = back
            chatOf(back)?.let(::loadChat)
        }
    }

    /** Throws the recording away; also when the screen is left (spec 8.3.1). 録音を捨てる。画面を離れたときも同じ。 */
    fun cancelRecording(back: Screen?) {
        mic?.stop()
        mic = null
        recording?.cancel()
        recording = null
        if (back != null) {
            screen = back
        }
    }

    /** Plays a voice message; from the first time it counts as read (spec 8.4). 音声を再生する。最初の再生から、既読として扱う。 */
    fun play(message: MessageRow) {
        val chat = chatOf(screen) ?: return
        val decoding = {
            val sound = core.voice(chat, message.id)
            core.markPlayed(chat, message.id)
            sound
        }
        // Played on the UI thread: a lock that came meanwhile has already
        // stopped the speaker, and nothing may start after it.
        // 再生は画面のスレッドで始める。その間に施錠されていれば、再生は始めない。
        offScreen(decoding) { decoded ->
            decoded.onSuccess { speaker.play(it) }.onFailure { notice = R_FAILED }
            loadChat(chat)
        }
    }

    /** Test builds only: sends two seconds of a tone, since a test cannot speak. 試験版だけ。試験では声を出せないので、2 秒の音を送る。 */
    fun sendTestVoice() {
        val origin = screen
        val sending = {
            val recorder = VoiceRecorder(VoicePreset.ORIGINAL, Mic.RATE.toUInt(), core.voiceLimit())
            val tone = List(Mic.RATE * TEST_VOICE_SECONDS) { index ->
                (kotlin.math.sin(index * TEST_TONE_STEP) * Short.MAX_VALUE / 4).toInt().toShort()
            }
            recorder.push(tone)
            val packed = recorder.finish()
            when (origin) {
                is Screen.Chat -> core.sendVoice(origin.contact, packed)
                is Screen.Group -> core.groupSendVoice(origin.chat, packed)
                else -> {}
            }
        }
        offScreen(sending) { chatOf(origin)?.let(::loadChat) }
    }

    // ---- settings ----

    fun changeReceipts(mode: ReceiptMode) = quiet { core.setReceipts(mode) }

    /** Changes the passcode and, when one was typed, the panic PIN. パスコードを変える。入力があれば、パニック削除 PIN も変える。 */
    fun changePasscode(current: String, new: String, panicPin: String) {
        val pin = panicPin.ifEmpty { null }
        // One call when the passcode changes: a PIN that is refused must not leave the
        // new passcode behind.
        // パスコードを変えるときは、1 回の呼び出しで行う。PIN が断られたのに、新しいパスコード
        // だけが残ってはならない。
        val saving = {
            if (new.isNotEmpty()) {
                core.changePasscode(current, new, pin)
            } else if (pin != null) {
                core.setPanicPin(pin, current)
            }
        }
        busy(R_SAVING, back = Screen.Settings, work = saving) {
            screen = Screen.Settings
            refresh()
            notice = R_PASSCODE_CHANGED
        }
    }

    // ---- chat ----

    fun openChat(contact: ContactRow) = quiet {
        core.openChat(contact.id)
        screen = Screen.Chat(contact.id, contact.label)
        loadChat(contact.id)
    }

    fun closeChat() {
        core.closeChat()
        go(Screen.Contacts)
    }

    fun send(contact: Long, text: String) = fits(text) && quiet {
        core.sendText(contact, text)
        loadChat(contact)
    }

    fun deleteContact(contact: Long) = quiet {
        core.closeChat()
        core.deleteContact(contact)
        screen = Screen.Contacts
        refresh()
    }

    // ---- mailbox ----

    fun pairMailbox(qrText: String) {
        busy(R_PAIRING, back = Screen.Mailboxes, work = { core.pairMailbox(R_MAILBOX_NAME, qrText) }) {
            screen = Screen.Mailboxes
            refresh()
        }
    }

    /**
     * Registers at a public mailbox (spec 6.5.2). The mailbox asks for a
     * calculation first, which takes tens of seconds.
     * 公開の預かり役に登録する。預かり役は先に計算を求める。数十秒かかる。
     */
    fun addPublicMailbox(onion: String) {
        val address = onion.trim()
        if (!isOnionAddress(address)) {
            notice = R_NOT_ONION
            return
        }
        joinText = R_PUBLIC_CONNECTING
        busy(R_PUBLIC_JOINING, back = Screen.PublicAdd, work = { core.addPublicMailbox(R_PUBLIC_NAME, address) }) {
            // The stop key came after the solution had left: the core finished the registration.
            // 中止は、解を送った後だった。共通部品は、登録を最後まで行った。
            val stoppedLate = gaveUp == Stoppable.JOIN
            gaveUp = null
            joinText = ""
            screen = Screen.Mailboxes
            refresh()
            if (stoppedLate) {
                notice = R_JOIN_STOPPED_LATE
            }
        }
        stoppable = Stoppable.JOIN
    }

    fun removeMailbox(index: Int) {
        busy(R_MAILBOX_REMOVING, back = Screen.Mailboxes, work = { core.removeMailbox(index.toUInt()) }) {
            screen = Screen.Mailboxes
            refresh()
        }
    }

    private fun loadJoin() {
        val progress = runCatching { core.publicMailboxProgress() }.getOrNull() ?: return
        joinText = when (progress) {
            JoinProgress.Connecting -> R_PUBLIC_CONNECTING
            is JoinProgress.Solving -> t("{0} {1} / 平均 {2}", R_PUBLIC_SOLVING, progress.tried, progress.expected)
            JoinProgress.Registering -> R_PUBLIC_REGISTERING
        }
    }

    fun syncNow() {
        scope.launch(Dispatchers.IO) { runCatching { core.syncNow() } }
    }

    // ---- changes from the core ----

    // Return to the core at once and do the work on the UI thread.
    // 共通部品にはすぐ戻り、処理は画面のスレッドで行う。
    override fun onChange(change: Change, contact: Long) {
        scope.launch { applyChange(change, contact) }
    }

    private fun applyChange(change: Change, contact: Long) {
        when (change) {
            Change.CONTACTS -> refresh()
            Change.CHAT -> if (chatOf(screen) == contact) loadChat(contact) else refresh()
            Change.ENROL -> runCatching { onEnrol() }
            Change.ACTIVITY -> loadJoin()
            Change.LINK_UP, Change.LINK_DOWN -> {}
        }
        loadActivity()
    }

    private fun loadActivity() {
        val chat = screen as? Screen.Chat
        activity = runCatching { core.activity(chat?.contact) }.getOrNull()
        // Which mailbox lost its registration comes with the list, not with the activity.
        // 登録を失った預かり役がどれかは、活動ではなく、一覧に入っている。
        val lostShown = mailboxes.any { it.isLost }
        if ((activity?.inbox == InboxState.LOST) != lostShown) {
            runCatching { core.ownedMailboxes() }.onSuccess { mailboxes = it }
        }
    }

    private fun loadChat(chat: Long) {
        runCatching {
            // Showing the chat is what marks it read (spec 8.4). A group
            // gets no read reports.
            // トークを表示したことが、既読になる。グループでは既読を送らない。
            if (screen is Screen.Group) core.groupMarkRead(chat) else core.markRead(chat)
            messages = core.messages(chat)
        }
        loadActivity()
    }

    // Test builds only: says when a contact's unread count grows, so a test
    // can time an arrival without opening the chat.
    // 試験版だけ。連絡先の未読が増えたことを出す。試験が、トークを開かずに到着の時刻を測れる。
    private val unreadSeen = mutableMapOf<Long, UInt>()

    private fun traceUnread() {
        if (!BuildConfig.TEST_HOOKS) {
            return
        }
        for (contact in contacts) {
            if (contact.unread > (unreadSeen[contact.id] ?: 0u)) {
                android.util.Log.i(TEST_TAG, "unread ${contact.label} ${contact.unread}")
            }
            unreadSeen[contact.id] = contact.unread
        }
    }

    private fun refresh() {
        runCatching {
            contacts = core.contacts()
            traceUnread()
            groups = core.groups()
            offers = core.introOffers()
            receipts = core.receipts()
            kanaKeys = core.kanaKeys()
            voicePreset = core.voicePreset()
            if (screen is Screen.Group || screen is Screen.GroupInfo) {
                chatOf(screen)?.let { members = core.groupMembers(it) }
            }
            mailboxes = core.ownedMailboxes()
            officials = core.officialMailboxes()
            wipeDays = core.wipeDays().toInt()
            sendDelay = core.sendDelay().toInt()
            route = when (core.route()) {
                "" -> Route.Direct
                snowflakeBridges() -> Route.Snowflake
                else -> Route.Obfs4
            }
            detoured = core.detoured()
            fallback = core.fallback()
        }
        loadActivity()
    }

    private fun opened() {
        screen = Screen.Contacts
        refresh()
        if (detoured) {
            notice = R_DETOURED
        }
        syncNow()
    }

    // ---- helpers ----

    /**
     * Runs a blocking core call off the UI thread behind a progress line,
     * then `then` on the UI thread with what it returned.
     * 待ちのある呼び出しを、進行表示の裏で、画面のスレッドの外で行う。済んだら、その結果を
     * 渡して `then` を画面のスレッドで行う。
     */
    private fun <T> busy(text: String, back: Screen? = null, work: () -> T, then: (T) -> Unit) {
        val origin = back ?: screen
        stoppable = null
        gaveUp = null
        notice = ""
        screen = Screen.Busy(text)
        offScreen(work) { done ->
            runCatching { then(done.getOrThrow()) }.onFailure { fail(it, origin) }
        }
    }

    /**
     * Runs slow work of the screens' own (files, pictures) the same way,
     * and returns to the screen it began on.
     * 画面の側の遅い処理（ファイル、画像）を、同じ形で行う。始めた画面に戻る。
     */
    fun <T> slowly(text: String, work: () -> T, then: (T) -> Unit) {
        val origin = screen
        busy(text, back = origin, work = work) { done ->
            screen = origin
            then(done)
        }
    }

    /**
     * Runs `work` off the UI thread and hands its outcome to `then` on the
     * UI thread. After a lock the outcome is dropped: it belongs to a
     * session that is over, and the lock screen is up by then.
     * `work` を画面のスレッドの外で行い、結果を画面のスレッドの `then` に渡す。施錠の後は、
     * 結果を捨てる。終わったセッションのもので、その時点では施錠の画面が出ている。
     */
    private fun <T> offScreen(work: () -> T, then: (Result<T>) -> Unit) {
        val began = session
        scope.launch {
            val done = withContext(Dispatchers.IO) { runCatching(work) }
            if (began == session) {
                then(done)
            }
        }
    }

    /** True when the work went through. 処理が通ったら真。 */
    private fun quiet(work: () -> Unit): Boolean =
        runCatching(work).onFailure { fail(it, screen) }.isSuccess

    private fun fail(error: Throwable, origin: Screen) {
        // The user stopped the wait to choose another way to Tor.
        // 利用者が、別のつなぎ方を選ぶために待ちを止めた。
        if (screen == Screen.Reroute && error is AppException.Network) {
            return
        }
        // The user gave the first connection up: back to the first step, where
        // another way can be chosen. A registration given up only says so.
        // 利用者が最初の接続を中止した。最初の手順に戻り、別のつなぎ方を選べる。登録の中止は、
        // そう表示するだけ。
        val ended = gaveUp
        if (ended != null && error is AppException.Network) {
            gaveUp = null
            back(origin, if (ended == Stoppable.JOIN) R_JOIN_GIVEN_UP else R_SETUP_GIVEN_UP)
            return
        }
        connecting = false
        if (origin == Screen.Lock) {
            typed = null
        }

        when (error) {
            // Erased: show the first-run screen and say nothing (spec 7.4).
            // 全削除: 初回の画面を出し、何も表示しない。
            is AppException.Wiped -> erased()
            is AppException.WrongPasscode -> back(askedAt(origin), "$R_WRONG_PASSCODE ${error.left}")
            is AppException.Wait -> back(askedAt(origin), "$R_PASSCODE_WAIT ${waitText(error.secs.toLong())}")
            is AppException.Network -> back(origin, R_NO_NETWORK)
            is AppException.Exchange -> onClosed()
            is AppException.Invalid -> back(origin, R_INVALID)
            // A number past its time ends the exchange (spec 5.6); an invitation only says so.
            // 期限を過ぎた番号は、交換を終わらせる。招待は、そう表示するだけ。
            is AppException.Expired -> if (peripheral == null) back(origin, R_INVITE_EXPIRED) else onClosed()
            is AppException.Newer -> back(origin, R_NEWER_MADE)
            is AppException.NotReady -> back(origin, R_NOT_READY)
            is AppException.NoPairing -> back(origin, R_PAIRING_USED)
            is AppException.Clock -> back(Screen.Lock, R_CLOCK_ERROR)
            is AppException.Device -> deviceFailed(origin)
            is NoBluetooth -> back(origin, R_NO_BLUETOOTH)
            // The message of any other error is empty or not for a user's eyes.
            // ほかのエラーの文は、空か、利用者に見せる文ではない。
            else -> back(origin, R_FAILED)
        }
    }

    private fun deviceFailed(origin: Screen) {
        vaultBroken = origin == Screen.Lock
        back(origin, if (vaultBroken) R_VAULT_BROKEN else R_FAILED)
    }

    // A refused passcode: the open app stays where it asked; otherwise the lock.
    // パスコードが通らなかったとき。開いているアプリは、求めた画面に残る。それ以外は施錠の画面。
    private fun askedAt(origin: Screen) = if (core.phase() == Phase.OPEN) origin else Screen.Lock

    private fun back(target: Screen, text: String) {
        screen = if (target is Screen.Busy) Screen.Contacts else target
        notice = text
    }

    private companion object {
        const val DEFAULT_WIPE_DAYS = 7
        const val KX_STEP_MAX_MS = 30_000L
        const val TEST_TAG = "sc-test"
        const val DICT_FILE = "sc-ime.dict"
        const val TEST_VOICE_SECONDS = 2
        // 440 Hz at the microphone's rate. マイクの周波数での 440 Hz。
        const val TEST_TONE_STEP = 2 * Math.PI * 440 / Mic.RATE
    }
}
