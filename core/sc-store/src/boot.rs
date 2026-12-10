use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use minicbor::{Decode, Encode};
use sc_crypto::{KEY_LEN, Label, PwCost, SALT_LEN, SHA256_LEN, Secret};
use zeroize::Zeroizing;

use crate::db::Store;
use crate::platform::Platform;
use crate::{
    Error, LOCAL_ROLLBACK_TOLERANCE_SECS, MAX_FAILS, PASSCODE_MAX, PASSCODE_MIN,
    ROLLBACK_TOLERANCE_SECS, WIPE_DAYS_MAX, WIPE_DAYS_MIN,
};

const BOOT_FILE: &str = "boot";
const BOOT_TMP: &str = "boot.tmp";
pub(crate) const DB_FILE: &str = "data.db";
const BOOT_VERSION: u64 = 1;
const SECS_PER_DAY: u64 = 86_400;

/// Readable without the passcode. The sealed secrets need the hardware key.
/// パスコードなしで読める部分。封じた秘密を開くにはハードウェアの鍵が要る。
#[derive(Encode, Decode)]
#[cbor(map)]
struct Boot {
    #[n(1)]
    version: u64,
    #[cbor(n(2), with = "minicbor::bytes")]
    salt: [u8; SALT_LEN],
    #[cbor(n(3), with = "minicbor::bytes")]
    sealed_s: Vec<u8>,
    #[cbor(n(4), with = "minicbor::bytes")]
    sealed_s2: Vec<u8>,
    /// Always present, random when no PIN is set, so the file does not show
    /// whether one exists.
    /// 常に入れる。PIN が未設定なら乱数にし、設定の有無がファイルから分からないようにする。
    #[cbor(n(5), with = "minicbor::bytes")]
    panic_tag: [u8; SHA256_LEN],
    /// `Guarded`, encrypted with BSK. BSK で暗号化した `Guarded`。
    #[cbor(n(6), with = "minicbor::bytes")]
    guarded: Vec<u8>,
    #[n(7)]
    mem_kib: u32,
    #[n(8)]
    passes: u32,
    #[n(9)]
    lanes: u32,
    /// `Guarded` under the passcode a change is moving to. Present only
    /// while the change is under way; see [`BootState::change_passcode`].
    /// 変更先のパスコードで暗号化した `Guarded`。変更の途中にだけ入っている。
    #[cbor(n(10), with = "minicbor::bytes")]
    guarded_next: Option<Vec<u8>>,
    /// The device's clock at the last passcode attempt. The wait after
    /// wrong attempts counts from it.
    /// 最後にパスコードを試したときの、端末の時計。誤りの後の待ち時間は、ここから数える。
    #[n(11)]
    tried_at: Option<u64>,
}

/// Waits after wrong attempts, as (attempts so far, seconds): from the
/// fifth on, each wrong passcode costs a longer wait; the tenth erases
/// (spec 7.2).
/// 誤りの後の待ち時間。（それまでの誤り回数、秒）。5 回目から、誤るたびに待ち時間が延びる。
/// 10 回目で全削除。
const WAITS: [(u32, u64); 5] = [(5, 60), (6, 300), (7, 900), (8, 3600), (9, 10_800)];

fn wait_after(fails: u32) -> u64 {
    let found = WAITS.iter().find(|(count, _)| *count == fails);

    found.map_or(0, |(_, secs)| *secs)
}

/// Seconds until the next attempt may be made. A clock that was set back
/// shortens nothing.
/// 次に試せるまでの秒数。時計を戻しても、短くならない。
fn wait_left(fails: u32, tried_at: Option<u64>, clock: u64) -> u64 {
    let Some(tried_at) = tried_at else {
        return 0;
    };
    let waited = clock.saturating_sub(tried_at);

    wait_after(fails).saturating_sub(waited)
}

