package app.sc.term

import android.graphics.Bitmap
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import com.google.zxing.BarcodeFormat
import com.journeyapps.barcodescanner.BarcodeView
import com.journeyapps.barcodescanner.DefaultDecoderFactory
import kotlinx.coroutines.delay
import uniffi.sc_ffi.ContactRow
import uniffi.sc_ffi.GroupRow
import uniffi.sc_ffi.InviteRow
import uniffi.sc_ffi.Mode
import uniffi.sc_ffi.OfferRow
import uniffi.sc_ffi.PictureRow
import uniffi.sc_ffi.VerifyLevel
import uniffi.sc_ffi.qrSquares
import java.nio.ByteBuffer

// How long each code of a set stays on screen. 組の QR 1 枚を表示しておく時間。
private const val QR_TURN_MS = 700L
// Light squares around a code, which readers need. QR のまわりの白いマス。読み取りに要る。
private const val QR_QUIET_SQUARES = 4
// The width of a code on show, in the mock's points. 表示する QR の幅。モックでの長さ。
private const val QR_SHOWN = 246

fun verifyText(level: VerifyLevel): String = when (level) {
    VerifyLevel.IN_PERSON -> R_VERIFY_IN_PERSON
    VerifyLevel.REMOTE -> R_VERIFY_REMOTE
    VerifyLevel.INTRODUCED -> R_VERIFY_INTRODUCED
}

private fun emoji(sas: ByteArray): String = sasText(sas.map { it.toInt() and 0xff })

// ---- ways to register ----

@Composable
fun AddScreen(model: Model) {
    val inPerson = listOf(
        MenuItem(t("対面 · 番号"), icon = IconName.Users, iconColor = Term.Green) { model.go(Screen.KxRole) },
        MenuItem(t("対面 · QR"), icon = IconName.Users, iconColor = Term.Green) { model.go(Screen.QrRole) },
    )
    val remote = listOf(
        MenuItem(t("遠隔 · 招待作成"), icon = IconName.Globe) { model.createInvite() },
        MenuItem(t("遠隔 · 招待読込"), icon = IconName.Globe) { model.go(Screen.InviteOpen) },
        MenuItem(t("作成済招待"), icon = IconName.Hourglass) { model.showInvites() },
    )
    // Invitations travel over Tor (spec 18.7). 招待は、Tor で運ぶ。
    val items = if (model.mode == Mode.INTERNET) inPerson + remote else inPerson

    Frame("add", notice = model.notice, keys = listOf(FnKey(t("復帰")) { model.go(Screen.Contacts) })) {
        Cmd("add")
        Gap(8)
        Menu(items)
    }
}

@Composable
fun QrRoleScreen(model: Model, withBluetooth: (() -> Unit) -> Unit, withCamera: (() -> Unit) -> Unit) {
    val items = listOf(
        MenuItem(t("QR 表示"), "+ BLE") { withBluetooth { model.showQrWithBluetooth() } },
        MenuItem(t("QR 読取")) { withBluetooth { withCamera { model.openScanner(ScanFor.Exchange) } } },
        MenuItem(t("QR 単独表示"), t("相互読取 3 回")) { model.showQrAlone() },
    )

    Frame("add", notice = model.notice, keys = listOf(FnKey(t("前頁")) { model.go(Screen.Add) })) {
        Cmd("kx --qr")
        Gap(8)
        Menu(items)
        Log(Mark.Note, t("Bluetooth 使用 · 位置情報不使用"), Term.Dim)
    }
}

/** Draws a QR code from the squares the core computed. 共通部品が計算したマスから、QR を描く。 */
@Composable
fun QrCode(text: String, modifier: Modifier = Modifier) {
    val squares = remember(text) { runCatching { qrSquares(text) }.getOrNull() } ?: return
    val side = squares.side.toInt()
    PlainTube()

    Canvas(modifier.aspectRatio(1f).background(Term.Bright).semantics { contentDescription = "qr" }) {
        val cell = size.minDimension / (side + 2 * QR_QUIET_SQUARES)
        for (index in squares.dark.indices) {
            if (squares.dark[index].toInt() == 0) {
                continue
            }
            val x = (index % side + QR_QUIET_SQUARES) * cell
            val y = (index / side + QR_QUIET_SQUARES) * cell
            drawRect(Color.Black, Offset(x, y), Size(cell, cell))
        }
    }
}

/** Shows the codes of a set in turn, for the peer's camera. 組の QR を、相手のカメラのために順に表示する。 */
@Composable
private fun ColumnScope.QrTurns(codes: List<String>) {
    var turn by remember(codes) { mutableStateOf(0) }
    LaunchedEffect(codes) {
        while (codes.size > 1) {
            delay(QR_TURN_MS)
            turn = (turn + 1) % codes.size
        }
    }
    if (codes.isEmpty()) {
        return
    }

    QrCode(codes[turn % codes.size], Modifier.widthIn(max = Term.length(QR_SHOWN)).align(Alignment.CenterHorizontally))
    if (codes.size > 1) {
        Line("${turn % codes.size + 1} / ${codes.size}", Term.Dim, Term.Small, Modifier.align(Alignment.CenterHorizontally))
    }
}

@Composable
fun QrShowScreen(model: Model, withCamera: (() -> Unit) -> Unit) {
    val cancel = FnKey(t("中止"), Term.Red) { model.cancelExchange() }
    val keys = when (model.qrNext) {
        QrNext.Bluetooth -> listOf(cancel)
        QrNext.ReadPeer -> listOf(cancel, FnKey(t("相手 QR 読取"), Term.Green) { withCamera { model.openScanner(ScanFor.Exchange) } })
        QrNext.Compare -> listOf(cancel, FnKey(t("続行"), Term.Green) { model.go(Screen.KxVerify) })
    }
    val alone = model.qrNext != QrNext.Bluetooth

    Frame("", BarItem.Words(t("鍵交換 QR"), Term.Bright), right = BarItem.Words(t("手順 1/2 表示"), Term.Dim), notice = model.notice, keys = keys) {
        Cmd(if (alone) "kx --qr" else "kx --qr --ble")
        Gap(10)
        QrTurns(model.qrCodes)
        Gap(10)
        if (model.qrNext == QrNext.Compare) {
            Log(Mark.Ok, R_QR_NEXT_NOTE)
        } else {
            Working(t("相手読取待機"))
            Log(Mark.Note, if (alone) t("複数枚自動切替") else t("以降 Bluetooth 自動進行"), Term.Dim)
        }
    }
}

