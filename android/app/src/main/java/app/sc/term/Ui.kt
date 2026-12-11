package app.sc.term

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import uniffi.sc_ffi.TorProgress
import uniffi.sc_ffi.ActivityRow
import uniffi.sc_ffi.AwayPath
import uniffi.sc_ffi.ContactRow
import uniffi.sc_ffi.Delivery
import uniffi.sc_ffi.GroupNotice
import uniffi.sc_ffi.Fallback
import uniffi.sc_ffi.GroupRow
import uniffi.sc_ffi.InboxState
import uniffi.sc_ffi.KanaKeys
import uniffi.sc_ffi.KeeperReach
import uniffi.sc_ffi.LineKind
import uniffi.sc_ffi.LinkPhase
import uniffi.sc_ffi.MessageRow
import uniffi.sc_ffi.Mode
import uniffi.sc_ffi.OutboundState
import uniffi.sc_ffi.ReceiptMode
import uniffi.sc_ffi.VerifyLevel
import uniffi.sc_ffi.sasEmoji
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

// The screens follow the approved mock (mock-app/tools/screens, "D 端末"):
//
//   top bar      link state on the left, the screen's name on the right
//   body         `$ command`, then log lines, rows and boxes
//   bottom bar   function keys in cells
//
// 画面は、承認済みのモック（mock-app/tools/screens の「D 端末」）に合わせる。上の帯は左に回線の
// 状態、右に画面の名前。本文は `$ コマンド`、ログの行、行と枠。下の帯はマスのファンクションキー。

// A chat shows the inbox only while something may still be missing.
// トークでは、まだ届いていないものがありうる間だけ、受け取りの状態を出す。
private val INBOX_UNSETTLED = setOf(InboxState.LOST, InboxState.DOWN, InboxState.CONNECTING, InboxState.COLLECTING)

/** A size of the mock with space between its letters. モックでの大きさ。字の間を空ける。 */
private fun spaced(size: Int, gap: Int, weight: FontWeight = FontWeight.Normal): TextStyle =
    Term.sized(size, weight).copy(letterSpacing = (gap * Term.scale).sp)

/** What is going on with incoming messages. 受け取りの進み具合。 */
@Composable
private fun InboxLine(activity: ActivityRow?) {
    when (activity?.inbox) {
        InboxState.LOST -> Log(Mark.Warn, R_INBOX_LOST, Term.Warn)
        InboxState.DOWN -> Log(Mark.Warn, R_INBOX_DOWN, Term.Warn)
        InboxState.CONNECTING -> Working(R_INBOX_CONNECTING)
        InboxState.COLLECTING -> Working(R_INBOX_COLLECTING)
        InboxState.WATCHING -> Log(Mark.Ok, R_INBOX_WATCHING, Term.Dim)
        InboxState.NO_MAILBOX -> Log(Mark.Note, R_INBOX_NONE, Term.Dim)
        null -> {}
    }
}

/** A wait the user can cut short: why, and a way to send now. 利用者が打ち切れる待ち。理由と、今すぐ送る手段。 */
@Composable
private fun WaitingLine(text: String, sendNow: () -> Unit) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.weight(1f, fill = false)) { Log(Mark.Warn, text, Term.Warn) }
        Tap("[$R_SEND_NOW]", Term.Green, action = sendNow)
    }
}

/** What is going on with the messages to the contact on screen. 表示中の相手への送出の進み具合。 */
@Composable
private fun OutboundLine(activity: ActivityRow?, now: ULong, sendNow: () -> Unit) {
    when (activity?.outbound) {
        OutboundState.CONNECTING -> Working(R_OUT_CONNECTING)
        OutboundState.DEPOSITING -> Working(R_OUT_DEPOSITING)
        OutboundState.NEEDS_LINK -> Log(Mark.Warn, R_OUT_NEEDS_LINK, Term.Warn)
        // The delay the user chose is running. 利用者が選んだ時間差の途中。
        OutboundState.HELD -> WaitingLine("$R_HELD ${countdown(secondsLeft(activity.heldUntil, now))}", sendNow)
        OutboundState.DOWN -> WaitingLine(R_OUT_DOWN, sendNow)
        OutboundState.IDLE, null -> {}
    }
    when (activity?.link) {
        LinkPhase.DIALING -> Working(
            if (activity.outbound == OutboundState.NEEDS_LINK) R_LINK_DIALING_NEEDED else R_LINK_DIALING,
        )
        LinkPhase.WAITING -> Log(Mark.Note, R_LINK_WAITING, Term.Dim)
        LinkPhase.UP, LinkPhase.CLOSED, null -> {}
    }
}

private fun secondsLeft(until: ULong, now: ULong): Long = if (until > now) (until - now).toLong() else 0L

// ---- the keypad ----

/** Digit order of the on-screen keypad. 画面の数字キーの並び。 */
enum class KeyOrder {
    /** New order every time, for passcodes (spec 7.7). 開くたびに変える。パスコード用。 */
    SHUFFLED,

    /** 1 to 9 then 0, for exchange codes. 1〜9、0 の順。鍵交換の番号用。 */
    FIXED,
}

/** How the keypad shows what was typed. 入力した数字の見せ方。 */
sealed interface KeyEcho {
    /** One `*` a digit, after a name: `passcode: **`. 1 桁につき `*` を 1 つ。名前の後に出す。 */
    class Masked(val name: String) : KeyEcho

    /** The digits themselves, large, in threes. 数字そのもの。大きく、3 桁ずつ。 */
    data object Digits : KeyEcho
}

/**
 * Digits are typed here, never through the OS keyboard. The keys sit at the
 * foot of the screen, edge to edge, as in the mock. `leave` is a key above
 * the pad, on the left: the way out.
 * 数字はここで入力し、OS のキーボードを通さない。キーは、モックと同じく、画面の下端に端から
 * 端まで並ぶ。`leave` は、キーの上、左側に置く、抜ける手段。
 */
@Composable
fun ColumnScope.Keypad(order: KeyOrder, echo: KeyEcho, leave: FnKey? = null, onDone: (String) -> Unit) {
    var typed by remember { mutableStateOf("") }
    val digits = remember {
        val base = "1234567890".toList()
        if (order == KeyOrder.SHUFFLED) base.shuffled() else base
    }

    Typed(echo, typed)
    Spacer(Modifier.weight(1f).heightIn(min = Term.length(8)))
    if (leave != null) {
        Tap(leave.label, leave.color, action = leave.action)
        LeaveOnBack(listOf(leave))
    }
    val sound = if (echo is KeyEcho.Masked) PressSound.Silent else PressSound.Key

    Column(Modifier.bleed()) {
        for (row in digits.take(9).chunked(3)) {
            Rule()
            PadRow { row.forEach { digit -> PadKey(digit.toString(), null, sound) { typed += digit } } }
        }
        Rule()
        PadRow {
            PadKey(t("訂正"), IconName.Delete, sound) { typed = typed.dropLast(1) }
            PadKey(digits[9].toString(), null, sound) { typed += digits[9] }
            PadKey(t("確定"), IconName.Enter, sound) {
                onDone(typed)
                typed = ""
            }
        }
    }
}

@Composable
private fun Typed(echo: KeyEcho, typed: String) {
    OwnPrompt()
    Row(verticalAlignment = Alignment.CenterVertically) {
        when (echo) {
            is KeyEcho.Masked -> {
                Line("${echo.name}: ", Term.Bright, Term.sized(ECHO_SIZE))
                Line("*".repeat(typed.length), Term.Bright, spaced(ECHO_SIZE, 5))
                Line("▮", cursorColor(), Term.sized(ECHO_SIZE))
            }
            KeyEcho.Digits -> {
                Line(grouped(typed), Term.Bright, spaced(DIGITS_SIZE, 4))
                Line("▮", cursorColor(), Term.sized(DIGITS_SIZE))
            }
        }
    }
}

private const val ECHO_SIZE = 22
private const val DIGITS_SIZE = 44

/** Digits in threes: `482 913`. 数字を 3 桁ずつに区切る。 */
fun grouped(digits: String): String = digits.chunked(3).joinToString(" ")

// A fixed height: rows that stretch would push the echo off the screen.
// 高さは固定。伸びる行だと、入力の表示が画面の外に出る。
@Composable
private fun PadRow(keys: @Composable RowScope.() -> Unit) {
    Row(Modifier.fillMaxWidth().height(Term.length(64)), content = keys)
}

@Composable
private fun RowScope.PadKey(name: String, icon: IconName?, sound: PressSound, action: () -> Unit) {
    Box(
        Modifier.weight(1f).fillMaxHeight().border(0.5.dp, Term.Line).sounding(sound).clickable(onClick = action).semantics {
            contentDescription = "key $name"
        },
        contentAlignment = Alignment.Center,
    ) {
        if (icon == null) {
            Line(name, Term.Bright, Term.sized(24, FontWeight.Medium))
        } else {
            Icon(icon, Term.Text, size = 24)
        }
    }
}

// ---- set-up, unlock, wait ----

