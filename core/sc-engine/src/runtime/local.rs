//! Local mode (spec 18): no Tor. What waits to leave becomes envelopes; the
//! envelopes that come in over the radio are stored, and those for our
//! contacts are read.
//! ローカルモード（仕様 18 章）。Tor を使わない。送出待ちのものを封筒にする。無線で届いた
//! 封筒を保存し、自分の連絡先宛てのものを読む。
//!
//! ```text
//!  send_text ─▶ outbox ─▶ local_turn: seal ─▶ Carrier ◀──▶ radio (the app)
//!  chat ◀─ Core::receive ◀─ Reader ◀─ local_settle ◀─ Carrier
//! ```

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use sc_local::{Envelope, Reader};

use super::{Event, Shared};
use crate::Error;
use crate::carrier::{Carrier, FileRead, MeetStep};
use crate::net::Net;
use crate::records::ContactId;

// Old envelopes and messages are looked for this often. 古い封筒とメッセージを探す間隔。
const TURN_EVERY: Duration = Duration::from_secs(30);

/// What the engine holds in local mode. ローカルモードで、窓口が持つもの。
pub(super) struct LocalSide {
    carrier: Arc<Mutex<Carrier>>,
    reader: Mutex<Reader<ContactId>>,
    /// A message could not be stored after its envelopes were read.
    /// 封筒を読んだ後で、メッセージを保存できなかった。
    reread: AtomicBool,
}

impl LocalSide {
    pub(super) fn new(carrier: Arc<Mutex<Carrier>>) -> Self {
        Self {
            carrier,
            reader: Mutex::new(Reader::default()),
            reread: AtomicBool::new(false),
        }
    }

    fn carrier(&self) -> MutexGuard<'_, Carrier> {
        self.carrier
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn reader(&self) -> MutexGuard<'_, Reader<ContactId>> {
        self.reader
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }
}

impl<N: Net> Shared<N> {
    // After a restart nothing remembers which envelopes were read: all are
    // read again, and the ratchet refuses what it has seen.
    // 再起動の後は、どの封筒を読んだかを覚えていない。全てを読み直す。既に見たものは、
    // ラチェットが断る。
    fn local_start(&self) {
        let Some(local) = &self.local else {
            return;
        };
        match self.core().local_kept() {
            Ok(kept) => local.carrier().load(kept),
            Err(error) => log::info!("local: stored envelopes not read: {error}"),
        }
        self.local_contacts(local);
        let held = local.carrier().envelopes();
        self.local_read(local, &held);
        self.local_settle();
    }

    fn local_contacts(&self, local: &LocalSide) {
        let peers = self.core().local_peers();
        local.reader().set_contacts(peers, self.net.now());
    }

    /// One turn: what waits becomes envelopes, what is old goes.
    /// 1 回分の処理。待っているものを封筒にし、古いものを消す。
    fn local_turn(&self) {
        let Some(local) = &self.local else {
            return;
        };
        let now = self.net.now();
        self.local_contacts(local);

        let sealed = self.core().local_seal(now);
        let added = match sealed {
            Ok(envelopes) => local.carrier().add_sent(envelopes, now).is_ok(),
            Err(_) => false,
        };
        if !added {
            log::info!("local: waiting messages not put into envelopes");
        }
        local.carrier().expire(now);

        let erased = self.core().tick(now);
        for chat in erased.unwrap_or_default() {
            self.emit(Event::Chat(chat));
        }
        self.local_settle();
    }

