package app.sc.term

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.ImageDecoder
import android.net.Uri
import androidx.activity.result.PickVisualMediaRequest
import androidx.compose.runtime.CompositionLocalProvider
import java.nio.ByteBuffer
import uniffi.sc_ffi.Mode

class MainActivity : ComponentActivity() {
    private lateinit var model: Model
    private var afterPermission: (() -> Unit)? = null
    private var afterNotice: (() -> Unit)? = null
    private var deniedText = ""

    private val permissions = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
        // Taken first: the action may ask for the next permission.
        // 先に取り出す。続きの中で、次の権限を求めることがある。
        val action = afterPermission
        afterPermission = null
        if (allGranted(result)) {
            action?.invoke()
        } else {
            model.say(deniedText)
        }
    }

    // A question the user closed without an answer comes back empty: nothing was granted.
    // 利用者が答えずに閉じた要求は、空で返る。何も許可されていない。
    private fun allGranted(result: Map<String, Boolean>) = result.isNotEmpty() && result.values.all { it }

    private val picker = registerForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        away.resumed()
        uri?.let(::sendPicked)
    }

    // The photo picker and the share sheet are other apps' screens; leaving
    // for them must not lock the app.
    // 写真の選択と共有の画面は、ほかのアプリの画面。そこへ移るときは、施錠しない。
    private val away = Away(AWAY_LOCK_MS)

    // Away for a picker or the share sheet, and not back: the app locks
    // after all. Without this it would stay open behind the other app for
    // as long as the user stays there.
    // 選択や共有の画面に移ったまま戻らないときは、結局、施錠する。これがないと、利用者が
    // 移った先にいる間、アプリは裏で開いたままになる。
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val lockWhileAway = Runnable {
        away.resumed()
        model.leave()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        // Keeps the contents out of screenshots, recordings and the app
        // switcher (spec 7.7). Left off in builds with the test hooks, so
        // tests can look.
        // 画面の撮影、録画、アプリ切り替えの画面に中身を出さない。試験用の仕掛けを入れた
        // ビルドでは、確認のために外す。
        if (!BuildConfig.TEST_HOOKS) {
            window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }

        // The copy made for handing the app over is not kept. アプリを渡すために作った写しは、残さない。
        java.io.File(cacheDir, SHARE_FOLDER).deleteRecursively()

        model = Model(applicationContext)
        setContent { Root() }
    }

    // Test builds only: lets an automated test hand over the pairing text
    // (it cannot point the camera at a QR code) and bridge lines (they are
    // too long to type through adb).
    // 試験版だけ。自動の試験が、組み合わせの文字列（カメラを QR に向けられない）と、
    // ブリッジの行（adb で打つには長すぎる）を渡せるようにする。
    override fun onNewIntent(intent: android.content.Intent) {
        super.onNewIntent(intent)
        if (!BuildConfig.TEST_HOOKS) {
            return
        }

        intent.getStringExtra(EXTRA_TEST_QR)?.let(model::testScanned)
        intent.getStringExtra(EXTRA_TEST_BRIDGES)?.let(model::editBridges)
        intent.getStringExtra(EXTRA_TEST_INVITE)?.let(model::editInvite)
        if (intent.hasExtra(EXTRA_TEST_PICTURE)) {
            sendTestPicture()
        }
        if (intent.hasExtra(EXTRA_TEST_VOICE)) {
            model.sendTestVoice()
        }
    }

    // Text comes from the app's own keys only: an attached keyboard types
    // nothing and has no shortcuts (spec 7.7).
    // 文字は、アプリ内のキーからだけ入力する。外付けキーボードでは何も入力できず、
    // ショートカットもない。
    override fun dispatchKeyEvent(event: android.view.KeyEvent): Boolean {
        val system = event.keyCode in SYSTEM_KEYS

        return if (system) super.dispatchKeyEvent(event) else true
    }

    override fun onStart() {
        super.onStart()
        main.removeCallbacks(lockWhileAway)
        when (away.started(android.os.SystemClock.elapsedRealtime())) {
            OnStart.Open -> model.start()
            OnStart.Stay -> Unit
            OnStart.Relock -> {
                model.leave()
                model.start()
            }
        }
    }

    override fun onResume() {
        super.onResume()
        away.resumed()
    }

    override fun onStop() {
        super.onStop()
        when (away.stopped(android.os.SystemClock.elapsedRealtime())) {
            OnStop.LockLater -> main.postDelayed(lockWhileAway, AWAY_LOCK_MS)
            OnStop.LockNow -> model.leave()
        }
    }

    // A change of language makes a new activity and a new model; the other
    // display settings are followed in place (configChanges).
    // 言語が変わると、新しいアクティビティと、新しいモデルが作られる。ほかの表示の設定は、
    // その場で追う。
    override fun onDestroy() {
        main.removeCallbacks(lockWhileAway)
        model.close()
        super.onDestroy()
    }

    @androidx.compose.runtime.Composable
    private fun Root() {
        // The first screens have nowhere to go back to: there the gesture leaves the app, as
        // in any other. Elsewhere a screen answers it with its own key, or nothing happens.
        // 最初の画面には、戻る先がない。そこでは、ほかのアプリと同じく、アプリを離れる。
        // それ以外では、画面が自前のキーで応える。キーがなければ、何も起きない。
        val first = model.screen in setOf(Screen.Setup, Screen.Lock, Screen.Contacts, Screen.Keeper)
        BackHandler(enabled = !first) {}

        val awake = model.staysAwake()
        androidx.compose.runtime.LaunchedEffect(awake) {
            val flag = android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON
            if (awake) {
                window.addFlags(flag)
            } else {
                window.clearFlags(flag)
            }
        }

        val pads = androidx.compose.runtime.remember { PadHost() }
        CompositionLocalProvider(
            LocalReach provides model.reach, LocalModel provides model, LocalPadHost provides pads,
            androidx.compose.foundation.LocalIndication provides TermPress,
            LocalConsole provides androidx.compose.runtime.remember { Console() },
        ) {
            Tube { Screens() }
        }
    }

    @androidx.compose.runtime.Composable
    private fun Screens() {
        when (val screen = model.screen) {
            Screen.Setup -> SetupScreen(model)
            Screen.Lock -> LockScreen(model)
            is Screen.Busy -> BusyScreen(model, screen.text)
            Screen.Contacts -> ContactsScreen(model)
            Screen.KxRole -> KxRoleScreen(model, ::withBluetooth)
            Screen.KxShow -> KxShowScreen(model)
            Screen.KxPick -> KxPickScreen(model)
            Screen.KxInput -> KxInputScreen(model)
            Screen.KxVerify -> KxVerifyScreen(model)
            Screen.KxName -> KxNameScreen(model)
            is Screen.Chat -> ChatScreen(model, screen, ::pickPicture, ::record)
            Screen.Mailboxes -> MailboxScreen(model) { withCamera { model.openScanner(ScanFor.Mailbox) } }
            Screen.Settings -> SettingsScreen(model, ::openPolicy)
            Screen.Reroute -> RerouteScreen(model)
            Screen.Add -> AddScreen(model)
            Screen.QrRole -> QrRoleScreen(model, ::withBluetooth, ::withCamera)
            Screen.QrShow -> QrShowScreen(model, ::withCamera)
            Screen.Scan -> ScanScreen(model)
            Screen.Invites -> InvitesScreen(model)
            is Screen.InviteShow -> InviteShowScreen(model, screen.invite, ::shareText)
            Screen.InviteOpen -> InviteOpenScreen(model, ::withCamera)
            Screen.InviteDigits -> InviteDigitsScreen(model)
            Screen.EnrolWait -> EnrolWaitScreen(model)
            is Screen.Contact -> ContactScreen(model, screen.contact)
            is Screen.Compare -> CompareScreen(model, screen.contact)
            is Screen.Introduce -> IntroduceScreen(model, screen.contact)
            Screen.Offers -> OffersScreen(model)
            is Screen.OfferName -> OfferNameScreen(model, screen.offer)
            Screen.GroupNew -> GroupNewScreen(model)
            is Screen.GroupInvite -> GroupInviteScreen(model, screen.group)
            is Screen.Group -> GroupScreen(model, screen, ::pickPicture, ::record)
            is Screen.GroupInfo -> GroupInfoScreen(model, screen)
            is Screen.GroupAdd -> GroupAddScreen(model, screen)
            Screen.Broadcast -> BroadcastScreen(model)
            is Screen.Picture -> PictureScreen(model, screen.back)
            Screen.Passcode -> PasscodeScreen(model)
            Screen.PublicAdd -> PublicAddScreen(model)
            is Screen.MailboxDrop -> MailboxDropScreen(model, screen)
            Screen.KeeperSetup -> KeeperSetupScreen(model, ::startKeeper)
            Screen.Keeper -> KeeperScreen(model)
            Screen.KeeperLeave -> KeeperLeaveScreen(model)
            Screen.LockErase -> LockEraseScreen(model)
            Screen.ModeChoice -> ModeScreen(model, ::goLocal)
            Screen.Relay -> RelayScreen(model, ::exportEnvelopes, ::importEnvelopes)
            is Screen.Help -> HelpScreen(model, screen.page)
            is Screen.Licenses -> LicensesScreen(model, screen.at)
            is Screen.LicenseText -> LicenseTextScreen(model, screen.index)
            Screen.ShareApp -> ShareAppScreen(model, signatureFingerprint(), apkFile().length(), ::shareApp)
            is Screen.VoiceSetup -> VoiceSetupScreen(model, screen.back)
            is Screen.Record -> RecordScreen(model, screen.back)
            is Screen.Reason -> ReasonScreen(model, screen.purpose, screen.back)
        }
    }

    /** Runs `action` once the Bluetooth permissions are granted. Bluetooth の権限が得られたら実行する。 */
    private fun withBluetooth(action: () -> Unit) {
        withPermissions(BLUETOOTH_PERMISSIONS, R_NO_BLUETOOTH_PERMISSION, action)
    }

    /** Runs `action` once `needed` is granted; says `denied` if refused. 権限が得られたら実行し、拒否なら理由を出す。 */
    private fun withPermissions(needed: List<String>, denied: String, action: () -> Unit) {
        val missing = needed.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) {
            action()
            return
        }

        afterPermission = action
        deniedText = denied
        permissions.launch(missing.toTypedArray())
    }

    /** Runs `action` once the camera permission is granted. カメラの権限が得られたら実行する。 */
    private fun withCamera(action: () -> Unit) {
        explained(Purpose.CAMERA, Manifest.permission.CAMERA, R_NO_CAMERA_PERMISSION, action)
    }

    // The microphone is asked for when the user first records (spec 8.3.1).
    // マイクの権限は、利用者が最初に録音するときに求める。
    private fun record() {
        explained(Purpose.MICROPHONE, Manifest.permission.RECORD_AUDIO, R_NO_MIC_PERMISSION) { model.record() }
    }

    // The reason comes before the question of the OS (Play: prominent disclosure).
    // OS が尋ねる前に、理由を出す。
    private fun explained(purpose: Purpose, permission: String, denied: String, action: () -> Unit) {
        if (checkSelfPermission(permission) == PackageManager.PERMISSION_GRANTED) {
            action()
            return
        }

        model.explain(purpose) { withPermissions(listOf(permission), denied, action) }
    }

    /** Hands a text to another app the user picks: the invitation leaves this way. 利用者が選ぶ別のアプリに文字列を渡す。招待は、ここから出る。 */
    private fun shareText(text: String) {
        away.leaveFor()
        val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text)
        startActivity(Intent.createChooser(send, R_INVITE_SHARE))
    }

    // Local mode needs Bluetooth; the lasting notice is asked for, and the
    // mode works without it.
    // ローカルモードには Bluetooth が要る。常駐の通知の許可も求めるが、なくても動く。
    private fun goLocal() {
        withNotice { withPermissions(BLUETOOTH_PERMISSIONS, R_BLUETOOTH_NEEDED) { model.changeMode(Mode.LOCAL) } }
    }

    // The mailbox says it runs "with a notice shown": the notice is asked for first.
    // 保管役は「通知表示中」と示す。先に、通知の許可を求める。
    private fun startKeeper(route: Route) {
        withNotice { model.startKeeper(route) }
    }

    /** Runs `action` after the lasting notice was asked for, allowed or not. 常駐の通知の許可を求めてから実行する。拒否でも実行する。 */
    private fun withNotice(action: () -> Unit) {
        val asked = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED
        if (asked) {
            action()
            return
        }

        afterNotice = action
        noticePermission.launch(Manifest.permission.POST_NOTIFICATIONS)
    }

    private val noticePermission = registerForActivityResult(ActivityResultContracts.RequestPermission()) {
        val action = afterNotice
        afterNotice = null
        action?.invoke()
    }

    // The file goes where the user says, through the system's own screens
    // (spec 19).
    // ファイルは、OS の画面を通して、利用者が指定した場所に置く。
    private val saveFile = registerForActivityResult(ActivityResultContracts.CreateDocument(ENVELOPE_TYPE)) { uri ->
        away.resumed()
        if (uri == null) {
            return@registerForActivityResult
        }
        val writing = {
            val bytes = model.exportEnvelopes()
            bytes?.let { contentResolver.openOutputStream(uri)?.use { file -> file.write(it) } }
        }
        model.slowly(R_WORKING, work = writing) { written ->
            model.say(if (written == null) R_FAILED else R_FILE_SAVED)
        }
    }

    private val openFile = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        away.resumed()
        if (uri == null) {
            return@registerForActivityResult
        }
        model.slowly(R_WORKING, work = { readEnvelopes(uri) }) { bytes ->
            if (bytes == null) model.say(R_FAILED) else model.importEnvelopes(bytes)
        }
    }

    /** The file's bytes; `null` when it is larger than any file of envelopes. ファイルの中身。封筒のファイルとして大きすぎれば `null`。 */
    private fun readEnvelopes(uri: Uri): ByteArray? {
        val stream = contentResolver.openInputStream(uri) ?: return null
        val read = java.io.ByteArrayOutputStream()
        val chunk = ByteArray(READ_CHUNK)
        stream.use {
            while (read.size() <= ENVELOPE_FILE_MAX) {
                val count = it.read(chunk)
                if (count < 0) {
                    return read.toByteArray()
                }
                read.write(chunk, 0, count)
            }
        }

        return null
    }

    private fun exportEnvelopes() {
        away.leaveFor()
        saveFile.launch(ENVELOPE_FILE)
    }

    private fun importEnvelopes() {
        away.leaveFor()
        openFile.launch(arrayOf("*/*"))
    }

    private fun apkFile() = java.io.File(applicationInfo.sourceDir)

    /** Opens the privacy policy in the device's browser. 端末のブラウザで、プライバシーポリシーを開く。 */
    private fun openPolicy() {
        away.leaveFor()
        try {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(policyUrl())))
        } catch (missing: android.content.ActivityNotFoundException) {
            model.say(R_NO_BROWSER)
        }
    }

    /** SHA-256 of the certificate this build is signed with, in hex. このビルドの署名の証明書の SHA-256（16 進）。 */
    private fun signatureFingerprint(): String {
        val info = packageManager.getPackageInfo(packageName, PackageManager.GET_SIGNING_CERTIFICATES)
        val signer = info.signingInfo?.apkContentsSigners?.firstOrNull() ?: return ""
        val digest = java.security.MessageDigest.getInstance("SHA-256").digest(signer.toByteArray())

        return digest.joinToString("") { "%02X".format(it) }
    }

    // The APK is copied under a plain name and offered through the system's
    // share screen (spec 20).
    // APK を分かりやすい名前で写し、OS の共有の画面に渡す。
    private fun shareApp() {
        val copying = {
            val folder = java.io.File(cacheDir, SHARE_FOLDER).apply { mkdirs() }
            val copy = java.io.File(folder, "sinsyo-${BuildConfig.VERSION_NAME}.apk")
            apkFile().copyTo(copy, overwrite = true)
            androidx.core.content.FileProvider.getUriForFile(this, "$packageName.share", copy)
        }
        model.slowly(R_WORKING, work = copying) { uri ->
            away.leaveFor()
            val send = Intent(Intent.ACTION_SEND).setType(APK_TYPE).putExtra(Intent.EXTRA_STREAM, uri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            startActivity(Intent.createChooser(send, R_SHARE_APP))
        }
    }

    // The OS picker hands over the one picture the user chose; the app asks
    // for no access to the photos (spec 12.1, item 4).
    // OS の選択画面は、利用者が選んだ 1 枚だけを渡す。アプリは、写真への権限を求めない。
    private fun pickPicture() {
        away.leaveFor()
        model.say(R_PICTURE_NOTE)
        picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
    }

    private fun sendPicked(uri: Uri) {
        model.slowly(R_WORKING, work = { runCatching { pixelsOf(decode(uri)) }.getOrNull() }) { picked ->
            if (picked == null) model.say(R_PICTURE_FAILED) else model.sendPicture(picked.rgba, picked.width, picked.height)
        }
    }

    /** Decodes the user's own picture, no larger than what is sent. 利用者自身の画像を、送る大きさ以下で復号する。 */
    private fun decode(uri: Uri): Bitmap {
        val source = ImageDecoder.createSource(contentResolver, uri)

        return ImageDecoder.decodeBitmap(source) { decoder, info, _ ->
            decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            val longest = maxOf(info.size.width, info.size.height)
            if (longest > PICTURE_EDGE_MAX) {
                val width = info.size.width * PICTURE_EDGE_MAX / longest
                val height = info.size.height * PICTURE_EDGE_MAX / longest
                decoder.setTargetSize(maxOf(width, 1), maxOf(height, 1))
            }
        }
    }

    private class Pixels(val rgba: ByteArray, val width: Int, val height: Int)

    private fun pixelsOf(bitmap: Bitmap): Pixels {
        val plain = bitmap.copy(Bitmap.Config.ARGB_8888, false)
        val pixels = ByteBuffer.allocate(plain.byteCount)
        plain.copyPixelsToBuffer(pixels)

        return Pixels(pixels.array(), plain.width, plain.height)
    }

    // Test builds only: a picture without the picker, which adb cannot drive.
    // 試験版だけ。選択画面を使わずに画像を送る。adb では、選択画面を操作できない。
    private fun sendTestPicture() {
        val bitmap = Bitmap.createBitmap(TEST_PICTURE_EDGE, TEST_PICTURE_EDGE, Bitmap.Config.ARGB_8888)
        for (y in 0 until TEST_PICTURE_EDGE) {
            for (x in 0 until TEST_PICTURE_EDGE) {
                bitmap.setPixel(x, y, android.graphics.Color.rgb(x % 256, y % 256, (x + y) % 256))
            }
        }
        val made = pixelsOf(bitmap)
        model.sendPicture(made.rgba, made.width, made.height)
    }

    private companion object {
        const val EXTRA_TEST_QR = "test_qr"
        const val EXTRA_TEST_BRIDGES = "test_bridges"
        const val EXTRA_TEST_INVITE = "test_invite"
        const val EXTRA_TEST_PICTURE = "test_picture"
        const val EXTRA_TEST_VOICE = "test_voice"
        // Long enough to pick a picture or a receiver. 画像や送り先を選ぶのに足りる時間。
        const val AWAY_LOCK_MS = 120_000L
        const val PICTURE_EDGE_MAX = 1600
        const val SHARE_FOLDER = "share"
        const val ENVELOPE_FILE = "envelopes.scx"
        const val ENVELOPE_TYPE = "application/octet-stream"
        // Twice the largest file the app writes (2000 envelopes of 1 KiB).
        // アプリが書く最大のファイル（1 KiB の封筒 2000 通）の 2 倍。
        const val ENVELOPE_FILE_MAX = 4 * 1024 * 1024
        const val READ_CHUNK = 64 * 1024
        const val APK_TYPE = "application/vnd.android.package-archive"
        val SYSTEM_KEYS = setOf(
            android.view.KeyEvent.KEYCODE_BACK,
            android.view.KeyEvent.KEYCODE_VOLUME_UP,
            android.view.KeyEvent.KEYCODE_VOLUME_DOWN,
        )
        const val TEST_PICTURE_EDGE = 320
        val BLUETOOTH_PERMISSIONS = listOf(
            Manifest.permission.BLUETOOTH_SCAN,
            Manifest.permission.BLUETOOTH_ADVERTISE,
            Manifest.permission.BLUETOOTH_CONNECT,
        )
    }
}