private const val APP_NAME = "sinsyo ${BuildConfig.VERSION_NAME}"

/** The frame before the vault is open: the app's name, and no link. 解錠前の枠。アプリの名前と、未接続の回線。 */
@Composable
private fun ClosedFrame(
    backdrop: Backdrop = Backdrop.None,
    notice: String = "",
    keys: List<FnKey> = emptyList(),
    body: @Composable ColumnScope.() -> Unit,
) {
    Frame("", BarItem.Words(APP_NAME, Term.Dim), right = BarItem.LinkOff, backdrop = backdrop, notice = notice, keys = keys, body = body)
}

@Composable
fun SetupScreen(model: Model) {
    var route by remember { mutableStateOf<Route?>(null) }
    var bridgesEntered by remember { mutableStateOf(false) }
    val chosen = route

    // A new device may become a mailbox only, instead (spec 6.1).
    // 新しい端末は、代わりに、預かり専用にもできる。
    val keeper = listOf(FnKey(t("保管専用化")) { model.go(Screen.KeeperSetup) })

    when {
        chosen == null -> SetupRoute(model, RouteStage.FirstRun, keeper) { route = it }
        chosen == Route.Obfs4 && !bridgesEntered -> SetupBridges(model, { route = null }) { bridgesEntered = true }
        else -> SetupPasscode(model, chosen)
    }
}

/** The ways to Tor, as a menu. Tor へのつなぎ方のメニュー。 */
private fun routeItems(choose: (Route) -> Unit): List<MenuItem> = listOf(
    MenuItem(t("直接接続"), "Tor") { choose(Route.Direct) },
    MenuItem(t("Snowflake 経由"), "bridge") { choose(Route.Snowflake) },
    MenuItem(t("obfs4 ブリッジ経由"), "bridge") { choose(Route.Obfs4) },
)

@Composable
private fun RouteNotes() {
    Log(Mark.Warn, t("直接: Tor 利用、通信事業者判明"))
    Log(Mark.Note, t("Snowflake: ビデオ通話偽装。設定不要"), Term.Dim)
    Log(Mark.Note, t("obfs4: 入手済ブリッジ行貼付"), Term.Dim)
}

/** A mailbox-only device needs only a way to Tor. 預かり専用の端末に要るのは、Tor へのつなぎ方だけ。 */
@Composable
fun KeeperSetupScreen(model: Model, start: (Route) -> Unit) {
    var bridges by remember { mutableStateOf(false) }
    if (bridges) {
        SetupBridges(model, { bridges = false }) { start(Route.Obfs4) }
        return
    }
    val items = routeItems { if (it == Route.Obfs4) bridges = true else start(it) }

    ClosedFrame(notice = model.notice, keys = listOf(FnKey(t("前頁")) { model.go(Screen.Setup) })) {
        Scroll {
            Cmd("setup mailbox")
            Line(t("本端末ー保管専用化"), Term.Bright)
            Log(Mark.Note, t("別端末不在中着信ー7 日間保管"), Term.Dim)
            Log(Mark.Note, R_KEEPER_RUNS, Term.Dim)
            Log(Mark.Warn, t("通常利用復帰: 要全データ消去"))
            Gap(12)
            Menu(items)
        }
    }
}

/** The mailbox this device keeps: its pairing code, then what it holds. この端末の預かり役。組み合わせの QR、その後は保管の状況。 */
@Composable
fun KeeperScreen(model: Model) {
    LaunchedEffect(Unit) {
        while (true) {
            model.pollKeeper()
            delay(KEEPER_POLL_MS)
        }
    }
    val status = model.keeper
    val code = status?.qr
    // Shown stopped only after a start failed or was given up: starting has its own screen.
    // 停止中と出るのは、起動に失敗したか、やめた後だけ。起動中は別の画面。
    val stopped = status?.running != true
    val retry = listOf(FnKey(t("再試行"), Term.Green) { model.start() })
    val keys = (if (stopped) retry else emptyList()) + FnKey(t("全消去"), Term.Red) { model.go(Screen.KeeperLeave) }

    Frame("mailbox", BarItem.Words(APP_NAME, Term.Dim), backdrop = Backdrop.Rounds, notice = model.notice, keys = keys) {
        Scroll {
            Cmd("mailbox serve")
            if (stopped) Log(Mark.Warn, t("保管役 停止中")) else Log(Mark.Ok, t("保管役 動作中"))
            Log(Mark.Note, R_KEEPER_RUNS, Term.Dim)
            if (status?.paired == true) {
                Log(Mark.Ok, t("所有者端末ーペアリング済"))
                ReachLine(status.reach, KEEPER_SERVING)
                Sec(t("保管"))
                Ln(t("保管量"), "${status.storedBytes / BYTES_PER_KIB} KiB")
                Ln(t("保管期間"), "7d", valueColor = Term.Dim)
                Ln("onion", status.onion.take(ONION_SHOWN) + "…", valueColor = Term.Dim)
            }
            if (status != null && code != null) {
                ReachLine(status.reach, KEEPER_PAIRING)
                Gap(8)
                QrCode(code, Modifier.widthIn(max = QR_WIDTH).align(Alignment.CenterHorizontally))
                Log(Mark.Note, t("10 分毎更新 · 1 回限定 · 第三者提示禁止"), Term.Dim)
            }
        }
    }
}

@Composable
fun KeeperLeaveScreen(model: Model) {
    // The key that opened this screen was in the same place.
    // この画面を開いたキーが、同じ場所にあった。
    val wipe = remember { Confirm().apply { arm() } }
    val keys = listOf(
        FnKey(t("取消"), command = "n") { model.go(Screen.Keeper) },
        FnKey(t("全消去"), Term.Red, "y") { if (wipe.pressed()) model.wipeNow() },
    )

    Frame("mailbox", BarItem.Words(APP_NAME, Term.Dim), notice = model.notice, keys = keys) {
        Cmd("mailbox wipe")
        Log(Mark.Warn, t("保管役停止。保管中着信ー同時全消去"))
        Log(Mark.Warn, t("所有者端末側: 要本保管役解除"))
        Log(Mark.Fail, t("復元不可"), Term.Red)
        Gap(14)
        Prompt("wipe all? [y/N]")
    }
}

/** Whether the mailbox reached itself through Tor. 預かり役が、Tor を通して自分自身に接続できたか。 */
@Composable
private fun ReachLine(reach: KeeperReach, texts: ReachTexts) {
    when (reach) {
        KeeperReach.PUBLISHING -> Working(texts.publishing)
        KeeperReach.REACHABLE -> Log(Mark.Ok, texts.reachable)
        KeeperReach.LOST -> Log(Mark.Warn, texts.lost, Term.Warn)
    }
}

private class ReachTexts(val publishing: String, val reachable: String, val lost: String)

private val KEEPER_PAIRING get() = ReachTexts(
    publishing = t("公開準備中（約 1 分）。読取不可"),
    reachable = t("読取可。所有者端末: 「保管役 > QR 読取」"),
    lost = t("接続確認不可。再確認中。読取不可"),
)
private val KEEPER_SERVING get() = ReachTexts(
    publishing = t("オニオンサービス公開処理中（通常 1 分以内）"),
    reachable = t("オニオンサービス接続確認済"),
    lost = t("オニオンサービス接続確認不可（再確認中）"),
)

private const val KEEPER_POLL_MS = 1000L
private const val BYTES_PER_KIB = 1024uL
const val ONION_SHOWN = 16
val QR_WIDTH = 260.dp

/** When the way to Tor is chosen; its command names the screen. Tor へのつなぎ方を選ぶ場面。コマンドは画面の名前。 */
private enum class RouteStage(val command: String) {
    FirstRun("setup"),
    Later("tor route"),
}

@Composable
private fun SetupRoute(model: Model, stage: RouteStage, keys: List<FnKey>, choose: (Route) -> Unit) {
    val items = routeItems(choose)

    ClosedFrame(notice = model.notice, keys = keys) {
        Scroll {
            Cmd(stage.command)
            // Said at first run only: once set up, the key is made and stays as it is.
            // 知らせるのは、初回設定だけ。設定が済むと鍵ができ、その後は変わらない。
            if (stage == RouteStage.FirstRun && model.screenLockMissing) {
                Log(Mark.Warn, R_NO_SCREEN_LOCK, Term.Warn)
                Log(Mark.Warn, R_NO_SCREEN_LOCK_HINT, Term.Warn)
            }
            Gap(10)
            Line(t("Tor 接続方法"), Term.Bright)
            Menu(items)
            Gap(10)
            RouteNotes()
        }
    }
}

@Composable
private fun SetupBridges(model: Model, back: () -> Unit, done: () -> Unit) {
    val keys = listOf(
        FnKey(t("前頁"), action = back),
        FnKey(t("次頁"), Term.Green) {
            val refusal = model.bridgeDraftRefusal()
            if (refusal == null) done() else model.say(refusal)
        },
    )

    ClosedFrame(notice = model.notice, keys = keys) {
        Cmd("setup bridges")
        Line(t("obfs4 ブリッジ · 1 行 1 件"), Term.Bright)
        Entry(model.bridgeDraft, "obfs4 192.0.2.1:443 ...", pasting = Pasting.Allowed, onChange = model::editBridges)
        Log(Mark.Note, t("本欄限定: 外部アプリ貼付可"), Term.Dim)
    }
}