    /// Stores what the carrier changed and reads what came in.
    /// 運び役が変えたものを保存し、届いたものを読む。
    pub(super) fn local_settle(&self) {
        let Some(local) = &self.local else {
            return;
        };
        {
            let reader = local.reader();
            local.carrier().claim(&|tag| reader.owns(tag));
        }
        let unsaved = local.carrier().drain();

        // Not stored: not read either. Counted as read, an envelope would
        // not be read again when there is room, and a restart loses it.
        // 保存できなければ、読みもしない。読んだことにすると、空きができても読み直さず、
        // 再起動で失う。
        let kept = self.core().local_keep(&unsaved.stored, &unsaved.removed);
        if let Err(error) = kept {
            log::info!("local: envelopes not stored: {error}");
            local.carrier().put_back(unsaved);
            return;
        }

        let mut sent_to = BTreeSet::new();
        {
            let mut core = self.core();
            for id in &unsaved.handed {
                sent_to.extend(core.local_handed(id).ok().flatten());
            }
            for id in &unsaved.removed {
                let _ = core.local_lost(id);
            }
        }
        for contact in sent_to {
            self.emit(Event::Chat(contact));
        }

        let came: Vec<Envelope> = unsaved
            .stored
            .into_iter()
            .map(|kept| kept.envelope)
            .collect();
        self.local_read(local, &came);
        self.local_reread(local);
    }

    /// Reads every held envelope again when a message could not be stored.
    /// メッセージを保存できなかったときに、持っている封筒を全て読み直す。
    fn local_reread(&self, local: &LocalSide) {
        if !local.reread.swap(false, Ordering::Relaxed) {
            return;
        }
        local.reader().forget_read();
        let held = local.carrier().envelopes();
        self.local_read(local, &held);
    }

    fn local_read(&self, local: &LocalSide, envelopes: &[Envelope]) {
        let now = self.net.now();
        local.reader().refresh(now);
        for envelope in envelopes {
            let whole = local.reader().read(envelope);
            let Some(whole) = whole else {
                continue;
            };
            let received = self.core().receive(whole.contact, &whole.message, now);
            match received {
                Ok(changes) => self.announce(&changes),
                // The reader counts its envelopes as read: read them again
                // at the next turn.
                // 読み取りは、その封筒を読んだことにしている。次の回に読み直す。
                Err(error) => {
                    log::info!("local: message not taken: {error}");
                    local.reread.store(true, Ordering::Relaxed);
                }
            }
        }
    }

    /// A packet of meeting `id` came over the radio. 出会い `id` の包みが、無線で届いた。
    pub(super) fn local_packet(&self, id: u64, packet: &[u8]) -> Result<MeetStep, Error> {
        let local = self.local.as_ref().ok_or(Error::Mode)?;
        let now = self.net.now();
        let step = {
            let reader = local.reader();
            let owns = |tag: &[u8]| reader.owns(tag);
            local.carrier().meet_packet(id, packet, &owns, now)
        };
        self.local_settle();

        step.map_err(|_| Error::Invalid)
    }

    /// Reads a file of envelopes (spec 19). 封筒のファイルを読む。
    pub(super) fn local_import(&self, bytes: &[u8]) -> Result<FileRead, Error> {
        let local = self.local.as_ref().ok_or(Error::Mode)?;
        let now = self.net.now();
        let read = {
            let reader = local.reader();
            let owns = |tag: &[u8]| reader.owns(tag);
            local.carrier().import(bytes, &owns, now)
        };
        self.local_settle();

        // A file a newer version wrote is told apart: the app asks for an
        // update (spec 10).
        // 新しい版が書いたファイルは、区別して返す。アプリは更新を促す（仕様 10）。
        read.map_err(|error| match error {
            sc_local::Error::Newer => Error::Newer,
            _ => Error::Invalid,
        })
    }
}

/// Runs local mode until the engine stops. 窓口が止まるまで、ローカルモードを動かす。
pub(super) async fn local_loop<N: Net>(shared: Arc<Shared<N>>) {
    shared.local_start();
    let mut roster = shared.roster.subscribe();
    loop {
        tokio::select! {
            () = shared.queued.notified() => {}
            _ = roster.changed() => {}
            () = tokio::time::sleep(TURN_EVERY) => {}
        }
        shared.local_turn();
    }
}