@Composable
fun ScanScreen(model: Model) {
    val keys = listOf(FnKey(t("中止"), Term.Red) { model.cancelExchange() })

    Frame("", BarItem.Words("QR", Term.Bright), right = BarItem.Words(t("読取"), Term.Dim), notice = model.notice, keys = keys) {
        Cmd("scan")
        Gap(10)
        Box(Modifier.widthIn(max = Term.length(SCAN_SHOWN)).aspectRatio(1f).align(Alignment.CenterHorizontally)) {
            AndroidView(
                factory = { context ->
                    BarcodeView(context).apply {
                        decoderFactory = DefaultDecoderFactory(listOf(BarcodeFormat.QR_CODE))
                        decodeContinuous { result -> result.text?.let(model::scanned) }
                        resume()
                    }
                },
                modifier = Modifier.fillMaxSize(),
                onRelease = { it.pause() },
            )
            ScanMarks(Modifier.fillMaxSize())
        }
        Gap(10)
        if (model.scanProgress.isEmpty()) Working(t("QR 探索中")) else Log(Mark.Ok, model.scanProgress)
    }
}

private const val SCAN_SHOWN = 300

/** The corners and the line across the camera picture, as in the mock. カメラの映像の上の、四隅と横線。モックと同じ。 */
@Composable
private fun ScanMarks(modifier: Modifier) {
    Canvas(modifier) {
        val inset = SCAN_INSET.dp.toPx()
        val arm = SCAN_ARM.dp.toPx()
        val stroke = 2.dp.toPx()
        val (far, low) = size.width - inset to size.height - inset
        val corners = listOf(
            Triple(Offset(inset, inset), arm, arm), Triple(Offset(far, inset), -arm, arm),
            Triple(Offset(far, low), -arm, -arm), Triple(Offset(inset, low), arm, -arm),
        )
        for ((corner, x, y) in corners) {
            drawLine(Term.Green, corner, Offset(corner.x + x, corner.y), stroke)
            drawLine(Term.Green, corner, Offset(corner.x, corner.y + y), stroke)
        }
        drawLine(Term.Green.copy(alpha = 0.6f), Offset(inset, size.height / 2), Offset(far, size.height / 2))
    }
}

private const val SCAN_INSET = 20
private const val SCAN_ARM = 40

// ---- invitations ----

private fun inviteLeft(invite: InviteRow, now: ULong): String {
    val hours = if (invite.expires > now) (invite.expires - now).toLong() / 3600 else 0L

    return "${hours}h"
}

@Composable
fun InvitesScreen(model: Model) {
    val items = model.invites.map { invite ->
        MenuItem(t("合言葉 {0}", grouped(invite.digits)), inviteLeft(invite, model.now()), IconName.Hourglass, Term.Warn) {
            model.go(Screen.InviteShow(invite))
        }
    }

    Frame("invite", notice = model.notice, keys = listOf(FnKey(t("前頁")) { model.go(Screen.Add) })) {
        Scroll {
            Cmd("invite list")
            if (items.isEmpty()) {
                Log(Mark.Note, t("未使用招待ー0 件"), Term.Dim)
            }
            Menu(items)
        }
    }
}

@Composable
fun InviteShowScreen(model: Model, invite: InviteRow, share: (String) -> Unit) {
    val drop = remember { Confirm() }
    val keys = listOf(
        FnKey(t("前頁")) { model.go(Screen.Add) },
        FnKey(if (drop.armed) t("破棄実行") else t("破棄"), Term.Red) { if (drop.pressed()) model.dropInvite(invite) },
        FnKey(t("送付")) { share(invite.text) },
        FnKey(t("待受"), Term.Green) { model.waitForInvited(invite) },
    )

    Frame("invite", notice = model.notice, keys = keys) {
        Scroll {
            Cmd("invite new")
            Log(Mark.Ok, t("招待作成"))
            Gap(10)
            Boxed {
                Line(t("合言葉 · 要別経路伝達"), Term.Dim, Term.Small)
                Line(grouped(invite.digits), Term.Bright, Term.sized(38).copy(letterSpacing = (6 * Term.scale).sp))
            }
            Row(Modifier.fillMaxWidth().padding(top = Term.length(6))) {
                Line(t("試行 1 回"), Term.Dim, Term.Small)
                Spacer(Modifier.weight(1f))
                Line(t("期限 "), Term.Dim, Term.Small)
                Line(inviteLeft(invite, model.now()), Term.Warn, Term.Small)
            }
            Sec(t("招待送付"))
            Ln(t("共有"), invite.text.take(INVITE_SHOWN) + "…", valueColor = Term.Dim) { share(invite.text) }
            Ln("QR", valueColor = Term.Dim)
            Gap(8)
            QrCode(invite.text, Modifier.widthIn(max = Term.length(QR_SHOWN)).align(Alignment.CenterHorizontally))
            Log(Mark.Note, t("双方実行: 「待受」「招待読込」"), Term.Dim)
        }
    }
}

private const val INVITE_SHOWN = 12

@Composable
fun InviteOpenScreen(model: Model, withCamera: (() -> Unit) -> Unit) {
    val keys = listOf(
        FnKey(t("前頁")) { model.go(Screen.Add) },
        FnKey(t("QR 読取")) { withCamera { model.openScanner(ScanFor.Invite) } },
        FnKey(t("続行"), Term.Green) {
            if (model.inviteDraft.isNotBlank()) model.go(Screen.InviteDigits) else model.say(R_NOTHING_TYPED)
        },
    )

    Frame("invite", notice = model.notice, keys = keys) {
        Cmd("invite open")
        Line(t("受領招待"), Term.Bright)
        Entry(model.inviteDraft, "sc1:...", pasting = Pasting.Allowed, onChange = model::editInvite)
        Log(Mark.Note, t("本欄: 外部アプリ貼付可"), Term.Dim)
    }
}