/** The steps of the first passcode. 最初のパスコードの手順。 */
private enum class SetupStep(val title: String, val hint: String, val prompt: String) {
    New(t("パスコード設定"), t("数字 6-32 桁。8 桁以上推奨"), "passcode"),
    Again(t("パスコード（再入力）"), t("同一数字再入力"), "passcode"),
    Panic(t("パニック削除 PIN（任意）"), t("空欄確定: 省略"), "pin"),
}

@Composable
private fun SetupPasscode(model: Model, route: Route) {
    var step by remember { mutableStateOf(SetupStep.New) }
    var passcode by remember { mutableStateOf("") }

    ClosedFrame(notice = model.notice) {
        Cmd("setup passcode")
        Log(Mark.Note, t("起動毎必須 · 10 回不一致: 全データ消去"), Term.Dim)
        Log(Mark.Note, R_SETUP_WIPE_NOTE, Term.Dim)
        Gap(24)
        Line(step.title, Term.Bright)
        Log(Mark.Note, step.hint, Term.Dim)
        // The digits are hidden and the keys move: typed twice, or a slip
        // locks the user out at the next start. A new pad for each step.
        // 数字は見えず、キーの並びも変わる。2 回入力させないと、打ち間違いで次回から
        // 開けなくなる。手順ごとに新しいキー。
        key(step) {
            Keypad(KeyOrder.SHUFFLED, KeyEcho.Masked(step.prompt)) { typed ->
                model.say("")
                when (step) {
                    SetupStep.New -> {
                        passcode = typed
                        if (typed.length in PASSCODE_DIGITS) step = SetupStep.Again else model.say(R_INVALID)
                    }
                    SetupStep.Again -> {
                        if (typed != passcode) {
                            model.say(R_PASSCODE_MISMATCH)
                        }
                        step = if (typed == passcode) SetupStep.Panic else SetupStep.New
                    }
                    // Checked before Tor connects, not minutes later. Tor の接続の前に検査する。
                    SetupStep.Panic -> when (val refusal = pinRefusal(typed, passcode)) {
                        null -> model.setUp(passcode, typed, route)
                        else -> model.say(refusal)
                    }
                }
            }
        }
    }
}

// The same bounds as the prompt and the core. 案内の文と共通部品と同じ範囲。
private val PASSCODE_DIGITS = 6..32

@Composable
fun LockScreen(model: Model) {
    val erase = listOf(FnKey(t("全消去"), Term.Red) { model.go(Screen.LockErase) })

    ClosedFrame(Backdrop.MapStill, keys = if (model.vaultBroken) erase else emptyList()) {
        Cmd("boot")
        Log(Mark.Ok, "device key")
        // The wait is shown counting down, below. 待ち時間は、下で、減っていく表示にする。
        if (model.notice.isNotEmpty() && !model.notice.startsWith(R_PASSCODE_WAIT)) {
            Log(Mark.Warn, model.notice)
        }
        PasscodeWait(model)
        Gap(30)
        Row {
            Line("\$ ", Term.Dim)
            Line("unlock", Term.Text)
        }
        Keypad(KeyOrder.SHUFFLED, KeyEcho.Masked("passcode")) { model.unlock(it) }
    }
}

/**
 * Asks before a vault that cannot be opened is erased: without it the only
 * way on would be to delete the app.
 * 開けなくなった保存領域を消す前に確かめる。これがないと、先へ進むにはアプリを消すしかない。
 */
@Composable
fun LockEraseScreen(model: Model) {
    // The key that opened this screen was in the same place.
    // この画面を開いたキーが、同じ場所にあった。
    val wipe = remember { Confirm().apply { arm() } }
    val keys = listOf(
        FnKey(t("取消"), command = "n") { model.go(Screen.Lock) },
        FnKey(t("全消去"), Term.Red, command = "y") {
            if (wipe.pressed()) {
                model.wipeNow()
            }
        },
    )

    ClosedFrame(keys = keys) {
        Cmd("wipe")
        Log(Mark.Warn, t("全連絡先・全履歴ー消去。初回設定開始"))
        Log(Mark.Fail, t("復元不可"), Term.Red)
        Gap(14)
        Prompt("wipe all? [y/N]")
    }
}

/**
 * The wait after wrong passcodes, counting down. Asked once per notice and
 * counted here: the answer comes from a file.
 * 誤りの後の待ち時間。減っていく表示。知らせが変わるたびに 1 回だけ尋ね、ここで数える。
 * 答えは、ファイルから読むため。
 */
@Composable
fun PasscodeWait(model: Model) {
    var left by remember { mutableStateOf(0L) }
    LaunchedEffect(model.notice) {
        left = model.passcodeWait()
        while (left > 0) {
            delay(1000)
            left -= 1
        }
    }

    if (left > 0) {
        Log(Mark.Warn, "$R_PASSCODE_WAIT ${waitText(left)}", Term.Warn)
    }
}

/** `tor: 接続中 ...` gives the command `tor` and the work `接続中`. 文言を、コマンドと作業に分ける。 */
private fun splitBusy(text: String): Pair<String, String> {
    val parts = text.split(": ")
    val work = parts.last().replace(" ...", "").ifEmpty { R_WORKING }

    return (if (parts.size > 1) parts[0] else "wait") to work
}

/**
 * The start of Tor as the core reports it: whether a relay answered, the
 * switch to Snowflake, and Arti's estimate as a bar.
 * 共通部品が伝える Tor の起動の様子。中継の応答、Snowflake への切り替え、Arti の見積もりの棒。
 */
@Composable
private fun TorLines(progress: TorProgress) {
    if (progress.detour) {
        Log(Mark.Warn, R_TOR_DETOUR)
    }
    if (progress.answered) {
        Log(Mark.Ok, R_TOR_ANSWERED)
    } else {
        Working(R_TOR_ANSWER_WAIT)
    }
    Meter(progress.percent.toInt() * TOR_CELLS / PERCENT_FULL, TOR_CELLS, "${progress.percent}%")
}

private const val TOR_CELLS = 22
private const val PERCENT_FULL = 100

/** A wait with nothing to choose: what is being done, and for how long. 選ぶもののない待ち。何をしているかと、経過時間。 */
private fun busyKeys(model: Model): List<FnKey> {
    if (model.connecting) {
        return listOf(FnKey(R_CHANGE_ROUTE) { model.chooseRoute() })
    }
    if (model.stoppable != null) {
        return listOf(FnKey(t("中止"), Term.Red) { model.stopWait() })
    }

    return emptyList()
}

/**
 * Why the core would refuse this PIN; nothing typed means no PIN.
 * 共通部品がこの PIN を断る理由。空は「PIN なし」。
 */
private fun pinRefusal(pin: String, passcode: String): String? {
    if (pin.isEmpty()) {
        return null
    }
    if (pin.length !in PASSCODE_DIGITS) {
        return R_INVALID
    }

    return if (pin == passcode) R_PIN_SAME else null
}

/** How long the code on show still holds (spec 11, 60 s). 表示中の番号の残り時間。 */
@Composable
private fun CodeLife() {
    var left by remember { mutableStateOf(CODE_LIFE_SECS) }
    LaunchedEffect(Unit) {
        while (left > 0) {
            delay(1000)
            left -= 1
        }
    }

    Line(if (left > 0) t("{0} {1} 秒 · 発声禁止", R_CODE_LIFE, left) else R_CODE_OVER, Term.Warn)
}

@Composable
fun BusyScreen(model: Model, text: String) {
    // A way to Tor that stopped working must not lock the user out.
    // Tor へのつなぎ方が通じなくなっても、利用者を締め出さない。
    val keys = busyKeys(model)
    val (command, work) = splitBusy(text)

    var steps by remember { mutableStateOf(0) }
    var tor by remember { mutableStateOf(model.torStatus()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(SWEEP_STEP_MS)
            steps += 1
            tor = model.torStatus()
        }
    }

    Frame(
        "", BarItem.Words(APP_NAME, Term.Dim),
        right = if (model.connecting) BarItem.Link else BarItem.Words(command, Term.Dim),
        backdrop = if (model.connecting) Backdrop.MapLive else Backdrop.None, keys = keys,
    ) {
        if (model.connecting) {
            Cmd("unlock")
            Log(Mark.Ok, "passcode")
            Gap(10)
            Cmd("tor bootstrap")
        } else {
            Cmd(command)
        }
        Working(work)
        if (text == R_PUBLIC_JOINING) {
            Working(model.joinText)
        }
        // Tor starts at the first setup too, not only after an unlock.
        // Tor は、解錠の後だけでなく、初回設定でも起動する。
        if (text == R_CONNECTING) {
            TorLines(tor)
        } else {
            Sweep(steps)
        }
        Log(Mark.Note, t("経過 {0} 秒", steps * SWEEP_STEP_MS / 1000), Term.Dim)
        if (model.connecting) {
            Log(Mark.Note, R_CONNECTING_NOTE, Term.Dim)
        }
    }
}