/// One attempt begins: refuses it during a wait, otherwise counts it and
/// notes the time, before the passcode is looked at. Returns the count.
/// 1 回の試行の始まり。待ち時間の間は断る。そうでなければ、パスコードを見る前に、回数を数え、
/// 時刻を控える。回数を返す。
fn begin_attempt(
    platform: &dyn Platform,
    dir: &Path,
    boot: &mut Boot,
    clock: u64,
) -> Result<u32, Error> {
    let fails = platform.fail_count().map_err(|_| Error::Platform)?;
    let secs = wait_left(fails, boot.tried_at, clock);
    if secs > 0 {
        // A clock set back would hold the wait for ever: count it from now.
        // 時計が戻っていると、待ち時間が終わらない。今から数え直す。
        if boot.tried_at.is_some_and(|tried_at| clock < tried_at) {
            boot.tried_at = Some(clock);
            write_file(dir, boot)?;
        }
        return Err(Error::Wait { secs });
    }

    // Count first, so killing the app during the check does not grant a free try.
    // 先に数える。照合の途中でアプリを止めても、回数は減らない。
    platform
        .set_fail_count(fails + 1)
        .map_err(|_| Error::Platform)?;
    boot.tried_at = Some(clock);
    write_file(dir, boot)?;

    Ok(fails + 1)
}

/// Seconds until a passcode may be tried again; 0 when it may be tried now.
/// 次にパスコードを試せるまでの秒数。今試せるなら 0。
pub fn wait_secs(platform: &dyn Platform, dir: &Path, clock: u64) -> Result<u64, Error> {
    let boot = read_boot(dir)?;
    let fails = platform.fail_count().map_err(|_| Error::Platform)?;

    Ok(wait_left(fails, boot.tried_at, clock))
}

/// Which copy of the guarded data a passcode opened.
/// パスコードで開けたのが、どちらの控えか。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Slot {
    /// The one in use. 使用中のもの。
    Current,
    /// The one a passcode change wrote ahead. パスコードの変更が、先に書いたもの。
    Next,
}

/// Needed before the database may be opened (spec 7.3, steps 3 to 5).
/// データベースを開く前に必要なもの。
#[derive(Clone, Encode, Decode)]
#[cbor(map)]
struct Guarded {
    #[cbor(n(1), with = "minicbor::bytes")]
    bridge: Vec<u8>,
    /// Largest trusted time seen so far (UTC seconds). これまでに得た時刻の最大値。
    #[n(2)]
    time_max: u64,
    #[n(3)]
    wipe_days: u8,
    /// Largest time of the device's own clock recorded in local mode, until
    /// Tor's time is known again (spec 18.2).
    /// ローカルモードで記録した、端末の時計の最大値。次に Tor の時刻を得るまで持つ。
    #[n(4)]
    local_time: Option<u64>,
    /// The latest consensus time seen (UTC seconds). `time_max` runs ahead
    /// of it and never goes back, so a rollback shows only here.
    /// これまでに見た合意文書の時刻の最大値。`time_max` はこれより先を指し、戻らないので、
    /// 巻き戻しは、ここにしか現れない。
    #[n(5)]
    consensus_max: Option<u64>,
}

/// The times an unlock in Internet mode goes by (spec 7.6).
/// インターネットモードの解錠が使う時刻。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TorTime {
    /// The trusted time: never before the last one recorded.
    /// 信頼できる時刻。最後に記録した時刻より前にはならない。
    pub now: u64,
    /// The time of the consensus itself, which a replayed directory sets
    /// back.
    /// 合意文書そのものの時刻。古いディレクトリを使わされると、戻る。
    pub consensus: u64,
}

impl TorTime {
    /// Both times alike: for a clock that is its own consensus.
    /// 2 つを同じ値にする。時計そのものが合意文書の時刻である場合に使う。
    pub fn at(now: u64) -> Self {
        Self {
            now,
            consensus: now,
        }
    }
}

/// First-run choices. 初回設定の内容。
pub struct Setup<'a> {
    /// 6 to 32 digits. 数字 6〜32 桁。
    pub passcode: &'a [u8],
    /// Optional panic PIN, different from the passcode. 任意のパニック削除 PIN。
    pub panic_pin: Option<&'a [u8]>,
    /// Bridge settings, opaque to the store. ブリッジ設定。中身は解釈しない。
    pub bridge: &'a [u8],
    /// Auto-wipe period in days. 自動全削除の期限（日）。
    pub wipe_days: u8,
    /// Trusted time now (UTC seconds). 現在の信頼できる時刻。
    pub now: u64,
    /// Argon2id cost. Argon2id の強さ。
    pub cost: PwCost,
}