@Composable
fun InviteDigitsScreen(model: Model) {
    val stop = FnKey(t("中止"), Term.Red) { model.cancelExchange() }

    Frame("invite", notice = model.notice, keys = emptyList()) {
        Cmd("invite open")
        Log(Mark.Ok, t("招待読込"))
        Log(Mark.Note, t("試行 1 回"), Term.Dim)
        Gap(24)
        Cmd("join")
        Keypad(KeyOrder.FIXED, KeyEcho.Masked(t("合言葉")), stop) { model.answerInvite(it) }
    }
}

@Composable
fun EnrolWaitScreen(model: Model) {
    Frame("invite", keys = listOf(FnKey(t("中止"), Term.Red) { model.cancelExchange() })) {
        Cmd("invite wait")
        Working(model.enrolText.replace("invite: ", "").replace(" ...", ""))
        Log(Mark.Note, t("要相手側同時間帯画面表示"), Term.Dim)
    }
}

// ---- one contact ----

@Composable
fun ContactScreen(model: Model, id: Long) {
    val contact = model.contact(id) ?: return
    var name by remember(id) { mutableStateOf(contact.label) }
    val delete = remember { Confirm() }
    val (icon, _) = verifyIcon(contact.verify)
    val comparable = contact.sasReady && contact.verify != VerifyLevel.IN_PERSON
    val compare = if (comparable) listOf(FnKey(t("照合"), Term.Green) { model.go(Screen.Compare(id)) }) else emptyList()
    val keys = listOf(
        FnKey(t("前頁")) { model.openChat(contact) },
        FnKey(t("改名")) { model.rename(id, name) },
        FnKey(t("紹介")) { model.go(Screen.Introduce(id)) },
    ) + compare

    Frame("contact", notice = model.notice, keys = keys) {
        Scroll {
            Cmd("contact ${contact.fingerprint}")
            Entry(name, t("名前"), prompt = t("呼称:")) { name = it }
            Ln(t("識別子"), contact.fingerprint, valueColor = Term.Dim)
            Ln(
                t("確認"), verifyText(contact.verify),
                valueColor = if (contact.verify == VerifyLevel.IN_PERSON) Term.Green else Term.Warn, icon = icon,
            )
            Ln(t("絵記号"), if (contact.sasReady) emoji(contact.sas) else t("準備中"), valueColor = Term.Dim)
            Sec(t("操作"))
            if (comparable) {
                Ln(t("照合"), labelColor = Term.Green, valueColor = Term.Dim) { model.go(Screen.Compare(id)) }
            }
            Ln(t("紹介"), valueColor = Term.Dim) { model.go(Screen.Introduce(id)) }
            Ln(if (delete.armed) t("削除実行") else t("削除"), labelColor = Term.Red, valueColor = Term.Red) {
                if (delete.pressed()) model.deleteContact(id)
            }
        }
    }
}

@Composable
fun CompareScreen(model: Model, id: Long) {
    val contact = model.contact(id) ?: return
    val differ = remember { Confirm() }
    val keys = listOf(
        FnKey(t("前頁")) { model.go(Screen.Contact(id)) },
        FnKey(if (differ.armed) t("削除実行") else t("不一致"), Term.Red) { if (differ.pressed()) model.deleteContact(id) },
        FnKey(t("一致"), Term.Green) { model.emojiCompared(id) },
    )

    Frame(
        "", BarItem.Words(t("照合"), Term.Bright), right = BarItem.Words("${contact.label} ${contact.fingerprint}", Term.Dim),
        notice = if (differ.armed) R_COMPARE_DIFFER else model.notice, keys = keys,
    ) {
        Cmd(t("verify {0} --対面", contact.fingerprint))
        Gap(8)
        Line(t("相手画面照合（順序同一）"), Term.Bright)
        Gap(8)
        SasGrid(contact.sas.map { it.toInt() and 0xff })
        Gap(4)
        Log(Mark.Warn, t("不一致 → 本連絡先削除"))
        Log(Mark.Note, t("通話経由照合不可"), Term.Dim)
    }
}

/**
 * A list of contacts to tick, as the mock: `[x] name` and the way each was verified.
 * 選択用の連絡先の一覧。モックと同じ。`[x] 名前` と、確認の段階。
 */
@Composable
private fun ColumnScope.ContactPicks(contacts: List<ContactRow>, chosen: List<Long>, toggle: (Long) -> Unit) {
    Rule(Term.Faint)
    LazyColumn(Modifier.weight(1f)) {
        items(contacts, key = { it.id }) { contact ->
            val picked = contact.id in chosen
            val (icon, color) = verifyIcon(contact.verify)

            Row(
                Modifier.fillMaxWidth().clickable {
                    Sounds.tap(PressSound.Key)
                    toggle(contact.id)
                }.heightIn(min = Term.touch)
                    .padding(vertical = Term.length(11)),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Line(if (picked) "[x]" else "[ ]", if (picked) Term.Green else Term.Dim, modifier = Modifier.width(Term.length(40)))
                Line(contact.label, if (picked) Term.Bright else Term.Text, Term.Item)
                Spacer(Modifier.weight(1f))
                Icon(icon, color, words = verifyText(contact.verify))
            }
            Rule(Term.Faint)
        }
    }
}

/** `label    n / of`, above a list to tick. 選択用の一覧の上に出す、`名前  n / 全体`。 */
@Composable
private fun Count(label: String, chosen: Int, of: String) {
    Row(Modifier.fillMaxWidth().padding(vertical = Term.length(4))) {
        Line(label, Term.Dim)
        Spacer(Modifier.weight(1f))
        Line("$chosen", Term.Green)
        Line(" $of", Term.Dim)
    }
}