/** A bar whose lit part moves along: work without a known end. 光る部分が動く棒。終わりの分からない作業。 */
@Composable
private fun Sweep(step: Int) {
    val at = step % (SWEEP_CELLS + SWEEP_LIT)
    val before = (at - SWEEP_LIT).coerceIn(0, SWEEP_CELLS)
    val lit = at.coerceAtMost(SWEEP_CELLS) - before
    val style = Term.sized(18)

    Row(Modifier.padding(vertical = Term.length(4))) {
        Line("░".repeat(before), Term.Dim, style)
        Line("█".repeat(lit), Term.Green, style)
        Line("░".repeat(SWEEP_CELLS - before - lit), Term.Dim, style)
    }
}

private const val SWEEP_CELLS = 22
private const val SWEEP_LIT = 6
private const val SWEEP_STEP_MS = 500L

/**
 * Another way to Tor, after the passcode: while connecting, or from the settings.
 * パスコードの後で、Tor へのつなぎ方を変える。接続中、または設定から。
 */
@Composable
fun RerouteScreen(model: Model) {
    var bridges by remember { mutableStateOf(false) }
    if (bridges) {
        SetupBridges(model, { bridges = false }) { model.reroute(Route.Obfs4) }
        return
    }

    // Without any way to Tor, the app can still open in local mode (spec 18.2).
    // Tor へのつなぎ方がなくても、ローカルモードでは開ける。
    val keys = listOf(
        FnKey(t("前頁")) { model.keepRoute() },
        FnKey(R_OPEN_LOCAL, Term.Warn) { model.go(Screen.ModeChoice) },
    )
    SetupRoute(model, RouteStage.Later, keys) { if (it == Route.Obfs4) bridges = true else model.reroute(it) }
}

// ---- contacts and key exchange ----

@Composable
fun ContactsScreen(model: Model) {
    val local = model.mode == Mode.LOCAL
    val keys = listOf(
        FnKey(t("追加"), Term.Green) { model.go(Screen.Add) },
        FnKey(R_GROUP_NAME) { model.go(Screen.GroupNew) },
        FnKey(t("一斉")) { model.go(Screen.Broadcast) },
        FnKey(R_MODE, if (local) Term.Warn else Term.Text) { model.go(Screen.ModeChoice) },
        FnKey(t("設定")) { model.go(Screen.Settings) },
        FnKey("help") { model.go(Screen.Help(0)) },
        FnKey(t("施錠"), Term.Red) { model.lockNow() },
    )

    // A radio that is off is said for as long as it lasts; any other notice comes first.
    // 無線が切れている間は、理由を出し続ける。ほかの知らせがあれば、そちらを先に出す。
    val radioOff = local && Shell.radio == RadioPower.OFF
    val notice = if (model.notice.isEmpty() && radioOff) R_BLUETOOTH_OFF else model.notice

    Frame(
        "", right = BarItem.Wipe(model.wipeDays), backdrop = if (local) Backdrop.Radar else Backdrop.Rain,
        notice = notice, keys = keys,
    ) {
        Cmd("contacts")
        LazyColumn(Modifier.weight(1f).bleed()) {
            items(model.contacts, key = { "c${it.id}" }) { contact -> ContactLine(contact) { model.openChat(contact) } }
            items(model.groups, key = { "g${it.chat}" }) { group -> GroupLine(group) { openGroupLine(model, group) } }
            if (model.offers.isNotEmpty()) {
                item { OffersLine(model.offers.size) { model.go(Screen.Offers) } }
            }
            if (model.contacts.isEmpty() && model.groups.isEmpty()) {
                item { Box(Modifier.padding(horizontal = Term.Side)) { Log(Mark.Note, t("連絡先ー未登録。「追加」ー登録"), Term.Dim) } }
            }
            item { ContactsFoot(model, local) }
        }
        // A text for many is sent from here; nothing leaves once the app is closed (decision D310).
        // 一斉送信はここから送る。閉じると送出が止まる。
        if (model.activity?.unsent == true) {
            Log(Mark.Warn, R_UNSENT_KEEP_OPEN, Term.Warn)
        }
    }
}

private fun openGroupLine(model: Model, group: GroupRow) {
    if (group.invited) model.go(Screen.GroupInvite(group)) else model.openGroup(group.chat, group.name)
}

@Composable
private fun OffersLine(count: Int, open: () -> Unit) {
    Column(Modifier.fillMaxWidth().press("intro --list", open).semantics { contentDescription = "offers" }) {
        Row(
            Modifier.heightIn(min = Term.touch).padding(vertical = Term.length(10), horizontal = Term.Side),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(IconName.Forward)
            Line(t(" 紹介 "), Term.Text)
            Line("· ", Term.Dim)
            Line(t("{0} 件", count), Term.Text)
            Spacer(Modifier.weight(1f))
            Icon(IconName.Hourglass, Term.Warn, size = 14)
        }
        Rule(Term.Faint)
    }
}

// Local mode has no mailboxes; it shows what this device carries instead.
// ローカルモードには預かり役がない。代わりに、この端末が運んでいるものを出す。
@Composable
private fun ContactsFoot(model: Model, local: Boolean) {
    val open: () -> Unit = { if (local) model.showRelay() else model.go(Screen.Mailboxes) }
    val name = if (local) R_RELAY else R_MAILBOX_NAME

    Row(
        Modifier.fillMaxWidth().press("select $name", open).semantics { contentDescription = name }
            .heightIn(min = Term.touch).padding(vertical = Term.length(10), horizontal = Term.Side),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (local) {
            Line("$R_RELAY ", Term.Dim, Term.Small)
            Line("${model.relay?.held ?: 0u}", Term.Bright, Term.Small)
            Line(" / ${model.relay?.capacity ?: 0u} ", Term.Dim, Term.Small)
            Line(">", Term.Green, Term.Small)
        } else {
            Icon(IconName.Mailbox, Term.Dim, size = 14)
            Spacer(Modifier.width(Term.length(6)))
            MailboxState(model.activity)
            Spacer(Modifier.weight(1f))
            Line(">", Term.Dim, Term.Small)
        }
    }
}

/** The own mailbox in one line: a square for its state, and what is going on. 自分の預かり役を 1 行で。状態の四角と、今していること。 */
@Composable
private fun MailboxState(activity: ActivityRow?) {
    when (activity?.inbox) {
        InboxState.LOST -> LinkMark(LinkState.Down, R_INBOX_LOST)
        InboxState.DOWN -> LinkMark(LinkState.Down, R_INBOX_DOWN)
        InboxState.CONNECTING -> LinkMark(LinkState.Connecting, R_INBOX_CONNECTING)
        InboxState.COLLECTING -> LinkMark(LinkState.Connecting, R_INBOX_COLLECTING)
        InboxState.WATCHING -> LinkMark(LinkState.Up, R_INBOX_WATCHING)
        InboxState.NO_MAILBOX, null -> LinkMark(LinkState.Off, R_INBOX_NONE)
    }
}

/** The count of unread messages, black on green. 未読の数。緑の地に黒。 */
@Composable
fun UnreadBadge(count: String) {
    Line(
        count, Color.Black, Term.sized(11, FontWeight.Bold),
        Modifier.background(Term.Green).padding(horizontal = Term.length(5)),
    )
}

/** The columns of a row in the list of contacts, as in the mock. 連絡先の一覧の行の列。モックと同じ。 */
@Composable
private fun ListRow(mark: String, unread: UInt, verify: VerifyLevel?, open: () -> Unit, name: @Composable () -> Unit) {
    val roomy = Term.look == Look.Roomy

    Column(Modifier.fillMaxWidth().background(if (unread > 0u) Term.Chosen else Color.Transparent).press("open $mark", open)) {
        Row(
            Modifier.heightIn(min = Term.touch).padding(vertical = if (roomy) 8.dp else 11.dp, horizontal = Term.Side),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // Larger text leaves no room for a column of fingerprints: it goes under the name.
            // 文字を大きくすると、指紋の列の幅が足りない。名前の下に置く。
            if (roomy) {
                Column(Modifier.weight(1f)) {
                    name()
                    Line(mark, Term.Dim, Term.Small)
                }
            } else {
                Line(mark, Term.Dim, Term.Small, Modifier.width(Term.length(86)))
                Box(Modifier.weight(1f)) { name() }
            }
            Row(Modifier.width(Term.length(64)), verticalAlignment = Alignment.CenterVertically) {
                if (unread > 0u) {
                    Icon(IconName.Message, Term.Green, words = t("未読"))
                    Spacer(Modifier.width(Term.length(4)))
                    UnreadBadge("$unread")
                }
            }
            Box(Modifier.width(Term.length(40)), contentAlignment = Alignment.CenterEnd) {
                if (verify != null) {
                    val (icon, color) = verifyIcon(verify)
                    Icon(icon, color, words = verifyText(verify))
                }
            }
        }
        Rule(Term.Faint)
    }
}