/// The passcode was right and the boot data is open; the database is not.
/// パスコードが正しく、起動用のデータを開いた状態。データベースはまだ開いていない。
pub struct Entered {
    dir: PathBuf,
    boot: Boot,
    guarded: Guarded,
    bsk: Secret,
    stretched: Secret,
    slot: Slot,
}

/// Keys and settings an open [`Store`] keeps to rewrite the boot file.
/// 開いた `Store` が、起動用ファイルを書き直すために持つ鍵と設定。
pub(crate) struct BootState {
    dir: PathBuf,
    boot: Boot,
    guarded: Guarded,
    bsk: Secret,
    stretched: Secret,
}

/// True when a store exists in `dir`. `dir` に保存データがあれば真。
pub fn exists(dir: &Path) -> bool {
    dir.join(BOOT_FILE).exists()
}

/// First-run setup: makes the secrets and an empty database.
/// 初回設定: 秘密を作り、空のデータベースを作る。
pub fn create(platform: &dyn Platform, dir: &Path, setup: &Setup<'_>) -> Result<Store, Error> {
    check_passcode(setup.passcode)?;
    check_wipe_days(setup.wipe_days)?;
    fs::create_dir_all(dir).map_err(|_| Error::Io)?;

    let mut salt = [0u8; SALT_LEN];
    sc_crypto::fill(&mut salt).map_err(|_| Error::Platform)?;
    let (s, s2) = (random_secret()?, random_secret()?);
    let stretched =
        sc_crypto::stretch(setup.passcode, &salt, setup.cost).map_err(|_| Error::Invalid)?;

    let panic_tag = match setup.panic_pin {
        Some(pin) => pin_tag(pin, setup.passcode, &salt, setup.cost, &s2)?,
        None => *random_secret()?.bytes(),
    };

    let guarded = Guarded {
        bridge: setup.bridge.to_vec(),
        time_max: setup.now,
        local_time: None,
        consensus_max: None,
        wipe_days: setup.wipe_days,
    };
    let bsk = sc_crypto::derive_salted(stretched.bytes(), s2.bytes(), Label::Bsk, &[]);
    let boot = Boot {
        version: BOOT_VERSION,
        salt,
        sealed_s: platform.seal(s.bytes()).map_err(|_| Error::Platform)?,
        sealed_s2: platform.seal(s2.bytes()).map_err(|_| Error::Platform)?,
        panic_tag,
        guarded: Vec::new(),
        mem_kib: setup.cost.mem_kib,
        passes: setup.cost.passes,
        lanes: setup.cost.lanes,
        guarded_next: None,
        tried_at: None,
    };

    platform.set_fail_count(0).map_err(|_| Error::Platform)?;
    let mut state = BootState {
        dir: dir.to_path_buf(),
        boot,
        guarded,
        bsk,
        stretched,
    };
    state.write()?;

    let dsk = sc_crypto::derive_salted(state.stretched.bytes(), s.bytes(), Label::Dsk, &[]);
    Store::open(state, dsk, db::Mode::Create)
}

/// Steps 1 to 3 of start-up: counts the attempt, handles the panic PIN, and
/// opens the boot data. `clock` is the device's own clock: Tor's time is
/// not known yet.
/// 起動の手順 1〜3: 回数を数え、パニック削除 PIN を処理し、起動用のデータを開く。`clock` は
/// 端末の時計。Tor の時刻は、まだ分からない。
pub fn enter(
    platform: &dyn Platform,
    dir: &Path,
    passcode: &[u8],
    clock: u64,
) -> Result<Entered, Error> {
    let mut boot = read_boot(dir)?;
    let fails = begin_attempt(platform, dir, &mut boot, clock)?;

    let cost = PwCost {
        mem_kib: boot.mem_kib,
        passes: boot.passes,
        lanes: boot.lanes,
    };
    let stretched = sc_crypto::stretch(passcode, &boot.salt, cost).map_err(|_| Error::Corrupt)?;
    let s2 = unseal_secret(platform, &boot.sealed_s2)?;

    if sc_crypto::mac_matches(&s2, &[stretched.bytes()], &boot.panic_tag) {
        return Err(wipe(platform, dir));
    }

    let bsk = sc_crypto::derive_salted(stretched.bytes(), s2.bytes(), Label::Bsk, &[]);
    let Some((plain, slot)) = open_guarded(&boot, &bsk) else {
        return Err(wrong_passcode(platform, dir, fails));
    };

    let guarded: Guarded = minicbor::decode(&plain).map_err(|_| Error::Corrupt)?;
    platform.set_fail_count(0).map_err(|_| Error::Platform)?;

    Ok(Entered {
        dir: dir.to_path_buf(),
        boot,
        guarded,
        bsk,
        stretched,
        slot,
    })
}