@Composable
fun IntroduceScreen(model: Model, id: Long) {
    var note by remember { mutableStateOf("") }
    var other by remember { mutableStateOf<Long?>(null) }
    val keys = listOf(
        FnKey(t("中止"), Term.Red) { model.go(Screen.Contact(id)) },
        FnKey(t("送信"), Term.Green) { other?.let { model.introduce(id, it, note) } ?: model.say(R_NONE_CHOSEN) },
    )
    val first = model.contact(id)?.label.orEmpty()
    val second = other?.let { model.contact(it) }

    Frame("intro", notice = model.notice, keys = keys) {
        Cmd("intro $first --to")
        Line(t("一言（任意）"), Term.Dim)
        Entry(note, t("双方表示")) { note = it }
        Gap(8)
        if (second != null) {
            Log(Mark.Note, "$first ⇄ ${second.label}")
        }
        ContactPicks(model.contacts.filter { it.id != id }, listOfNotNull(other)) { other = it }
    }
}

@Composable
fun OffersScreen(model: Model) {
    val items = model.offers.map { offer ->
        MenuItem(t("{0} 発", model.contact(offer.from)?.label ?: R_DEFAULT_NAME), offer.note, IconName.Forward) {
            model.go(Screen.OfferName(offer))
        }
    }

    Frame("intro", notice = model.notice, keys = listOf(FnKey(t("復帰")) { model.go(Screen.Contacts) })) {
        Scroll {
            Cmd(t("intro --受信"))
            Gap(8)
            Menu(items)
        }
    }
}

@Composable
fun OfferNameScreen(model: Model, offer: OfferRow) {
    var name by remember { mutableStateOf("") }
    val keys = listOf(
        FnKey(t("保留")) { model.go(Screen.Offers) },
        FnKey(t("拒否"), Term.Red) { model.declineOffer(offer) },
        FnKey(t("承諾"), Term.Green) { model.acceptOffer(offer, name) },
    )
    val from = model.contact(offer.from)

    Frame("intro", notice = model.notice, keys = keys) {
        Cmd(t("intro --受信"))
        Gap(8)
        Boxed {
            Line(t("紹介者"), Term.Dim, Term.Small)
            Row(verticalAlignment = Alignment.CenterVertically) {
                Line(from?.label ?: R_DEFAULT_NAME, Term.Bright, Term.sized(HEAD_SIZE))
                Line(" ${from?.fingerprint.orEmpty()} ", Term.Dim)
                if (from != null) {
                    val (icon, color) = verifyIcon(from.verify)
                    Icon(icon, color, words = verifyText(from.verify))
                }
            }
            if (offer.note.isNotEmpty()) {
                Gap(10)
                Line(t("一言"), Term.Dim, Term.Small)
                Line(t("「{0}」", offer.note), Term.Bright)
            }
        }
        Gap(10)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Line("[ -- ] ", Term.Dim)
            Line(t("確認 "), Term.Text)
            Icon(IconName.Forward)
            Line(t(" 紹介 · 対面照合前未照合"), Term.Dim)
        }
        Gap(14)
        Line(t("呼称"), Term.Dim)
        Entry(name, t("名前")) { name = it }
    }
}

// The size of the name a box is about. 枠の主題の名前の大きさ。
private const val HEAD_SIZE = 18

// ---- groups and sending to many ----

private fun toggled(list: List<Long>, id: Long): List<Long> = if (id in list) list - id else list + id

// The most members a group holds (spec 15). グループの人数の上限。
private const val GROUP_MAX = 12

@Composable
fun GroupNewScreen(model: Model) {
    var name by remember { mutableStateOf("") }
    var chosen by remember { mutableStateOf(listOf<Long>()) }
    val keys = listOf(
        FnKey(t("中止"), Term.Red) { model.go(Screen.Contacts) },
        FnKey(t("作成"), Term.Green) { if (chosen.isNotEmpty()) model.createGroup(name, chosen) else model.say(R_NONE_CHOSEN) },
    )

    Frame("group", notice = model.notice, keys = keys) {
        Cmd("group new")
        Entry(name, t("グループ名"), prompt = t("名前:")) { name = it }
        Gap(8)
        Count(t("メンバー"), chosen.size, "+ $R_ME / $GROUP_MAX")
        ContactPicks(model.contacts, chosen) { chosen = toggled(chosen, it) }
        Log(Mark.Note, t("未登録者間: 自動紹介"), Term.Dim)
    }
}

@Composable
fun GroupInviteScreen(model: Model, group: GroupRow) {
    val keys = listOf(
        FnKey(t("復帰")) { model.go(Screen.Contacts) },
        FnKey(t("拒否"), Term.Red) { model.leaveGroup(group.chat) },
        FnKey(t("参加"), Term.Green) { model.acceptGroup(group) },
    )

    Frame("group", notice = model.notice, keys = keys) {
        Cmd("group join")
        Gap(8)
        Boxed {
            Line(R_GROUP_NAME, Term.Dim, Term.Small)
            Line(group.name, Term.Bright, Term.sized(HEAD_SIZE))
            Line(t("{0}人", group.others.toInt() + 1), Term.Dim)
        }
        Gap(10)
        Log(Mark.Warn, t("他メンバー: 連絡先追加（未照合）"))
        Log(Mark.Note, t("送信内容: 全メンバー到達"), Term.Dim)
    }
}