@Composable
private fun GroupLine(group: GroupRow, open: () -> Unit) {
    ListRow("grp", group.unread, null, open) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Line(group.name, Term.Bright, Term.Name)
            Spacer(Modifier.width(Term.length(6)))
            if (group.invited) {
                Line(R_GROUP_INVITED, Term.Warn, Term.Small)
            } else {
                Line(t("{0}人", group.others.toInt() + 1), Term.Dim, Term.Small)
            }
        }
    }
}

@Composable
private fun ContactLine(contact: ContactRow, open: () -> Unit) {
    ListRow(contact.fingerprint, contact.unread, contact.verify, open) {
        Line(contact.label, Term.Bright, Term.Name)
        if (contact.receiveBroken) {
            Line(" $R_RECEIVE_BROKEN_MARK", Term.Warn, Term.Small)
        }
        if (contact.peerNewer) {
            Line(" $R_PEER_NEWER_MARK", Term.Warn, Term.Small)
        }
    }
}

fun sasText(sas: List<Int>): String = sasEmoji().let { table -> sas.joinToString(" ") { table[it % table.size] } }

/**
 * The four pictures to compare, numbered, in boxes, as in the mock.
 * 照合する 4 つの絵。番号つきの枠に入れる。モックと同じ。
 */
@Composable
fun SasGrid(sas: List<Int>) {
    val table = remember { sasEmoji() }
    val gap = Term.length(6)

    // One name for the whole grid: the scripts compare it between devices.
    // 格子全体で 1 つの名前。スクリプトが、端末の間で比べる。
    Column(Modifier.clearAndSetSemantics { contentDescription = "sas ${sasText(sas)}" }) {
        for (row in 0 until SAS_SIDE) {
            Row {
                for (column in 0 until SAS_SIDE) {
                    val index = row * SAS_SIDE + column
                    if (column > 0) {
                        Spacer(Modifier.width(gap))
                    }
                    SasCell(index, sas.getOrNull(index)?.let { table[it % table.size] }.orEmpty())
                }
            }
            Spacer(Modifier.height(gap))
        }
    }
}

@Composable
private fun RowScope.SasCell(index: Int, picture: String) {
    Box(Modifier.weight(1f).height(Term.length(118)).border(1.dp, Term.Edge)) {
        Line(picture, Term.Bright, Term.sized(50), Modifier.align(Alignment.Center))
        Line("[${index + 1}]", Term.Dim, Term.Small, Modifier.padding(start = 8.dp, top = 4.dp))
    }
}

private const val SAS_SIDE = 2

/** The frame of the screens of an exchange in person: its name and the step. 対面の鍵交換の画面の枠。名前と手順。 */
@Composable
private fun KxFrame(step: String, notice: String = "", keys: List<FnKey>, body: @Composable ColumnScope.() -> Unit) {
    Frame("", BarItem.Words(t("鍵交換"), Term.Bright), right = BarItem.Words(step, Term.Dim), notice = notice, keys = keys, body = body)
}

@Composable
fun KxRoleScreen(model: Model, askPermission: (() -> Unit) -> Unit) {
    val items = listOf(
        MenuItem(t("番号表示"), t("表示側")) { askPermission { model.exchangeAsA() } },
        MenuItem(t("番号入力"), t("入力側")) { askPermission { model.exchangeAsB() } },
    )

    Frame("add", notice = model.notice, keys = listOf(FnKey(t("前頁")) { model.go(Screen.Add) })) {
        Cmd("kx")
        Gap(8)
        Menu(items)
        Gap(10)
        Log(Mark.Note, t("Bluetooth 使用 · 位置情報不使用"), Term.Dim)
    }
}

private fun stopKey(model: Model) = FnKey(t("中止"), Term.Red) { model.cancelExchange() }

/** The made-up IDs of the two devices of an exchange, side by side. 交換する 2 台の疑似 ID を並べる。 */
@Composable
private fun IdPair(mine: String, theirs: String) {
    Boxed {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IdSide(R_ME, mine, Term.Bright, Alignment.Start)
            Line("⇄", Term.Dim)
            IdSide(t("相手"), theirs, Term.Green, Alignment.End)
        }
    }
}

@Composable
private fun RowScope.IdSide(title: String, id: String, color: Color, edge: Alignment.Horizontal) {
    Column(Modifier.weight(1f), horizontalAlignment = edge) {
        Line(title, Term.Dim, Term.Small)
        Line(id.ifEmpty { "----" }, if (id.isEmpty()) Term.Dim else color, spaced(30, 3))
    }
}

@Composable
fun KxShowScreen(model: Model) {
    KxFrame(t("手順 1/3 番号"), keys = listOf(stopKey(model))) {
        Cmd("kx --show")
        Log(Mark.Ok, t("番号生成"))
        Gap(8)
        IdPair(model.kxPseudoId, "")
        // What the scripts type on the other device. スクリプトが、相手の端末に入力するもの。
        TestMark("id ${model.kxPseudoId}")
        TestMark("code ${model.kxDigits}")
        Gap(22)
        Line(t("相手入力用番号"), Term.Dim)
        Line(grouped(model.kxDigits), Term.Bright, spaced(56, 3))
        CodeLife()
        Gap(22)
        Working(t("相手入力待機"))
    }
}

@Composable
fun KxPickScreen(model: Model) {
    KxFrame(t("手順 1/3 近接検出"), keys = listOf(stopKey(model))) {
        Cmd("ble scan --sort rssi")
        model.kxPeers.forEach { peer ->
            Row(
                Modifier.fillMaxWidth().press("kx --pick") { model.pick(peer) }.heightIn(min = Term.touch)
                    .padding(vertical = Term.length(11)),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Line(">", Term.Green, modifier = Modifier.width(Term.length(28)))
                Line(peer.pseudoId, Term.Green, spaced(20, 2), Modifier.width(Term.length(96)))
                Line("${peer.rssi} dBm", Term.Dim)
            }
        }
        Gap(10)
        Working(if (model.kxPeers.isEmpty()) t("探索中。要端末近接") else t("探索中"))
        Log(Mark.Note, t("相手画面同一 ID ー選択"), Term.Dim)
    }
}

@Composable
fun KxInputScreen(model: Model) {
    KxFrame(t("手順 2/3 番号"), model.notice, emptyList()) {
        Cmd("kx --join")
        Log(Mark.Ok, t("{0} 接続済", model.kxPseudoId))
        Gap(22)
        Line(t("相手画面番号"), Term.Dim)
        Keypad(KeyOrder.FIXED, KeyEcho.Digits, stopKey(model)) { model.enterDigits(it) }
    }
}

@Composable
fun KxVerifyScreen(model: Model) {
    // Far apart, the two cannot hold the screens side by side: the contact
    // is registered unverified, and nothing asks for "same".
    // 遠隔では画面を並べられない。「一致」を求めず、未確認で登録する。
    val remote = model.kxPeer == PeerPlace.Remote
    val keys = listOf(
        FnKey(if (remote) t("中止") else t("不一致"), Term.Red) { model.emojiDiffer() },
        FnKey(if (remote) t("続行") else t("一致"), Term.Green) { model.emojiMatch() },
    )

    KxFrame(if (remote) t("手順 3/3 登録") else t("手順 3/3 照合"), keys = keys) {
        Cmd("kx --verify")
        Log(Mark.Ok, t("鍵確立"))
        Gap(10)
        Line(if (remote) R_KX_REMOTE_NOTE else t("相手画面照合（順序同一）"), Term.Bright)
        Gap(8)
        SasGrid(model.kxSas)
        Gap(4)
        Log(Mark.Warn, if (remote) R_KX_REMOTE_WARN else t("不一致 → 中間者介入。登録中止"))
    }
}

@Composable
fun KxNameScreen(model: Model) {
    var name by remember { mutableStateOf("") }
    val keys = listOf(
        FnKey(t("省略")) { model.nameContact("") },
        FnKey(t("保存"), Term.Green) { model.nameContact(name) },
    )

    Frame("", BarItem.Words(t("鍵交換"), Term.Bright), right = BarItem.Words(t("完了"), Term.Green), notice = model.notice, keys = keys) {
        Cmd("name")
        Log(Mark.Ok, t("照合一致 · 登録"))
        Gap(18)
        Line(t("呼称"), Term.Dim)
        Entry(name, t("名前")) { name = it }
    }
}

/**
 * A text field with the app's own keyboard below it. `value` is the text
 * with what is being composed; setting it from outside replaces both.
 * `prompt` stands before the text: `>`, or the field's name. `trailing` is a
 * key inside the field, at its right end.
 * アプリ内キーボードつきの入力欄。`value` は、変換中の文字を含む全体。外から設定すると、
 * 両方を置き換える。`prompt` は文字の前に置くもの。`>`、または欄の名前。`trailing` は、欄の中、
 * 右端に置くキー。
 */