/// Opens the guarded data with a passcode's key: the copy in use, or the
/// one a passcode change wrote ahead.
/// パスコードの鍵で、起動用のデータを開く。使用中の控えか、パスコードの変更が先に書いた控え。
fn open_guarded(boot: &Boot, bsk: &Secret) -> Option<(Zeroizing<Vec<u8>>, Slot)> {
    if let Ok(plain) = sc_crypto::open(bsk, &[], &boot.guarded) {
        return Some((Zeroizing::new(plain), Slot::Current));
    }
    let next = boot.guarded_next.as_ref()?;
    let plain = sc_crypto::open(bsk, &[], next).ok()?;

    Some((Zeroizing::new(plain), Slot::Next))
}

fn wrong_passcode(platform: &dyn Platform, dir: &Path, fails: u32) -> Error {
    if fails >= MAX_FAILS {
        return wipe(platform, dir);
    }

    Error::WrongPasscode {
        left: MAX_FAILS - fails,
    }
}

impl Entered {
    /// Bridge settings, needed to reach Tor before the time is known.
    /// ブリッジ設定。時刻を得る前に Tor へ接続するために使う。
    pub fn bridge(&self) -> &[u8] {
        &self.guarded.bridge
    }

    /// Replaces the bridge settings. Works before Tor is reached, so a way
    /// that stopped working can be changed (spec 7.3).
    /// ブリッジ設定を置き換える。Tor に接続する前に使えるので、通じなくなったつなぎ方を
    /// 変えられる（仕様 7.3）。
    pub fn set_bridge(&mut self, bridge: &[u8]) -> Result<(), Error> {
        self.guarded.bridge = bridge.to_vec();
        if self.slot == Slot::Next {
            // The other copy belongs to the other passcode. もう片方の控えは、もう片方のパスコードのもの。
            self.boot.guarded_next = Some(seal_guarded(&self.guarded, &self.bsk)?);
            return write_file(&self.dir, &self.boot);
        }

        write_boot(&self.dir, &mut self.boot, &self.guarded, &self.bsk)
    }

    /// The largest trusted time recorded so far. The caller uses it as a floor,
    /// since the consensus time only moves in steps of an hour.
    /// これまでに記録した時刻の最大値。合意文書の時刻は 1 時間刻みなので、呼び出し側は
    /// これを下限に使う。
    pub fn last_time(&self) -> u64 {
        self.guarded.time_max
    }

    /// The largest time the device's own clock showed in local mode since
    /// Tor's time was last known (spec 18.2).
    /// 最後に Tor の時刻を得てから、ローカルモードで端末の時計が示した時刻の最大値。
    pub fn local_time(&self) -> Option<u64> {
        self.guarded.local_time
    }

    /// Steps 5 and 6: checks the trusted time, then opens the database.
    /// 手順 5 と 6: 信頼できる時刻を検査し、データベースを開く。
    pub fn open(mut self, platform: &dyn Platform, time: TorTime) -> Result<Store, Error> {
        let now = time.now;
        let rolled_back = self.rolled_back(time);
        // Use in local mode counts as use, but its clock is not trusted
        // beyond the time Tor gives now.
        // ローカルモードでの利用も、利用として数える。ただし、その時計は、今 Tor から得た
        // 時刻までしか信用しない。
        let local = self.guarded.local_time.unwrap_or(0).min(now);
        let idle = now.saturating_sub(self.guarded.time_max.max(local));
        if rolled_back || self.expired(idle) {
            return Err(wipe(platform, &self.dir));
        }

        // Tor's time takes over (spec 18.2). Tor の時刻が、端末の時計の記録に代わる。
        self.guarded.local_time = None;
        let mut store = self.open_rows(platform)?;
        store.record_time(now)?;
        store.record_consensus(time.consensus)?;
        Ok(store)
    }