@Composable
fun GroupInfoScreen(model: Model, info: Screen.GroupInfo) {
    val mine = model.groups.firstOrNull { it.chat == info.chat }?.mine == true
    val leaving = remember { Confirm() }
    val removing = remember { mutableStateMapOf<Long, Confirm>() }
    val leave = FnKey(if (leaving.armed) t("退出実行") else t("退出"), Term.Red) {
        if (leaving.pressed()) model.leaveGroup(info.chat)
    }
    val back = FnKey(t("前頁")) { model.openGroup(info.chat, info.name) }
    val add = FnKey(t("追加"), Term.Green) { model.go(Screen.GroupAdd(info.chat, info.name)) }

    Frame("group", notice = model.notice, keys = if (mine) listOf(back, leave, add) else listOf(back, leave)) {
        Scroll {
            Cmd("group ${info.name}")
            Count(t("メンバー"), model.members.size, "/ $GROUP_MAX")
            Rule(Term.Faint)
            model.members.forEach { member ->
                val contact = member.contact
                val linked = member.me || contact != null
                if (!mine || contact == null) {
                    // A member who is no contact has no name here: the dim label says so.
                    // 連絡先でないメンバーには名前がない。薄い文字の表示がそれを示す。
                    Ln(model.memberName(member.id), labelColor = if (linked) Term.Bright else Term.Dim)
                    return@forEach
                }

                val armed = removing[contact]?.armed == true
                Ln(
                    model.memberName(member.id), if (armed) t("除外実行") else t("除外"),
                    labelColor = Term.Bright, valueColor = if (armed) Term.Red else Term.Dim,
                ) {
                    if (removing.getOrPut(contact) { Confirm() }.pressed()) model.removeMember(info.chat, info.name, contact)
                }
            }
            Log(Mark.Note, t("未接続: 紹介成立待機。成立前ー送信不可"), Term.Dim)
        }
    }
}

@Composable
fun GroupAddScreen(model: Model, target: Screen.GroupAdd) {
    val inGroup = model.members.mapNotNull { it.contact }
    val keys = listOf(FnKey(t("前頁")) { model.showGroupInfo(target.chat, target.name) })

    Frame("group", notice = model.notice, keys = keys) {
        Cmd("group add")
        Line(t("追加対象連絡先"), Term.Bright)
        ContactPicks(model.contacts.filter { it.id !in inGroup }, emptyList()) { id ->
            model.addMember(target.chat, target.name, id)
        }
    }
}

@Composable
fun BroadcastScreen(model: Model) {
    var text by remember { mutableStateOf("") }
    var chosen by remember { mutableStateOf(listOf<Long>()) }
    val keys = listOf(
        FnKey(t("中止"), Term.Red) { model.go(Screen.Contacts) },
        FnKey(t("全選択")) { chosen = model.contacts.map { it.id } },
        FnKey(t("送信"), Term.Green) {
            when {
                chosen.isEmpty() -> model.say(R_NONE_CHOSEN)
                text.isBlank() -> model.say(R_NOTHING_TYPED)
                else -> model.broadcast(chosen, text)
            }
        },
    )

    Frame("send", notice = model.notice, keys = keys) {
        Cmd(t("send --一斉"))
        Entry(text, t("メッセージ")) { text = it }
        Log(Mark.Note, t("{0} 通ー個別送信", chosen.size), Term.Dim)
        Count(t("宛先"), chosen.size, "/ ${model.contacts.size}")
        ContactPicks(model.contacts, chosen) { chosen = toggled(chosen, it) }
    }
}

// ---- pictures ----

private fun bitmapOf(picture: PictureRow): Bitmap {
    val bitmap = Bitmap.createBitmap(picture.width.toInt(), picture.height.toInt(), Bitmap.Config.ARGB_8888)
    bitmap.copyPixelsFromBuffer(ByteBuffer.wrap(picture.rgba))

    return bitmap
}

@Composable
fun PictureScreen(model: Model, back: Screen) {
    val picture = model.picture
    val bitmap = remember(picture) { picture?.let { runCatching { bitmapOf(it) }.getOrNull() } }
    val close = { model.closePicture(back) }

    Frame(
        "", BarItem.Key(t("終了"), Term.Dim, close), BarItem.Words(R_PICTURE, Term.Bright), BarItem.None,
        keys = listOf(FnKey(t("終了"), action = close)),
    ) {
        if (bitmap == null) {
            Log(Mark.Warn, R_PICTURE_FAILED, Term.Warn)
        } else {
            Image(bitmap.asImageBitmap(), R_PICTURE, Modifier.fillMaxSize(), contentScale = ContentScale.Fit)
        }
    }
}

// ---- passcode ----

/** The steps of a passcode change. パスコードの変更の手順。 */
private enum class PasscodeStep(val title: String, val hint: String, val prompt: String) {
    Current(t("現行パスコード"), t("数字 6-32 桁"), "passcode"),
    New(t("新パスコード"), t("空欄確定: 現状維持"), "passcode"),
    Again(t("新パスコード（再入力）"), t("数字 6-32 桁"), "passcode"),
    Panic(t("パニック削除 PIN"), t("空欄確定: 現状維持"), "pin"),
}

@Composable
fun PasscodeScreen(model: Model) {
    var step by remember { mutableStateOf(PasscodeStep.Current) }
    var current by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var mismatch by remember { mutableStateOf(false) }
    val leave = FnKey(t("前頁")) { model.go(Screen.Settings) }

    Frame("config", notice = if (mismatch) R_PASSCODE_MISMATCH else model.notice, keys = emptyList()) {
        Cmd("passcode")
        Gap(18)
        Line(step.title, Term.Bright)
        // Shown the same whether one is set or not (spec 12.1, item 18).
        // 設定済みかどうかにかかわらず、同じ表示にする。
        Log(Mark.Note, step.hint, Term.Dim)
        PasscodeWait(model)
        // A new pad for each step: the keys move again. 手順ごとに新しいキー。並びも変わる。
        key(step) {
            Keypad(KeyOrder.SHUFFLED, KeyEcho.Masked(step.prompt), leave) { typed ->
                mismatch = false
                when (step) {
                    PasscodeStep.Current -> {
                        current = typed
                        step = PasscodeStep.New
                    }
                    PasscodeStep.New -> {
                        new = typed
                        step = if (typed.isEmpty()) PasscodeStep.Panic else PasscodeStep.Again
                    }
                    PasscodeStep.Again -> {
                        mismatch = typed != new
                        step = if (mismatch) PasscodeStep.New else PasscodeStep.Panic
                    }
                    PasscodeStep.Panic -> model.changePasscode(current, new, typed)
                }
            }
        }
    }
}