@Composable
fun Entry(
    value: String,
    hint: String,
    modifier: Modifier = Modifier,
    pasting: Pasting = Pasting.Refused,
    prompt: String = ">",
    trailing: (@Composable () -> Unit)? = null,
    onChange: (String) -> Unit,
) {
    val model = LocalModel.current ?: return
    val pad = remember { Pad(model.dict, model.kanaKeys, onChange) }
    val clipboard = LocalClipboardManager.current
    LaunchedEffect(value) {
        if (value != pad.whole) pad.set(value)
    }

    val host = LocalPadHost.current
    val paste: (() -> Unit)? = if (pasting == Pasting.Allowed) ({ clipboard.getText()?.text?.let(pad::paste) }) else null

    PadField(pad, hint, prompt, modifier, trailing)
    // The frame draws the keys of the open field (see [PadHost]). 開いた入力欄のキーは、画面の枠が描く。
    if (pad.open) {
        DisposableEffect(pad) {
            host.show(pad, paste)
            onDispose { host.hide(pad) }
        }
    }
}

// ---- chat ----

/** How messages reach the contact now. 今、メッセージが相手に届く経路。 */
private fun wayText(activity: ActivityRow?): String = when {
    activity?.link == LinkPhase.UP -> t("直接")
    activity?.away == AwayPath.MAILBOX -> t("保管役経由")
    // No mailbox on the other side: nothing leaves before a link is up.
    // 相手側に預かり役がない。接続ができるまで、何も出ていかない。
    else -> R_LINK_ONLY
}

/** The keys under the entry of a chat. トークの入力欄の下のキー。 */
private class Media(val pickPicture: () -> Unit, val record: () -> Unit)

/** What tells one chat from another on its bar and to the scripts. 帯とスクリプトが、トークを見分けるためのもの。 */
private class TalkHead(val title: BarItem, val way: String, val heading: String, val mark: String)

@Composable
fun ChatScreen(model: Model, chat: Screen.Chat, pickPicture: () -> Unit, record: () -> Unit) {
    val fingerprint = model.contact(chat.contact)?.fingerprint.orEmpty()
    val title = BarItem.Title(chat.label, fingerprint, t("相手")) { model.go(Screen.Contact(chat.contact)) }
    val way = if (model.mode == Mode.LOCAL) "" else wayText(model.activity)

    Talk(model, TalkHead(title, way, "", "\$ chat ${chat.label}"), TalkKind.Direct, Media(pickPicture, record)) {
        model.send(chat.contact, it)
    }
}

@Composable
fun GroupScreen(model: Model, group: Screen.Group, pickPicture: () -> Unit, record: () -> Unit) {
    val title = BarItem.Title(group.name, "grp", t("情報")) { model.showGroupInfo(group.chat, group.name) }
    val linked = model.members.count { it.contact != null }
    val heading = t("{0}人 · 接続 {1}/{2}", model.members.size, linked, (model.members.size - 1).coerceAtLeast(0))

    Talk(model, TalkHead(title, "", heading, "\$ group ${group.name}"), TalkKind.Group, Media(pickPicture, record)) {
        model.sendToGroup(group.chat, it)
    }
}

/** Whose messages a chat holds. トークの種類。 */
enum class TalkKind { Direct, Group }

/**
 * The chat itself, laid out as the mock: bar, lines, progress, the entry
 * with its send key, then the picture and record keys.
 * トークの本体。モックの配置。帯、行、進み具合、送信キーつきの入力欄、画像と録音のキー。
 */
@Composable
private fun Talk(model: Model, head: TalkHead, kind: TalkKind, media: Media, send: (String) -> Boolean) {
    val local = model.mode == Mode.LOCAL
    val now by clock(model)
    val host = LocalPadHost.current
    val right = if (local) BarItem.Link else BarItem.Words(head.way, Term.Dim)
    BackHandler { model.closeChat() }
    ClosePadOnBack()

    Ground(if (local) Backdrop.Radar else Backdrop.Globe, Term.chatFade) {
        TopBar(BarItem.Key(t("退室"), Term.Dim) { model.closeChat() }, head.title, right)
        TestMark(head.mark)
        if (!local && LocalReach.current == Reach.Offline) {
            OfflineLine()
        }
        if (head.heading.isNotEmpty()) {
            Line(head.heading, Term.Dim, Term.Tiny, Modifier.padding(horizontal = Term.Side, vertical = Term.length(6)))
            Rule()
        }
        Column(Modifier.weight(1f).padding(horizontal = Term.Side).padding(top = Term.length(6)).printDown()) {
            MessageList(model, now, model.activity, kind, Modifier.weight(1f))
            if (model.activity?.inbox in INBOX_UNSETTLED) {
                InboxLine(model.activity)
            }
            OutboundLine(model.activity, now) { model.syncNow() }
            // Nothing leaves once the app is closed (decision D310). 閉じると送出が止まる。
            if (model.hasUnsent()) {
                Log(Mark.Warn, R_UNSENT_KEEP_OPEN, Term.Warn)
            }
            if (model.receiveBroken()) {
                Log(Mark.Warn, R_RECEIVE_BROKEN, Term.Warn)
            }
            if (model.peerNewer()) {
                Log(Mark.Warn, R_PEER_NEWER, Term.Warn)
            }
        }
        NoticeLine(model.notice)
        Rule()
        TalkFoot(local, host.pad == null, media, send)
        host.pad?.let { PadKeys(it, host.paste) }
    }
}

@Composable
private fun TalkFoot(local: Boolean, withMedia: Boolean, media: Media, send: (String) -> Boolean) {
    var draft by remember { mutableStateOf("") }
    val sendDraft = {
        // A text that could not be queued stays in the entry. 受け付けられなかった文は、入力欄に残す。
        if (draft.isNotBlank() && send(draft)) {
            draft = ""
        }
    }

    Column(Modifier.padding(horizontal = Term.Side).padding(top = Term.length(10), bottom = Term.length(8))) {
        Entry(
            draft, t("メッセージ"),
            trailing = {
                Box(
                    Modifier.sounding(PressSound.Key).clickable(onClick = sendDraft).heightIn(min = Term.touch).semantics { contentDescription = t("送信") }
                        .padding(vertical = Term.length(8)).padding(start = Term.length(8)),
                    contentAlignment = Alignment.Center,
                ) { Line(t("送信"), if (draft.isEmpty()) Term.Dim else Term.Green, Term.Small) }
            },
        ) { draft = it }
        if (withMedia) {
            Gap(8)
            MediaKeys(local, media)
        }
    }
}

// Local mode carries no pictures (spec 18.4). ローカルモードでは、画像を運ばない。
@Composable
private fun MediaKeys(local: Boolean, media: Media) {
    val style = Term.sized(12, FontWeight.Medium)
    val picture = if (local) style.copy(textDecoration = TextDecoration.LineThrough) else style

    Row(Modifier.height(Term.length(44))) {
        Box(
            Modifier.fillMaxHeight().border(1.dp, Term.Edge).sounding(if (local) PressSound.Silent else PressSound.Key)
                .clickable(enabled = !local, onClick = media.pickPicture)
                .padding(horizontal = Term.length(12)),
            contentAlignment = Alignment.Center,
        ) { Line(R_PICTURE, if (local) Term.Dim else Term.Text, picture) }
        Spacer(Modifier.width(Term.length(8)))
        Row(
            Modifier.weight(1f).fillMaxHeight().border(1.dp, Term.Red).sounding(PressSound.Key).clickable(onClick = media.record),
            horizontalArrangement = androidx.compose.foundation.layout.Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Line("● $R_RECORD", Term.Red, style)
            if (local) {
                Line("  10s", Term.Dim, style)
            }
        }
    }
}

/** The messages of the chat on screen; it opens at the last one. 表示中のトークのメッセージ。最後の 1 通の位置で開く。 */
@Composable
fun MessageList(model: Model, now: ULong, activity: ActivityRow?, kind: TalkKind, modifier: Modifier = Modifier) {
    val messages = model.messages
    val listState = rememberLazyListState()
    LaunchedEffect(messages.size) {
        if (messages.isNotEmpty()) listState.scrollToItem(messages.size - 1)
    }

    LazyColumn(modifier.fillMaxWidth(), listState) {
        // The whole id: two ids with one 32-bit hash would crash the list.
        // id の全体を使う。32 ビットのハッシュが重なると、一覧が落ちる。
        itemsIndexed(messages, key = { _, message -> message.id.joinToString(",") }) { index, message ->
            val notice = message.notice
            if (notice != null) {
                NoticeLine("${model.memberName(message.member)}: ${noticeWord(notice)}")
                return@itemsIndexed
            }

            val named = kind == TalkKind.Group && !message.outgoing
            val lastOwn = message.outgoing && index == messages.indexOfLast { it.outgoing }
            // Only what is still on this device, and only between two people.
            // まだ端末にあるものだけ。1 対 1 のトークだけ。
            val held = kind == TalkKind.Direct && message.outgoing && message.delivery == Delivery.WAITING
            val around = MessageAround(
                now, activity, if (named) model.memberName(message.member) else "", closes(messages, index),
                if (lastOwn) StateShown.Worded else StateShown.Icon, if (held) ({ model.takeBack(message) }) else null,
            )

            MessageLine(message, around) {
                if (message.kind == LineKind.VOICE) model.play(message) else model.showPicture(message)
            }
        }
    }
}