    /// True when either time lies more than the tolerance before its
    /// record. The caller keeps `now` from going back, so a directory that
    /// was replayed shows in the consensus time alone.
    /// どちらかの時刻が、その記録より、許容幅を超えて前なら真。呼び出し側は `now` を
    /// 戻さないので、古いディレクトリを使わされたことは、合意文書の時刻にだけ現れる。
    fn rolled_back(&self, time: TorTime) -> bool {
        let behind =
            |recorded: u64, seen: u64| recorded.saturating_sub(seen) > ROLLBACK_TOLERANCE_SECS;
        let consensus_max = self.guarded.consensus_max.unwrap_or(0);

        behind(self.guarded.time_max, time.now) || behind(consensus_max, time.consensus)
    }

    /// Local mode (spec 18.2): the same steps with the device's own clock.
    /// A clock that points more than ten minutes back opens nothing and
    /// erases nothing: an attacker would set it a little ahead instead, and
    /// only the owner of a wrong clock would lose the data.
    /// ローカルモード。同じ手順を、端末の時計で行う。10 分を超えて戻った時計では、何も開かず、
    /// 何も消さない。攻撃者は時計を少し先に合わせれば済むので、消えるのは、時計がずれた
    /// 持ち主のデータだけになる。
    pub fn open_local(self, platform: &dyn Platform, clock: u64) -> Result<Store, Error> {
        let recorded = self.recorded_time();
        if recorded.saturating_sub(clock) > LOCAL_ROLLBACK_TOLERANCE_SECS {
            return Err(Error::Clock);
        }
        if self.expired(clock.saturating_sub(recorded)) {
            return Err(wipe(platform, &self.dir));
        }

        let mut store = self.open_rows(platform)?;
        store.record_local_time(clock)?;
        Ok(store)
    }

    // The latest time recorded in either mode. どちらかのモードで記録した、最も新しい時刻。
    fn recorded_time(&self) -> u64 {
        self.guarded
            .time_max
            .max(self.guarded.local_time.unwrap_or(0))
    }

    fn expired(&self, idle: u64) -> bool {
        idle > u64::from(self.guarded.wipe_days) * SECS_PER_DAY
    }

    fn open_rows(self, platform: &dyn Platform) -> Result<Store, Error> {
        let s = unseal_secret(platform, &self.boot.sealed_s)?;
        let dsk = sc_crypto::derive_salted(self.stretched.bytes(), s.bytes(), Label::Dsk, &[]);
        let slot = self.slot;
        let state = BootState {
            dir: self.dir,
            boot: self.boot,
            guarded: self.guarded,
            bsk: self.bsk,
            stretched: self.stretched,
        };

        let mut store = Store::open(state, dsk, db::Mode::Existing)?;
        // A passcode change that was cut short leaves two passcodes that
        // open the boot data; the rows tell which one the change got to.
        // 途中で止まったパスコードの変更は、起動用のデータを開けるパスコードを 2 つ残す。
        // 変更がどちらまで進んだかは、行で分かる。
        if !store.key_fits()? {
            return Err(Error::WrongPasscode { left: MAX_FAILS });
        }
        store.settle_passcode(slot)?;
        Ok(store)
    }
}

impl BootState {
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn bridge(&self) -> &[u8] {
        &self.guarded.bridge
    }

    pub(crate) fn wipe_days(&self) -> u8 {
        self.guarded.wipe_days
    }

    pub(crate) fn set_bridge(&mut self, bridge: &[u8]) -> Result<(), Error> {
        self.guarded.bridge = bridge.to_vec();
        self.write()
    }

    pub(crate) fn set_wipe_days(&mut self, days: u8) -> Result<(), Error> {
        check_wipe_days(days)?;
        self.guarded.wipe_days = days;
        self.write()
    }