// ---- before the OS asks ----

/**
 * Why the app wants a device function. The only way on is "continue": the OS
 * asks next.
 * 端末の機能を使う理由。先へ進む道は「続行」だけで、次に OS が尋ねる。
 */
@Composable
fun ReasonScreen(model: Model, purpose: Purpose, back: Screen) {
    val words = reasonWords(purpose)
    val next = FnKey(t("続行"), Term.Green) { model.reasonRead(back) }

    Frame("", center = BarItem.Words(words.title, Term.Bright), right = BarItem.Words("", Term.Dim), notice = model.notice, keys = listOf(next)) {
        Cmd(words.command)
        Log(Mark.Note, words.use, Term.Text)
        Log(Mark.Note, words.kept, Term.Dim)
        Log(Mark.Note, R_REASON_NEXT, Term.Dim)
    }
}

private class ReasonWords(val title: String, val command: String, val use: String, val kept: String)

private fun reasonWords(purpose: Purpose): ReasonWords = when (purpose) {
    Purpose.CAMERA -> ReasonWords(t("カメラ"), "camera", R_CAMERA_USE, R_CAMERA_KEPT)
    Purpose.MICROPHONE -> ReasonWords(t("マイク"), "mic", R_MIC_USE, R_MIC_KEPT)
}

// ---- voice ----

@Composable
fun VoiceSetupScreen(model: Model, back: Screen) {
    val cancel = { model.go(back) }
    val items = VOICE_PRESETS.map { (preset, label) ->
        MenuItem(label, if (preset == model.voicePreset) t("現在") else "") { model.chooseVoice(preset, back) }
    }

    Frame(
        "", BarItem.Key(t("取消"), Term.Dim, cancel), BarItem.Words(R_VOICE_PRESET, Term.Bright),
        BarItem.Words(if (model.voicePreset == null) t("初回") else "", Term.Dim), notice = model.notice,
        keys = listOf(FnKey(t("取消"), Term.Red, action = cancel)),
    ) {
        Cmd("voice --init")
        Gap(6)
        Line(t("送信音声選択"), Term.Bright)
        Gap(8)
        Menu(items)
    }
}

@Composable
fun RecordScreen(model: Model, back: Screen) {
    val keys = listOf(
        FnKey(t("送信"), Term.Green) { model.sendRecording(back) },
        FnKey(t("取消"), Term.Red) { model.cancelRecording(back) },
    )
    LaunchedEffect(Unit) {
        while (true) {
            delay(RECORD_POLL_MS)
            model.pollRecording()
        }
    }
    val seconds = model.recordSeconds.toInt()
    val limit = remember { model.voiceLimit() }
    val level = (model.recordLevel * METER_CELLS).toInt()
    val small = Term.sized(12)

    Frame(
        "", BarItem.Words("● REC", Term.Red), right = BarItem.Words("voice", Term.Dim), backdrop = Backdrop.Scope,
        notice = if (model.recordFull) R_VOICE_FULL else model.notice, keys = keys,
    ) {
        // The chat behind, dimmed, as in the mock; it takes no touches.
        // 後ろのトークを、薄く出す。モックと同じ。押しても反応しない。
        Box(Modifier.weight(1f)) {
            MessageList(model, model.now(), null, TalkKind.Direct, Modifier.alpha(DIMMED))
            Box(Modifier.fillMaxSize().pointerInput(Unit) {})
        }
        Box(Modifier.bleed()) { Rule(Term.Red) }
        Row(Modifier.fillMaxWidth().padding(top = Term.length(14)), verticalAlignment = Alignment.CenterVertically) {
            Line(if (model.recordFull) "■ STOP" else "● REC", Term.Red, Term.Item)
            Spacer(Modifier.weight(1f))
            Line(countdown(seconds.toLong()), Term.Bright, Term.Big)
            Line(" / ${countdown(limit.toLong())}", Term.Dim, Term.Name)
        }
        Meter(level, METER_CELLS)
        Meter(seconds * METER_CELLS / limit.coerceAtLeast(1), METER_CELLS, color = Term.Red)
        Row(
            Modifier.fillMaxWidth().padding(vertical = Term.length(10)).border(1.dp, Term.Line)
                .padding(vertical = Term.length(8), horizontal = Term.length(10)),
        ) {
            Line("voice=", Term.Dim, small)
            Line(voiceLabel(model.voicePreset), Term.Green, small)
        }
    }
}

private const val RECORD_POLL_MS = 200L
private const val METER_CELLS = 24
private const val DIMMED = 0.35f

// ---- help ----

/** One line of the legend: the mark, then what it means. 凡例の 1 行。印と、その意味。 */
@Composable
private fun Legend(meaning: String, mark: @Composable RowScope.() -> Unit) {
    Row(Modifier.padding(start = Term.length(16)).padding(vertical = 2.dp), verticalAlignment = Alignment.CenterVertically) {
        Row(Modifier.width(Term.length(104)), verticalAlignment = Alignment.CenterVertically, content = mark)
        Line(meaning, Term.Text)
    }
}

@Composable
private fun Heading(text: String) {
    Line(text, Term.Bright, modifier = Modifier.padding(top = Term.length(10)))
}