/**
 * True for the last of the messages one sender wrote in a row: the time is
 * shown under that one only.
 * 同じ送り手が続けて書いたうちの、最後の 1 通なら真。時刻は、その 1 通の下にだけ出す。
 */
private fun closes(messages: List<MessageRow>, index: Int): Boolean {
    val next = messages.getOrNull(index + 1) ?: return true
    val current = messages[index]

    return current.outgoing != next.outgoing || !current.member.contentEquals(next.member)
}

/** What a line shows besides the message itself. 行が、メッセージ以外に出すもの。 */
private class MessageAround(
    val now: ULong, val activity: ActivityRow?, val sender: String, val closing: Boolean, val state: StateShown,
    val takeBack: (() -> Unit)?,
)

/**
 * What changed about a member of a group, between the messages (spec 15).
 * グループのメンバーについて変わったこと。メッセージの間に出す。
 */
@Composable
private fun NoticeLine(text: String) {
    Box(Modifier.fillMaxWidth().padding(vertical = Term.length(6)), contentAlignment = Alignment.Center) {
        Line(text, Term.Dim, Term.Tiny)
    }
}

private fun noticeWord(notice: GroupNotice) = when (notice) {
    GroupNotice.ADDED -> R_NOTICE_ADDED
    GroupNotice.REMOVED -> R_NOTICE_REMOVED
    GroupNotice.LEFT -> R_NOTICE_LEFT
    GroupNotice.CONFLICT -> R_NOTICE_CONFLICT
}

/** How a message tells how far it got. メッセージが、どこまで届いたかを示す方法。 */
private enum class StateShown {
    Icon,

    /**
     * With the word: on the last own message, so the icons need not be learnt first.
     * 言葉つき。自分の最後の 1 通に付け、アイコンを覚えていなくても分かるようにする。
     */
    Worded,
}

/**
 * Peer on the left with a green bar, own on the right with a grey bar (the mock's "左右" layout).
 * 相手は左に緑の線、自分は右に灰色の線（モックの「左右」の配置）。
 */
@Composable
private fun MessageLine(message: MessageRow, around: MessageAround, open: () -> Unit) {
    val mine = message.outgoing
    val bar = if (mine) Term.Dim else Term.Green
    val far = Term.length(60)

    Column(Modifier.fillMaxWidth(), horizontalAlignment = if (mine) Alignment.End else Alignment.Start) {
        if (around.sender.isNotEmpty()) {
            Line(around.sender, Term.Green, Term.Tiny, Modifier.padding(horizontal = Term.length(12)))
        }
        Box(
            Modifier.padding(start = if (mine) far else 0.dp, end = if (mine) 0.dp else far)
                .drawBehind {
                    val width = BAR_WIDTH.dp.toPx()
                    drawRect(bar, Offset(if (mine) size.width - width else 0f, 0f), Size(width, size.height))
                }
                .padding(vertical = Term.length(5), horizontal = Term.length(10)),
        ) { MessageBody(message, open) }
        // A message of one's own always tells how far it got. 自分のメッセージには、どこまで届いたかを必ず出す。
        if (around.closing || mine) {
            MessageMeta(message, around)
        } else {
            Gap(4)
        }
    }
}

private const val BAR_WIDTH = 2

@Composable
private fun MessageBody(message: MessageRow, open: () -> Unit) {
    val color = if (message.outgoing) Term.Text else Term.Bright
    when (message.kind) {
        LineKind.TEXT -> Line(message.text, color, Term.Name)
        LineKind.IMAGE -> {
            val words = "[$R_PICTURE ${message.mediaBytes / KIB} KB]"
            MediaRow(words, open) {
                Icon(IconName.Picture, color)
                Line(" " + t("1枚 {0}KB", message.mediaBytes / KIB), color, Term.Name.copy(textDecoration = TextDecoration.Underline))
            }
        }
        LineKind.VOICE -> {
            val length = countdown(message.seconds.toLong())
            MediaRow("[$R_VOICE $length ▶]", open) {
                Icon(IconName.Mic, color)
                Line(" $length ", color, Term.Name)
                Line("▶", Term.Green, Term.sized(12), Modifier.border(1.dp, Term.Green).padding(horizontal = Term.length(8), vertical = 1.dp))
            }
        }
    }
}

// Read as one name: the icon alone has no words. 1 つの名前として読ませる。アイコンだけでは言葉がない。
@Composable
private fun MediaRow(words: String, open: () -> Unit, content: @Composable RowScope.() -> Unit) {
    Row(
        Modifier.press("open", open).heightIn(min = Term.touch).clearAndSetSemantics { contentDescription = words },
        verticalAlignment = Alignment.CenterVertically,
        content = content,
    )
}

private const val KIB = 1024u

/** Time, how far the message got, and the time left until it is erased. 時刻、どこまで届いたか、消去までの残り時間。 */
@Composable
private fun MessageMeta(message: MessageRow, around: MessageAround) {
    val state = deliveryMark(message.delivery, around.activity)
    val left = eraseLeft(message, around.now)
    val gap = Modifier.width(Term.length(4))

    Row(
        Modifier.padding(horizontal = Term.length(12)).padding(bottom = Term.length(10)),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Line(CLOCK.format(Date(message.at.toLong() * 1000)), Term.Dim, Term.Tiny)
        if (state != null) {
            Spacer(gap)
            Icon(state.icon, state.color, size = 12, words = state.word)
            if (state.text.isNotEmpty()) {
                Line(" ${state.text}", Term.Dim, Term.Tiny)
            } else if (around.state == StateShown.Worded) {
                Line(" ${state.word}", state.color, Term.Tiny)
            }
        }
        if (message.targets > 0u) {
            Line(" ${message.reached}/${message.targets}", Term.Dim, Term.Tiny)
        }
        if (left.isNotEmpty()) {
            Spacer(gap)
            Icon(IconName.Flame, Term.Warn, size = 12)
            Line(" $left", Term.Warn, Term.Tiny)
        }
        around.takeBack?.let { takeBack ->
            Spacer(gap)
            Line(
                R_TAKE_BACK, Term.Warn, Term.Tiny,
                Modifier.press("take-back", takeBack).border(1.dp, Term.Warn).padding(horizontal = Term.length(6)),
            )
        }
    }
}

private val CLOCK = SimpleDateFormat("HH:mm", Locale.ROOT)

/**
 * The icon for how far an own message got, with a word where the icon alone
 * would not say why it waits.
 * 自分のメッセージがどこまで届いたかのアイコン。待っている理由がアイコンだけで分からない
 * ときは、言葉を添える。
 */
private class DeliveryMark(val icon: IconName, val color: Color, val text: String, val word: String)

private fun deliveryMark(delivery: Delivery, activity: ActivityRow?): DeliveryMark? = when (delivery) {
    Delivery.WAITING -> DeliveryMark(IconName.Clock, Term.Dim, waitingText(activity), t("未配達"))
    Delivery.SENT -> DeliveryMark(IconName.Send, Term.Dim, "", t("送出済"))
    Delivery.DELIVERED -> DeliveryMark(IconName.Check, Term.Green, "", t("到達"))
    Delivery.READ -> DeliveryMark(IconName.Eye, Term.Green, "", t("既読"))
    Delivery.UNREAD, Delivery.SEEN -> null
}

/** Why a message is still on this device. メッセージがまだ端末にある理由。 */
private fun waitingText(activity: ActivityRow?): String = when (activity?.outbound) {
    OutboundState.CONNECTING, OutboundState.DEPOSITING -> R_SENDING
    OutboundState.NEEDS_LINK -> R_WAITING_LINK
    OutboundState.HELD -> R_WAITING_DELAY
    OutboundState.DOWN -> R_WAITING_DOWN
    OutboundState.IDLE, null -> ""
}

/** Time left until the message is erased, shown once it has been read. 既読の後、消えるまでの残り時間。 */
private fun eraseLeft(message: MessageRow, now: ULong): String {
    val started = message.delivery == Delivery.READ || message.delivery == Delivery.SEEN
    if (!started || message.eraseAt <= now) {
        return ""
    }

    return countdown((message.eraseAt - now).toLong())
}

/** The trusted time, refreshed every second for the countdowns. 信頼できる時刻。残り時間の表示のため、毎秒更新する。 */
@Composable
private fun clock(model: Model): State<ULong> {
    val now = remember { mutableStateOf(model.now()) }
    LaunchedEffect(Unit) {
        while (true) {
            delay(1000)
            now.value = model.now()
        }
    }

    return now
}

// ---- mailbox and settings ----