    /// Keeps the maximum; a time inside the rollback tolerance leaves it as is.
    /// 最大値を保つ。許容幅の中で戻った時刻では書き換えない。
    pub(crate) fn record_time(&mut self, now: u64) -> Result<(), Error> {
        let unchanged = now <= self.guarded.time_max && self.guarded.local_time.is_none();
        if unchanged {
            return Ok(());
        }

        self.guarded.time_max = self.guarded.time_max.max(now);
        self.guarded.local_time = None;
        self.write()
    }

    /// Local mode: keeps the largest time the device's clock has shown.
    /// ローカルモード。端末の時計が示した時刻の最大値を保つ。
    /// Keeps the latest consensus time seen. 見た合意文書の時刻の最大値を保つ。
    pub(crate) fn record_consensus(&mut self, consensus: u64) -> Result<(), Error> {
        if self
            .guarded
            .consensus_max
            .is_some_and(|seen| seen >= consensus)
        {
            return Ok(());
        }

        self.guarded.consensus_max = Some(consensus);
        self.write()
    }

    pub(crate) fn record_local_time(&mut self, clock: u64) -> Result<(), Error> {
        if self
            .guarded
            .local_time
            .is_some_and(|recorded| clock <= recorded)
        {
            return Ok(());
        }

        self.guarded.local_time = Some(clock);
        self.write()
    }

    /// Sets or replaces the panic PIN. `passcode` is the current passcode.
    /// パニック削除 PIN を設定または置き換える。
    pub(crate) fn set_panic_pin(
        &mut self,
        platform: &dyn Platform,
        pin: &[u8],
        passcode: &[u8],
        clock: u64,
    ) -> Result<(), Error> {
        let cost = self.cost();
        // The input is checked first: a slip in the new PIN is not an attempt.
        // 入力を先に確かめる。新しい PIN の打ち間違いは、試行に数えない。
        check_pin(pin, passcode)?;
        self.check_current(platform, passcode, clock)?;

        let s2 = unseal_secret(platform, &self.boot.sealed_s2)?;
        self.boot.panic_tag = pin_tag(pin, passcode, &self.boot.salt, cost, &s2)?;
        self.write()
    }

    /// Step 1 of a passcode change: checks both passcodes and writes the
    /// boot data ahead under the new one. Returns the new data key.
    ///
    /// ```text
    ///  1 boot: current + next    old opens the rows, new opens nothing yet
    ///  2 rows re-encrypted       new opens the rows, old opens nothing
    ///  3 boot: next -> current   done
    ///  stopped anywhere: exactly one passcode opens the rows, and the
    ///  boot data lets that one in
    /// ```
    /// パスコードの変更の手順 1。両方のパスコードを確かめ、新しいパスコードで起動用のデータを
    /// 先に書く。新しいデータ用の鍵を返す。どこで止まっても、行を開けるパスコードは 1 つだけで、
    /// 起動用のデータは、そのパスコードを通す。
    pub(crate) fn begin_passcode(
        &mut self,
        platform: &dyn Platform,
        old: &[u8],
        new: &[u8],
        panic_pin: Option<&[u8]>,
        clock: u64,
    ) -> Result<NextKeys, Error> {
        check_passcode(new)?;
        // A PIN that would be refused stops the change before anything is written.
        // 断られる PIN は、何も書かないうちに変更を止める。
        if let Some(pin) = panic_pin {
            check_pin(pin, new)?;
        }
        let cost = self.cost();
        self.check_current(platform, old, clock)?;

        let stretched =
            sc_crypto::stretch(new, &self.boot.salt, cost).map_err(|_| Error::Invalid)?;
        let s2 = unseal_secret(platform, &self.boot.sealed_s2)?;
        // Typing the panic PIN erases everything: it cannot be the passcode.
        // パニック削除 PIN を入力すると全て消える。パスコードにはできない。
        if sc_crypto::mac_matches(&s2, &[stretched.bytes()], &self.boot.panic_tag) {
            return Err(Error::SamePin);
        }
        let panic_tag = panic_pin
            .map(|pin| pin_tag(pin, new, &self.boot.salt, cost, &s2))
            .transpose()?;
        let s = unseal_secret(platform, &self.boot.sealed_s)?;
        let bsk = sc_crypto::derive_salted(stretched.bytes(), s2.bytes(), Label::Bsk, &[]);
        let dsk = sc_crypto::derive_salted(stretched.bytes(), s.bytes(), Label::Dsk, &[]);

        self.boot.guarded_next = Some(seal_guarded(&self.guarded, &bsk)?);
        self.write()?;

        Ok(NextKeys {
            stretched,
            bsk,
            dsk,
            panic_tag,
        })
    }