/** The first page of the help: what the icons mean, as in the mock. ヘルプの 1 ページ目。アイコンの意味。モックと同じ。 */
@Composable
private fun HelpLegend() {
    Heading(t("確認段階"))
    Legend(t("対面記号照合済")) { Icon(IconName.Users, Term.Green) }
    Legend(t("遠隔。招待 + 合言葉登録")) { Icon(IconName.Globe) }
    Legend(t("紹介登録")) { Icon(IconName.Forward) }
    Heading(t("状態"))
    Legend(t("未読数")) {
        Icon(IconName.Message, Term.Green)
        Spacer(Modifier.width(Term.length(3)))
        UnreadBadge("2")
    }
    Legend(t("画像")) { Icon(IconName.Picture) }
    Legend(t("保管役")) { Icon(IconName.Mailbox) }
    Legend(t("未配達・待機")) { Icon(IconName.Clock) }
    Legend(t("送出済。到達不明")) { Icon(IconName.Send) }
    Legend(t("到達")) { Icon(IconName.Check, Term.Green) }
    Legend(t("既読")) { Icon(IconName.Eye, Term.Green) }
    Legend(t("音声。▶ 再生")) {
        Icon(IconName.Mic)
        Line(" ▶", Term.Green)
    }
    Heading(t("時間"))
    Legend(t("消去残時間")) {
        Icon(IconName.Flame, Term.Warn)
        Line(" 24:00", Term.Warn)
    }
    Legend(t("期限残時間")) {
        Icon(IconName.Hourglass, Term.Warn)
        Line(" 47h", Term.Warn)
    }
    Legend(t("未起動時全消去残日数")) {
        Icon(IconName.Skull, Term.Warn)
        Line(" 7d", Term.Warn)
    }
    Heading(t("回線"))
    Legend(t("接続済")) { LinkMark(LinkState.Up, style = Term.Body) }
    Legend(t("未接続")) { LinkMark(LinkState.Off, style = Term.Body) }
    Legend(t("接続中 · 失敗")) {
        LinkMark(LinkState.Connecting, "")
        Spacer(Modifier.width(Term.length(3)))
        LinkMark(LinkState.Down, "")
    }
    Legend(t("ローカル。近傍台数")) {
        Icon(IconName.Radio, Term.Warn)
        Line(" LOCAL · 7", Term.Warn)
    }
    Heading(t("識別子"))
    Legend(t("連絡先識別用。照合不可（照合: 絵記号）")) { Line("a3f9:07c2", Term.Green) }
}

@Composable
fun HelpScreen(model: Model, page: Int) {
    // Page 0 is the legend; the text pages follow. 0 ページ目は凡例。その後に文章のページ。
    val last = HELP_PAGES.size
    // The last page names the licences; the texts are one key away.
    // 最後のページがライセンスを挙げる。全文は、そこからキー 1 つ。
    val texts = if (page == last) listOf(FnKey(t("全文")) { model.go(Screen.Licenses(null)) }) else emptyList()
    val keys = listOf(
        FnKey(t("復帰")) { model.go(Screen.Contacts) },
        FnKey(t("前頁"), if (page > 0) Term.Text else Term.Line) { if (page > 0) model.go(Screen.Help(page - 1)) },
        FnKey(t("次頁"), if (page < last) Term.Text else Term.Line) { if (page < last) model.go(Screen.Help(page + 1)) },
    ) + texts

    Frame("help(${page + 1})", keys = keys) {
        // Each page starts at its top. どのページも、先頭から表示する。
        key(page) {
            Scroll {
                Cmd("help")
                if (page == 0) HelpLegend() else HelpText(HELP_PAGES[page - 1])
                Line(
                    if (page < last) t("({0}/{1}) ↓ 次頁", page + 1, last + 1) else "(END)", Term.Dim,
                    modifier = Modifier.padding(top = Term.length(10)),
                )
            }
        }
    }
}

@Composable
private fun HelpText(blocks: List<HelpBlock>) {
    blocks.forEach { block ->
        Heading(block.heading)
        // The gap keeps entries as far apart as the wrapped lines of one entry.
        // 項目同士の間隔を、1 項目の中で折り返した行の間隔に揃える。
        block.lines.forEach { Line(it, modifier = Modifier.padding(start = Term.length(16), bottom = HELP_ENTRY_GAP)) }
    }
}

private val HELP_ENTRY_GAP = 4.dp

/** The app's own APK and the fingerprint of its signature, for handing it over (spec 20). 渡すための、アプリ自身の APK と署名の指紋。 */
@Composable
fun ShareAppScreen(model: Model, fingerprint: String, size: Long, share: () -> Unit) {
    val keys = listOf(FnKey(t("前頁")) { model.go(Screen.Settings) }, FnKey(t("共有"), Term.Green, action = share))

    Frame("share", notice = model.notice, keys = keys) {
        Scroll {
            Cmd("share app")
            Gap(8)
            Boxed {
                Line("SINSYO", Term.Dim, Term.Small)
                Line("${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", Term.Bright, Term.sized(HEAD_SIZE))
                Line("${size / BYTES_PER_MB} MB", Term.Dim)
            }
            Sec(t("署名指紋 SHA-256"))
            fingerprint.chunked(FINGERPRINT_ROW).forEach { Line(it.chunked(4).joinToString(" "), Term.Green) }
            Gap(10)
            Log(Mark.Note, R_SHARE_APP_NOTE, Term.Dim)
            Log(Mark.Note, t("Android 専用。iOS 引渡不可"), Term.Dim)
        }
    }
}

private const val BYTES_PER_MB = 1024 * 1024
private const val FINGERPRINT_ROW = 16

// ---- public mailboxes (spec 6.5) ----

/** A public mailbox is chosen from the operator's list, or typed (spec 6.5.1). 公開の預かり役を、運営者の一覧から選ぶか、入力する。 */
@Composable
fun PublicAddScreen(model: Model) {
    var address by remember { mutableStateOf("") }
    val keys = listOf(
        FnKey(t("前頁")) { model.go(Screen.Mailboxes) },
        FnKey(t("登録"), Term.Green) { model.addPublicMailbox(address) },
    )
    val items = model.officials.filterNot { it.isClosing }.map { entry ->
        MenuItem(entry.onion.take(ONION_SHOWN) + "…", t("公式")) { address = entry.onion }
    }

    Frame("mailbox", backdrop = Backdrop.Rounds, notice = model.notice, keys = keys) {
        Scroll {
            Cmd("mailbox add --public")
            Line(t(".onion アドレス"), Term.Bright)
            Entry(address, "xxxxxxxx....onion", pasting = Pasting.Allowed) { address = it }
            if (items.isNotEmpty()) {
                Gap(8)
                Menu(items)
            }
            if (model.officialsLoading) {
                Log(Mark.Note, t("公式一覧: 更新中"), Term.Dim)
            }
            Gap(10)
            Log(Mark.Warn, t("運営者可視: 接続時刻、箱数、預入時刻"))
            Log(Mark.Note, t("不可視: 内容、連絡先、IP アドレス"), Term.Dim)
            Log(Mark.Note, t("登録時ー計算（数十秒）。未接続 37 日ー消滅"), Term.Dim)
            Log(Mark.Note, R_PUBLIC_CONTACTS_MAX, Term.Dim)
        }
    }
}

