use rusqlite::{Connection, OptionalExtension, Savepoint, Transaction, params};
use sc_crypto::{KEY_LEN, Secret};
use zeroize::Zeroizing;

use crate::Error;
use crate::boot::{self, BootState, DB_FILE, Slot};
use crate::platform::Platform;

/// Random row identifier chosen by the caller. 呼び出し側が乱数で決める行の番号。
pub type RowId = i64;
/// A decrypted row with its id. 復号した行と、その番号。
pub type Row = (RowId, Zeroizing<Vec<u8>>);

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS contacts (id INTEGER PRIMARY KEY, blob BLOB NOT NULL);
    CREATE TABLE IF NOT EXISTS messages (
        seq INTEGER PRIMARY KEY AUTOINCREMENT, id INTEGER NOT NULL UNIQUE,
        contact INTEGER NOT NULL, key BLOB NOT NULL, blob BLOB NOT NULL);
    CREATE INDEX IF NOT EXISTS messages_contact ON messages (contact);
    CREATE TABLE IF NOT EXISTS settings (name TEXT PRIMARY KEY, blob BLOB NOT NULL);
";

// Table tags bound into each row, so a row cannot be moved to another table or id.
// 行に結び付ける表の印。行を別の表や番号へ移せないようにする。
const TAG_CONTACT: u8 = b'c';
const TAG_MESSAGE: u8 = b'm';
const TAG_MESSAGE_KEY: u8 = b'k';
const TAG_SETTING: u8 = b's';

/// How a unit ends. 単位の終え方。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitEnd {
    /// Store its writes. 書き込みを確定する。
    Keep,
    /// Undo its writes. 書き込みを取り消す。
    Drop,
}

/// Whether the store may grow. For tests. 保存が大きくなれるか。試験用。
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Room {
    /// No new page. 新しいページを取れない。
    Full,
    /// As usual. 通常どおり。
    Free,
}

// SQLite's own largest page count. SQLite 自身のページ数の上限。
const PAGES_MAX: i64 = 4_294_967_294;

pub(crate) enum Mode {
    Create,
    Existing,
}

/// A setting with its name. 設定と、その名前。
pub type Named = (String, Zeroizing<Vec<u8>>);

/// The open database. Every row is encrypted before it reaches SQLite.
/// 開いたデータベース。どの行も SQLite に渡す前に暗号化する。
pub struct Store {
    db: Connection,
    dsk: Secret,
    pub(crate) boot: BootState,
}

/// Writes that take effect together or not at all. まとめて反映される書き込み。
pub struct Batch<'a> {
    tx: Savepoint<'a>,
    dsk: &'a Secret,
}

impl Store {
    pub(crate) fn open(boot: BootState, dsk: Secret, mode: Mode) -> Result<Self, Error> {
        let path = boot.dir().join(DB_FILE);
        if matches!(mode, Mode::Existing) && !path.exists() {
            return Err(Error::Corrupt);
        }

        let db = Connection::open(path).map_err(|_| Error::Io)?;
        // Overwrite deleted rows with zeros instead of leaving them in free pages.
        // 消した行を空きページに残さず、ゼロで上書きする。
        db.pragma_update(None, "secure_delete", "ON")
            .map_err(|_| Error::Io)?;
        db.execute_batch(SCHEMA).map_err(|_| Error::Io)?;

        Ok(Self { db, dsk, boot })
    }

    /// Starts a group of writes. Inside a unit it takes effect with the unit.
    /// 書き込みのまとまりを始める。単位の中では、単位と一緒に反映される。
    pub fn batch(&mut self) -> Result<Batch<'_>, Error> {
        let tx = self.db.savepoint().map_err(|_| Error::Io)?;