    /// Step 3: the rows are under the new key; the new passcode becomes the
    /// only one.
    /// 手順 3。行は新しい鍵になった。新しいパスコードだけを残す。
    pub(crate) fn finish_passcode(&mut self, keys: NextKeys) -> Result<(), Error> {
        self.stretched = keys.stretched;
        self.bsk = keys.bsk;
        self.boot.guarded_next = None;
        // Not at step 1: there the old passcode still opens, and the new PIN may be it.
        // 手順 1 では置かない。そこでは古いパスコードがまだ使え、新しい PIN がそれと同じこともある。
        if let Some(tag) = keys.panic_tag {
            self.boot.panic_tag = tag;
        }

        self.write()
    }

    /// After opening: drops what a passcode change that was cut short left
    /// behind.
    /// 開いた後に呼ぶ。途中で止まったパスコードの変更が残したものを片付ける。
    pub(crate) fn settle(&mut self, slot: Slot) -> Result<(), Error> {
        if slot == Slot::Current && self.boot.guarded_next.is_none() {
            return Ok(());
        }
        // Either way the passcode typed now is the one: the rows open with it.
        // どちらの場合も、今入力されたパスコードが正しい。行が、それで開けた。
        self.boot.guarded_next = None;

        self.write()
    }

    fn write(&mut self) -> Result<(), Error> {
        write_boot(&self.dir, &mut self.boot, &self.guarded, &self.bsk)
    }

    fn cost(&self) -> PwCost {
        PwCost {
            mem_kib: self.boot.mem_kib,
            passes: self.boot.passes,
            lanes: self.boot.lanes,
        }
    }

    /// The open app asks for the passcode again. A wrong one counts as it
    /// does at the lock screen: whoever holds the open device gets no more
    /// tries than whoever holds the locked one.
    /// 開いているアプリが、もう一度パスコードを求める。誤りは、施錠の画面と同じに数える。
    /// 開いた端末を持つ者が、施錠した端末を持つ者より多く試せることはない。
    fn check_current(
        &mut self,
        platform: &dyn Platform,
        passcode: &[u8],
        clock: u64,
    ) -> Result<(), Error> {
        let fails = begin_attempt(platform, &self.dir, &mut self.boot, clock)?;
        let typed = sc_crypto::stretch(passcode, &self.boot.salt, self.cost())
            .map_err(|_| Error::Invalid)?;
        if typed.bytes() != self.stretched.bytes() {
            return Err(wrong_passcode(platform, &self.dir, fails));
        }

        platform.set_fail_count(0).map_err(|_| Error::Platform)
    }
}

/// The keys a new passcode gives. 新しいパスコードから得られる鍵。
pub(crate) struct NextKeys {
    stretched: Secret,
    bsk: Secret,
    /// Encrypts the rows from now on. これからの行を暗号化する。
    pub dsk: Secret,
    /// The new panic PIN's tag, when one comes with the change.
    /// 変更と共に来た、新しいパニック削除 PIN のタグ。
    panic_tag: Option<[u8; SHA256_LEN]>,
}

// Write to a temporary file and rename, so a crash leaves the old file whole.
// 一時ファイルに書いてから改名する。途中で落ちても古いファイルが残る。
fn seal_guarded(guarded: &Guarded, bsk: &Secret) -> Result<Vec<u8>, Error> {
    let plain = Zeroizing::new(minicbor::to_vec(guarded).map_err(|_| Error::Io)?);

    sc_crypto::seal(bsk, &[], &plain).map_err(|_| Error::Platform)
}

fn write_boot(dir: &Path, boot: &mut Boot, guarded: &Guarded, bsk: &Secret) -> Result<(), Error> {
    boot.guarded = seal_guarded(guarded, bsk)?;

    write_file(dir, boot)
}