@Composable
fun MailboxDropScreen(model: Model, target: Screen.MailboxDrop) {
    val keys = listOf(
        FnKey(t("取消"), command = "n") { model.go(Screen.Mailboxes) },
        FnKey(t("解除"), Term.Red, "y") { model.removeMailbox(target.index) },
    )

    Frame("mailbox", notice = model.notice, keys = keys) {
        Cmd("mailbox remove")
        Gap(8)
        Boxed {
            Line(if (target.mailbox.isPublic) t("公開") else t("自分用"), Term.Dim, Term.Small)
            Line(target.mailbox.label, Term.Bright, Term.sized(HEAD_SIZE))
            Line(target.mailbox.onion.take(ONION_SHOWN) + "…", Term.Dim)
        }
        Gap(10)
        Log(Mark.Warn, t("保管中未受信分: 破棄"))
        Log(Mark.Note, t("連絡先通知"), Term.Dim)
        Gap(14)
        Prompt("remove? [y/N]")
    }
}

// ---- local mode (spec 18, 19) ----

/** Tor or local mode; the switch is the user's alone (spec 18.1). Tor か、ローカルモードか。切り替えは、利用者だけが行う。 */
@Composable
fun ModeScreen(model: Model, toLocal: () -> Unit) {
    val local = model.mode == Mode.LOCAL
    val change = if (local) FnKey(t("切替"), Term.Green, "y") { model.changeMode(Mode.INTERNET) } else FnKey(t("切替"), Term.Warn, "y", toLocal)

    Frame("mode", notice = model.notice, keys = listOf(FnKey(t("取消"), command = "n") { model.start() }, change)) {
        Scroll {
            Cmd("mode")
            Gap(8)
            ModeChoice(1, "INTERNET", t("Tor · 文字 / 音声 / 画像 · 保管役"), Term.Bright, if (local) Chosen.Next else Chosen.Now)
            Gap(8)
            ModeChoice(2, "LOCAL", t("BLE · 文字 / 音声 10s · 蓄積転送"), Term.Warn, if (local) Chosen.Now else Chosen.Next)
            Gap(16)
            Cmd(if (local) "mode internet --confirm" else "mode local --confirm")
            if (!local) {
                Log(Mark.Warn, t("BLE 送信開始"), remark = t("· 近傍検出可能"))
                Log(Mark.Warn, t("第三者封筒中継・一時保管"))
                Log(Mark.Warn, t("時刻源: 端末時計"), remark = t("· Tor 検証ー不使用"))
                Log(Mark.Note, t("Tor · 保管役 · 画像 · 招待: 停止"))
                // Android only: the relay goes on behind a notice. Android だけ。通知を出して、中継を続ける。
                Log(Mark.Note, t("施錠中・終了後: 通知表示、中継継続"))
            }
            Log(Mark.Note, t("切替後ー施錠"))
            Gap(12)
            Prompt(if (local) "switch to INTERNET? [y/N]" else "switch to LOCAL? [y/N]")
        }
    }
}

/** Whether a mode is the one in use, or the one the key switches to. 使用中のモードか、キーで切り替わる先か。 */
private enum class Chosen { Now, Next }

@Composable
private fun ModeChoice(number: Int, name: String, detail: String, color: Color, chosen: Chosen) {
    val now = chosen == Chosen.Now

    Boxed(if (now) Term.Line else Term.Warn) {
        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Line(if (now) "" else "> ", Term.Green)
            Line("[$number] ", Term.Dim)
            Line(name, color, Term.sized(16))
            Spacer(Modifier.weight(1f))
            Line(if (now) t("現在") else t("選択中"), if (now) Term.Green else Term.Dim)
        }
        Line(detail, Term.Dim, Term.Small)
    }
}

/** What this device carries, and the way by file (spec 18.5, 19). この端末が運んでいるものと、ファイルでの受け渡し。 */
@Composable
fun RelayScreen(model: Model, export: () -> Unit, import: () -> Unit) {
    val keys = listOf(
        FnKey(t("復帰")) { model.go(Screen.Contacts) },
        FnKey(t("書出"), action = export),
        FnKey(t("読込"), action = import),
        // Android only: without the internet, the app itself is handed over (spec 20).
        // Android だけ。インターネットがない所では、アプリ自体を手渡す。
        FnKey(R_SHARE_APP) { model.go(Screen.ShareApp) },
    )
    val status = model.relay

    Frame("relay", notice = model.notice, keys = keys) {
        Scroll {
            Cmd("relay status")
            if (status != null) {
                val filled = status.held.toInt() * RELAY_CELLS / status.capacity.toInt().coerceAtLeast(1)
                Sec(t("保管"))
                Meter(filled, RELAY_CELLS, "${status.held} / ${status.capacity}")
                Ln(t("自分宛"), "${status.ours}", valueColor = Term.Green)
                Ln(t("自分送出"), "${status.sent}")
                Ln(t("保持"), "24h", valueColor = Term.Dim)
                Sec(t("受渡"))
                Ln(t("送出 / 受領"), "${status.given} / ${status.taken}")
                Sec(t("近傍"))
                Ln(t("端末"), t("{0} 台", Shell.nearby))
            }
            Sec(t("ファイル"))
            Ln(t("書出"), t("保管分全件"), valueColor = Term.Dim, action = export)
            Ln(t("読込"), valueColor = Term.Dim, action = import)
            Log(Mark.Warn, R_FILE_DELETE)
        }
    }
}

private const val RELAY_CELLS = 20