@Composable
fun MailboxScreen(model: Model, scan: () -> Unit) {
    val keys = listOf(
        FnKey(t("復帰")) { model.go(Screen.Contacts) },
        FnKey(t("同期")) {
            model.syncNow()
            model.say(R_SYNC_STARTED)
        },
        FnKey(t("公開追加")) { model.go(Screen.PublicAdd) },
        FnKey(t("QR 読取"), Term.Green, action = scan),
    )

    Frame("mailbox", backdrop = Backdrop.Rounds, notice = model.notice, keys = keys) {
        Scroll {
            Cmd("mailbox")
            InboxLine(model.activity)
            Sec(t("登録済"))
            if (model.mailboxes.isEmpty()) {
                Log(Mark.Note, t("未登録"), Term.Dim)
            }
            model.mailboxes.forEachIndexed { index, mailbox ->
                Ln(mailbox.label, t("{0} · 解除", if (mailbox.isPublic) t("公開") else t("自分用"))) {
                    model.go(Screen.MailboxDrop(index, mailbox))
                }
                if (model.isClosing(mailbox)) {
                    Log(Mark.Warn, R_MAILBOX_CLOSING)
                }
                if (mailbox.isLost) {
                    Log(Mark.Warn, R_MAILBOX_LOST)
                }
            }
            Sec(t("追加"))
            Ln(t("自分用"), t("PC 側 QR 読取"), valueColor = Term.Dim)
            Ln(t("公開"), t("アドレス登録"), valueColor = Term.Dim)
            Ln(t("保管期間"), "7d", valueColor = Term.Dim)
        }
    }
}

fun routeText(route: Route): String = when (route) {
    Route.Direct -> t("直接")
    Route.Snowflake -> "Snowflake"
    Route.Obfs4 -> "obfs4"
}

fun voiceLabel(preset: uniffi.sc_ffi.VoicePreset?): String = VOICE_PRESETS.firstOrNull { it.first == preset }?.second ?: t("未選択")

/** The rows of the settings that open a line of choices. 選択肢の行を開く、設定の行。 */
private fun groundLabel(ground: TalkGround): String = if (ground == TalkGround.Shown) t("表示") else t("非表示")

private fun soundLabel(sound: KeySound): String = if (sound == KeySound.On) t("有効") else t("無効")

private fun lookLabel(look: Look): String = if (look == Look.Roomy) t("標準") else t("小")

private enum class Setting { Wipe, Delay, Receipts, Fallback, Kana, Look, TalkGround, KeySound }

/** One row of bracketed options; the chosen one is green. 角括弧の選択肢の 1 行。選んだものは緑。 */
@Composable
private fun <T> Picks(options: List<Pair<T, String>>, chosen: T, pick: (T) -> Unit) {
    Row {
        options.forEach { (value, label) ->
            Tap(" [$label] ", if (value == chosen) Term.Green else Term.Text) { pick(value) }
        }
    }
}

private val ON_OFF = listOf(true to "on", false to "off")

@Composable
fun SettingsScreen(model: Model, openPolicy: () -> Unit) {
    val wipe = remember { Confirm() }
    val policy = remember { Confirm() }
    var open by remember { mutableStateOf<Setting?>(null) }
    val toggle = { setting: Setting -> open = if (open == setting) null else setting }

    Frame("config", notice = model.notice, keys = listOf(FnKey(t("復帰")) { model.go(Screen.Contacts) })) {
        Scroll {
            Cmd("config")
            LinkSettings(model, open, toggle)
            Sec(R_MAILBOX_NAME)
            model.mailboxes.forEach { mailbox ->
                Ln(mailbox.label, if (mailbox.isPublic) t("公開") else t("自分用")) { model.go(Screen.Mailboxes) }
            }
            Ln(t("+ 追加"), labelColor = Term.Green, valueColor = Term.Dim) { model.go(Screen.Mailboxes) }
            Sec(t("消去"))
            Ln(t("未起動時全消去"), "${model.wipeDays}d") { toggle(Setting.Wipe) }
            if (open == Setting.Wipe) {
                Picks(WIPE_DAYS.map { it to "${it}d" }, model.wipeDays) {
                    model.changeWipeDays(it)
                    model.go(Screen.Settings)
                }
            }
            Sec(t("認証"))
            Ln(t("パスコード変更")) { model.go(Screen.Passcode) }
            Sec(t("音声"))
            Ln(R_VOICE_PRESET, voiceLabel(model.voicePreset), valueColor = Term.Green) {
                model.go(Screen.VoiceSetup(Screen.Settings))
            }
            Sec(t("表示"))
            Ln(t("文字サイズ"), lookLabel(Term.look)) { toggle(Setting.Look) }
            if (open == Setting.Look) {
                Picks(listOf(Look.Roomy, Look.Mock).map { it to lookLabel(it) }, Term.look) { model.changeLook(it) }
            }
            Ln(t("トーク背景"), groundLabel(Term.talkGround)) { toggle(Setting.TalkGround) }
            if (open == Setting.TalkGround) {
                Picks(TalkGround.entries.map { it to groundLabel(it) }, Term.talkGround) { model.changeTalkGround(it) }
            }
            Sec(t("入力"))
            Ln(t("操作音"), soundLabel(Sounds.setting)) { toggle(Setting.KeySound) }
            if (open == Setting.KeySound) {
                Picks(KeySound.entries.map { it to soundLabel(it) }, Sounds.setting) { model.changeKeySound(it) }
            }
            Ln(R_KANA_KEYS, kanaLabel(model.kanaKeys)) { toggle(Setting.Kana) }
            if (open == Setting.Kana) {
                Picks(listOf(KanaKeys.ROMAJI, KanaKeys.FLICK).map { it to kanaLabel(it) }, model.kanaKeys) {
                    model.changeKanaKeys(it)
                    model.go(Screen.Settings)
                }
            }
            Sec(t("情報"))
            Ln("version", "${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", valueColor = Term.Dim)
            // Android only: the app hands its own APK over (spec 20). Android だけ。アプリ自身の APK を渡す。
            Ln(R_SHARE_APP, valueColor = Term.Dim) { model.go(Screen.ShareApp) }
            // The browser does not go over Tor: the second press opens it.
            // ブラウザは Tor を通らない。2 回目の押下で開く。
            Ln(if (policy.armed) R_POLICY_OPEN else R_POLICY, valueColor = Term.Dim) {
                if (policy.pressed()) {
                    openPolicy()
                }
            }
            Ln(if (wipe.armed) t("全消去実行（復元不可）") else t("全データ消去"), labelColor = Term.Red, valueColor = Term.Red) {
                if (wipe.pressed()) model.wipeNow()
            }
        }
    }
}

private val WIPE_DAYS = listOf(1, 7, 14, 30)

private fun kanaLabel(keys: KanaKeys): String = if (keys == KanaKeys.ROMAJI) t("ローマ字") else t("フリック")

private fun onOff(on: Boolean): String = if (on) "on" else "off"

@Composable
private fun LinkSettings(model: Model, open: Setting?, toggle: (Setting) -> Unit) {
    val receipts = model.receipts == ReceiptMode.RETURNED

    Sec(t("通信"))
    Ln(R_MODE, if (model.mode == Mode.LOCAL) "LOCAL" else "INTERNET", valueColor = Term.Green) { model.go(Screen.ModeChoice) }
    Ln(R_RECEIPTS, onOff(receipts)) { toggle(Setting.Receipts) }
    if (open == Setting.Receipts) {
        Picks(ON_OFF, receipts) {
            model.changeReceipts(if (it) ReceiptMode.RETURNED else ReceiptMode.WITHHELD)
            model.go(Screen.Settings)
        }
        if (!receipts) {
            Log(Mark.Note, R_RECEIPTS_OFF_NOTE, Term.Dim)
        }
    }
    Ln(R_DELAY_TITLE, SEND_DELAYS.firstOrNull { it.first == model.sendDelay }?.second.orEmpty()) { toggle(Setting.Delay) }
    if (open == Setting.Delay) {
        Picks(SEND_DELAYS, model.sendDelay) {
            model.changeSendDelay(it)
            model.go(Screen.Settings)
        }
        Log(Mark.Note, if (model.sendDelay == 0) R_DELAY_NONE_NOTE else R_DELAY_NOTE, Term.Dim)
    }
    Ln("bridge", routeText(model.route), valueColor = Term.Green) { model.go(Screen.Reroute) }
    if (model.detoured) {
        Log(Mark.Note, R_DETOURED_NOTE, Term.Dim)
    }
    if (model.route == Route.Direct) {
        FallbackSetting(model, open == Setting.Fallback) { toggle(Setting.Fallback) }
    }
}

@Composable
private fun FallbackSetting(model: Model, open: Boolean, toggle: () -> Unit) {
    val fallback = model.fallback == Fallback.SNOWFLAKE

    Ln(R_FALLBACK, onOff(fallback), action = toggle)
    if (!open) {
        return
    }
    Picks(ON_OFF, fallback) {
        model.changeFallback(if (it) Fallback.SNOWFLAKE else Fallback.NEVER)
        model.go(Screen.Settings)
    }
    if (!fallback) {
        Log(Mark.Note, R_FALLBACK_OFF_NOTE, Term.Dim)
    }
}