fn write_file(dir: &Path, boot: &Boot) -> Result<(), Error> {
    let bytes = minicbor::to_vec(boot).map_err(|_| Error::Io)?;

    // This file is the only copy of the salt and the sealed secrets: it must
    // be on the disk before the rows that depend on it are (a passcode
    // change writes it first), and whole after a power cut.
    // このファイルは、ソルトと封じた秘密の唯一の控え。これに依存する行より先にディスクに
    // 届いていなければならず（パスコードの変更は、先にこれを書く）、電源が落ちても
    // 欠けてはならない。
    let tmp = dir.join(BOOT_TMP);
    let mut file = fs::File::create(&tmp).map_err(|_| Error::Io)?;
    file.write_all(&bytes).map_err(|_| Error::Io)?;
    file.sync_all().map_err(|_| Error::Io)?;
    drop(file);
    fs::rename(&tmp, dir.join(BOOT_FILE)).map_err(|_| Error::Io)?;
    // Not every system can sync a folder; the rename is whole either way.
    // フォルダーを同期できない OS もある。その場合も、改名そのものは途中の状態にならない。
    if let Ok(folder) = fs::File::open(dir) {
        let _ = folder.sync_all();
    }

    Ok(())
}

/// Erases everything (spec 7.4) and returns the error the caller reports.
/// Deleting the hardware key alone already makes the data unreadable.
/// 全て消去し（仕様 7.4）、呼び出し側が返すエラーを返す。ハードウェアの鍵を消すだけで、
/// データは読めなくなる。
pub fn wipe(platform: &dyn Platform, dir: &Path) -> Error {
    let _ = platform.destroy();
    let _ = fs::remove_dir_all(dir);

    Error::Wiped
}

fn read_boot(dir: &Path) -> Result<Boot, Error> {
    let bytes = fs::read(dir.join(BOOT_FILE)).map_err(|_| Error::Missing)?;
    let boot: Boot = minicbor::decode(&bytes).map_err(|_| Error::Corrupt)?;
    if boot.version != BOOT_VERSION {
        return Err(Error::Corrupt);
    }

    Ok(boot)
}

fn unseal_secret(platform: &dyn Platform, sealed: &[u8]) -> Result<Secret, Error> {
    let plain = Zeroizing::new(platform.unseal(sealed).map_err(|_| Error::Platform)?);
    let bytes: [u8; KEY_LEN] = plain.as_slice().try_into().map_err(|_| Error::Corrupt)?;

    Ok(Secret::new(bytes))
}

fn random_secret() -> Result<Secret, Error> {
    let mut bytes = [0u8; KEY_LEN];
    sc_crypto::fill(&mut bytes).map_err(|_| Error::Platform)?;

    Ok(Secret::new(bytes))
}

/// `HMAC(S2, Argon2id(PIN))` (spec 7.2). The hardware key is needed to test a
/// guess, so data copied off the device cannot be brute-forced.
/// 推測の検査にハードウェアの鍵が要るので、端末から抜き出したデータでは総当たりできない。
fn pin_tag(
    pin: &[u8],
    passcode: &[u8],
    salt: &[u8; SALT_LEN],
    cost: PwCost,
    s2: &Secret,
) -> Result<[u8; SHA256_LEN], Error> {
    check_pin(pin, passcode)?;

    let stretched = sc_crypto::stretch(pin, salt, cost).map_err(|_| Error::Invalid)?;
    Ok(sc_crypto::mac(s2, &[stretched.bytes()]))
}

fn check_pin(pin: &[u8], passcode: &[u8]) -> Result<(), Error> {
    check_passcode(pin)?;
    if pin == passcode {
        return Err(Error::SamePin);
    }

    Ok(())
}

fn check_passcode(passcode: &[u8]) -> Result<(), Error> {
    let length_ok = (PASSCODE_MIN..=PASSCODE_MAX).contains(&passcode.len());
    if !length_ok || !passcode.iter().all(u8::is_ascii_digit) {
        return Err(Error::Invalid);
    }

    Ok(())
}

fn check_wipe_days(days: u8) -> Result<(), Error> {
    if !(WIPE_DAYS_MIN..=WIPE_DAYS_MAX).contains(&days) {
        return Err(Error::Invalid);
    }

    Ok(())
}

use crate::db;