        Ok(Batch { tx, dsk: &self.dsk })
    }

    /// Starts a unit: every batch until [`Store::end_unit`] takes effect
    /// together, or none does.
    ///
    /// ```text
    ///  begin_unit ─ batch ─ batch ─ batch ─ end_unit(Keep)   all on disk
    ///                         └─ fails ──── end_unit(Drop)   nothing on disk
    /// ```
    /// 単位を始める。`end_unit` までの書き込みのまとまりは、全部が反映されるか、1 つも
    /// 反映されないかのどちらかになる。
    pub fn begin_unit(&mut self) -> Result<(), Error> {
        self.db.execute_batch("BEGIN").map_err(|_| Error::Io)
    }

    /// True inside a unit. 単位の中なら真。
    pub fn in_unit(&self) -> bool {
        !self.db.is_autocommit()
    }

    /// Ends the unit. When keeping fails, nothing of the unit is stored.
    /// 単位を終える。確定に失敗したら、単位の書き込みは 1 つも残らない。
    pub fn end_unit(&mut self, end: UnitEnd) -> Result<(), Error> {
        let kept = match end {
            UnitEnd::Keep => self.db.execute_batch("COMMIT").map_err(|_| Error::Io),
            UnitEnd::Drop => Ok(()),
        };
        if self.in_unit() {
            self.db.execute_batch("ROLLBACK").map_err(|_| Error::Io)?;
        }

        kept
    }

    /// Makes the store refuse to grow, as a full disk does. For tests.
    /// 保存が大きくなるのを拒むようにする。ディスクが一杯のときと同じ。試験用。
    #[doc(hidden)]
    pub fn set_room(&mut self, room: Room) -> Result<(), Error> {
        let pages: i64 = match room {
            Room::Full => self
                .db
                .pragma_query_value(None, "page_count", |row| row.get(0))
                .map_err(|_| Error::Io)?,
            Room::Free => PAGES_MAX,
        };

        self.db
            .pragma_update_and_check(None, "max_page_count", pages, |_| Ok(()))
            .map_err(|_| Error::Io)
    }

    /// All contacts, decrypted. 全ての連絡先を復号して返す。
    pub fn contacts(&self) -> Result<Vec<Row>, Error> {
        let mut query = self
            .db
            .prepare("SELECT id, blob FROM contacts ORDER BY id")
            .map_err(|_| Error::Io)?;
        let rows = query.query_map([], |row| {
            Ok((row.get::<_, RowId>(0)?, row.get::<_, Vec<u8>>(1)?))
        });
        let rows = rows
            .map_err(|_| Error::Io)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::Io)?;

        rows.into_iter()
            .map(|(id, blob)| Ok((id, open_row(&self.dsk, TAG_CONTACT, id, &blob)?)))
            .collect()
    }

    /// The messages of one contact, decrypted. 連絡先 1 人分のメッセージを復号して返す。
    pub fn messages(&self, contact: RowId) -> Result<Vec<Row>, Error> {
        // Ids are random, so the order of arrival is kept in `seq`.
        // 番号は乱数なので、届いた順は `seq` で保つ。
        let sql = "SELECT id, key, blob FROM messages WHERE contact = ?1 ORDER BY seq";
        let mut query = self.db.prepare(sql).map_err(|_| Error::Io)?;
        let rows = query.query_map([contact], |row| {
            Ok((
                row.get::<_, RowId>(0)?,
                row.get::<_, Vec<u8>>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        });
        let rows = rows
            .map_err(|_| Error::Io)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| Error::Io)?;

        rows.into_iter()
            .map(|(id, key, blob)| Ok((id, open_message(&self.dsk, id, &key, &blob)?)))
            .collect()
    }

    /// One named setting, if present. 名前付きの設定。なければ `None`。
    pub fn setting(&self, name: &str) -> Result<Option<Zeroizing<Vec<u8>>>, Error> {
        let sql = "SELECT blob FROM settings WHERE name = ?1";
        let blob: Option<Vec<u8>> = self
            .db
            .query_row(sql, [name], |row| row.get(0))
            .optional()
            .map_err(|_| Error::Io)?;
        let Some(blob) = blob else {
            return Ok(None);
        };

        let plain = sc_crypto::open(
            &self.dsk,
            &[&[TAG_SETTING], name.as_bytes()].concat(),
            &blob,
        );
        plain
            .map(|bytes| Some(Zeroizing::new(bytes)))
            .map_err(|_| Error::Corrupt)
    }

    /// The settings whose name starts with `prefix`, with their names.
    /// 名前が `prefix` で始まる設定と、その名前。
    pub fn settings(&self, prefix: &str) -> Result<Vec<Named>, Error> {
        let sql = "SELECT name, blob FROM settings WHERE name GLOB ?1 ORDER BY name";
        let mut query = self.db.prepare(sql).map_err(|_| Error::Io)?;
        let rows = query
            .query_map([format!("{prefix}*")], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(|_| Error::Io)?;

        let mut found = Vec::new();
        for row in rows {
            let (name, blob) = row.map_err(|_| Error::Io)?;
            let aad = [&[TAG_SETTING], name.as_bytes()].concat();
            let plain = sc_crypto::open(&self.dsk, &aad, &blob).map_err(|_| Error::Corrupt)?;
            found.push((name, Zeroizing::new(plain)));
        }

        Ok(found)
    }

    /// Bridge settings. ブリッジ設定。
    pub fn bridge(&self) -> &[u8] {
        self.boot.bridge()
    }

    /// Replaces the bridge settings. ブリッジ設定を置き換える。
    pub fn set_bridge(&mut self, bridge: &[u8]) -> Result<(), Error> {
        self.boot.set_bridge(bridge)
    }

    /// Auto-wipe period in days. 自動全削除の期限（日）。
    pub fn wipe_days(&self) -> u8 {
        self.boot.wipe_days()
    }

    /// Changes the auto-wipe period (1 to 30 days). 自動全削除の期限を変える（1〜30 日）。
    pub fn set_wipe_days(&mut self, days: u8) -> Result<(), Error> {
        self.boot.set_wipe_days(days)
    }

    /// Records a newly obtained trusted time. 新しく得た信頼できる時刻を記録する。
    pub fn record_time(&mut self, now: u64) -> Result<(), Error> {
        self.boot.record_time(now)
    }

    /// Records the time of the consensus the trusted time came from, for
    /// the rollback check of the next unlock (spec 7.6).
    /// 信頼できる時刻のもとになった合意文書の時刻を記録する。次の解錠の、巻き戻しの検査に使う。
    pub fn record_consensus(&mut self, consensus: u64) -> Result<(), Error> {
        self.boot.record_consensus(consensus)
    }

    /// Local mode: records the time of the device's own clock (spec 18.2).
    /// ローカルモード。端末の時計の時刻を記録する。
    pub fn record_local_time(&mut self, clock: u64) -> Result<(), Error> {
        self.boot.record_local_time(clock)
    }

    /// Sets or replaces the panic PIN; needs the current passcode again. A
    /// wrong one counts as at the lock screen, and the tenth erases.
    /// パニック削除 PIN を設定または置き換える。現在のパスコードをもう一度求める。誤りは
    /// 施錠の画面と同じに数え、10 回目で全て消える。
    pub fn set_panic_pin(
        &mut self,
        platform: &dyn Platform,
        pin: &[u8],
        passcode: &[u8],
        clock: u64,
    ) -> Result<(), Error> {
        self.boot.set_panic_pin(platform, pin, passcode, clock)
    }

    /// Changes the passcode; needs the current one again. Every row is
    /// encrypted anew, so the old passcode opens nothing in the current
    /// files. An older copy of the files still opens with the old passcode
    /// and this device's key: the sealed secrets S and S2 stay the same.
    /// パスコードを変える。現在のパスコードをもう一度求める。全ての行を暗号化し直すので、
    /// 今のファイルは古いパスコードでは開けない。以前のファイルの写しは、古いパスコードと
    /// この端末の鍵があれば開く（封じた秘密 S と S2 は替えない）。
    ///
    /// `panic_pin` replaces the panic PIN with the same change; one that is
    /// refused changes nothing.
    /// `panic_pin` は、同じ変更でパニック削除 PIN を置き換える。断られる PIN では何も変えない。
    pub fn change_passcode(
        &mut self,
        platform: &dyn Platform,
        old: &[u8],
        new: &[u8],
        panic_pin: Option<&[u8]>,
        clock: u64,
    ) -> Result<(), Error> {
        let keys = self
            .boot
            .begin_passcode(platform, old, new, panic_pin, clock)?;
        self.rekey(&keys.dsk)?;
        self.dsk = Secret::new(*keys.dsk.bytes());

        self.boot.finish_passcode(keys)
    }

    /// Step 2 of a passcode change: every row that the data key encrypts,
    /// in one transaction. Message bodies keep their own keys; only those
    /// keys are wrapped anew.
    /// パスコードの変更の手順 2。データ用の鍵で暗号化している全ての行を、1 つのトランザクション
    /// で書き直す。メッセージの本体は固有の鍵のままで、その鍵だけを包み直す。
    pub(crate) fn rekey(&mut self, new: &Secret) -> Result<(), Error> {
        let old = &self.dsk;
        let tx = self.db.transaction().map_err(|_| Error::Io)?;
        rekey_table(&tx, &Table::CONTACTS, old, new)?;
        rekey_table(&tx, &Table::MESSAGE_KEYS, old, new)?;
        rekey_table(&tx, &Table::SETTINGS, old, new)?;

        tx.commit().map_err(|_| Error::Io)
    }

    /// False when rows exist and the data key does not open them.
    /// 行があるのに、データ用の鍵で開けなければ偽。
    pub(crate) fn key_fits(&self) -> Result<bool, Error> {
        for table in [Table::CONTACTS, Table::MESSAGE_KEYS, Table::SETTINGS] {
            let sql = format!(
                "SELECT {}, {} FROM {} LIMIT 1",
                table.id, table.blob, table.name
            );
            let row = self
                .db
                .query_row(&sql, [], |row| {
                    Ok((table.aad_of(row)?, row.get::<_, Vec<u8>>(1)?))
                })
                .optional()
                .map_err(|_| Error::Io)?;
            if let Some((aad, blob)) = row {
                return Ok(sc_crypto::open(&self.dsk, &aad, &blob).is_ok());
            }
        }

        Ok(true)
    }

    pub(crate) fn settle_passcode(&mut self, slot: Slot) -> Result<(), Error> {
        self.boot.settle(slot)
    }

    /// Erases everything (spec 7.4). 全て消去する（仕様 7.4）。
    pub fn wipe(self, platform: &dyn Platform) {
        let dir = self.boot.dir().to_path_buf();
        drop(self.db);
        boot::wipe(platform, &dir);
    }
}

impl Batch<'_> {
    /// Inserts or replaces a contact. 連絡先を追加または置き換える。
    pub fn put_contact(&self, id: RowId, plain: &[u8]) -> Result<(), Error> {
        let blob = seal_row(self.dsk, TAG_CONTACT, id, plain)?;
        let sql = "INSERT INTO contacts (id, blob) VALUES (?1, ?2) ON CONFLICT (id) DO UPDATE SET blob = ?2";

        self.tx
            .execute(sql, params![id, blob])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Removes a contact and its messages. 連絡先と、そのメッセージを消す。
    pub fn delete_contact(&self, id: RowId) -> Result<(), Error> {
        self.tx
            .execute("DELETE FROM messages WHERE contact = ?1", [id])
            .map_err(|_| Error::Io)?;
        self.tx
            .execute("DELETE FROM contacts WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Inserts or replaces a message. Each message has its own key, so deleting
    /// the row removes the only key that opens it (spec 8.4).
    /// メッセージを追加または置き換える。メッセージごとに鍵を持ち、行を消すとその鍵も消える。
    pub fn put_message(&self, contact: RowId, id: RowId, plain: &[u8]) -> Result<(), Error> {
        let mut raw = [0u8; KEY_LEN];
        sc_crypto::fill(&mut raw).map_err(|_| Error::Platform)?;
        let message_key = Secret::new(raw);

        let key = seal_row(self.dsk, TAG_MESSAGE_KEY, id, message_key.bytes())?;
        let blob = seal_row(&message_key, TAG_MESSAGE, id, plain)?;
        let sql = "INSERT INTO messages (id, contact, key, blob) VALUES (?1, ?2, ?3, ?4)
                   ON CONFLICT (id) DO UPDATE SET key = ?3, blob = ?4";

        self.tx
            .execute(sql, params![id, contact, key, blob])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Removes one message. メッセージを 1 つ消す。
    pub fn delete_message(&self, id: RowId) -> Result<(), Error> {
        self.tx
            .execute("DELETE FROM messages WHERE id = ?1", [id])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Inserts or replaces a named setting. 名前付きの設定を追加または置き換える。
    pub fn put_setting(&self, name: &str, plain: &[u8]) -> Result<(), Error> {
        let aad = [&[TAG_SETTING], name.as_bytes()].concat();
        let blob = sc_crypto::seal(self.dsk, &aad, plain).map_err(|_| Error::Platform)?;
        let sql = "INSERT INTO settings (name, blob) VALUES (?1, ?2) ON CONFLICT (name) DO UPDATE SET blob = ?2";

        self.tx
            .execute(sql, params![name, blob])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Removes a named setting. 名前付きの設定を消す。
    pub fn delete_setting(&self, name: &str) -> Result<(), Error> {
        self.tx
            .execute("DELETE FROM settings WHERE name = ?1", [name])
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Removes the settings whose name starts with `prefix`.
    /// 名前が `prefix` で始まる設定を消す。
    pub fn delete_settings(&self, prefix: &str) -> Result<(), Error> {
        // `GLOB` matches the case as written; `LIKE` would not.
        // `GLOB` は大文字と小文字を区別する。`LIKE` は区別しない。
        self.tx
            .execute(
                "DELETE FROM settings WHERE name GLOB ?1",
                [format!("{prefix}*")],
            )
            .map(|_| ())
            .map_err(|_| Error::Io)
    }

    /// Makes the writes durable. 書き込みを確定する。
    pub fn commit(self) -> Result<(), Error> {
        self.tx.commit().map_err(|_| Error::Io)
    }
}

/// A table whose rows the data key encrypts directly, and how each row is
/// bound to its place.
/// データ用の鍵で直接暗号化している表と、行をその場所に結び付ける方法。
struct Table {
    name: &'static str,
    id: &'static str,
    blob: &'static str,
    tag: u8,
}

impl Table {
    const CONTACTS: Self = Self {
        name: "contacts",
        id: "id",
        blob: "blob",
        tag: TAG_CONTACT,
    };
    const MESSAGE_KEYS: Self = Self {
        name: "messages",
        id: "id",
        blob: "key",
        tag: TAG_MESSAGE_KEY,
    };
    const SETTINGS: Self = Self {
        name: "settings",
        id: "name",
        blob: "blob",
        tag: TAG_SETTING,
    };

    /// The associated data of a row, from its first column: a number, or a
    /// setting's name.
    /// 行の付加データ。1 列目（番号、または設定の名前）から作る。
    fn aad_of(&self, row: &rusqlite::Row<'_>) -> rusqlite::Result<Vec<u8>> {
        if self.tag == TAG_SETTING {
            let name: String = row.get(0)?;
            return Ok([&[TAG_SETTING], name.as_bytes()].concat());
        }
        let id: RowId = row.get(0)?;

        Ok(row_aad(self.tag, id).to_vec())
    }
}

fn rekey_table(
    tx: &Transaction<'_>,
    table: &Table,
    old: &Secret,
    new: &Secret,
) -> Result<(), Error> {
    let select = format!(
        "SELECT {}, {}, rowid FROM {}",
        table.id, table.blob, table.name
    );
    let update = format!(
        "UPDATE {} SET {} = ?1 WHERE rowid = ?2",
        table.name, table.blob
    );
    let mut query = tx.prepare(&select).map_err(|_| Error::Io)?;
    let rows = query.query_map([], |row| {
        Ok((
            table.aad_of(row)?,
            row.get::<_, Vec<u8>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    });
    let rows = rows
        .map_err(|_| Error::Io)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| Error::Io)?;

    for (aad, blob, rowid) in rows {
        let plain = Zeroizing::new(sc_crypto::open(old, &aad, &blob).map_err(|_| Error::Corrupt)?);
        let sealed = sc_crypto::seal(new, &aad, &plain).map_err(|_| Error::Platform)?;
        tx.execute(&update, params![sealed, rowid])
            .map_err(|_| Error::Io)?;
    }

    Ok(())
}

fn row_aad(tag: u8, id: RowId) -> [u8; 9] {
    let mut aad = [tag; 9];
    aad[1..].copy_from_slice(&id.to_be_bytes());

    aad
}

fn seal_row(key: &Secret, tag: u8, id: RowId, plain: &[u8]) -> Result<Vec<u8>, Error> {
    sc_crypto::seal(key, &row_aad(tag, id), plain).map_err(|_| Error::Platform)
}

fn open_row(key: &Secret, tag: u8, id: RowId, blob: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    sc_crypto::open(key, &row_aad(tag, id), blob)
        .map(Zeroizing::new)
        .map_err(|_| Error::Corrupt)
}

fn open_message(
    dsk: &Secret,
    id: RowId,
    key: &[u8],
    blob: &[u8],
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let raw = open_row(dsk, TAG_MESSAGE_KEY, id, key)?;
    let bytes: [u8; KEY_LEN] = raw.as_slice().try_into().map_err(|_| Error::Corrupt)?;

    open_row(&Secret::new(bytes), TAG_MESSAGE, id, blob)
}
