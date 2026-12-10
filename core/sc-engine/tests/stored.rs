//! What a released version stored must stay readable. Each folder under
//! `tests/fixtures` was written once by that version (`src/core/sample.rs`
//! says what is in it); the current code reads a copy of it here.
//! 公開した版が保存したものは、読め続けなければならない。`tests/fixtures` の各フォルダーは、
//! その版が 1 回だけ書いたもの（中身は `src/core/sample.rs` を参照）。ここでは、今のコードが
//! その写しを読む。

use std::cell::Cell;
use std::fs;
use std::path::{Path, PathBuf};

use sc_crypto::Secret;
use sc_engine::ChatKind::{Image, Text, Voice};
use sc_engine::MessageState::{Delivered, Read, Seen, Sent, Unread, Waiting};
use sc_engine::{
    ChatKind, ChatMessage, ContactInfo, Core, GroupInfo, GroupState, MessageState, Notice,
    READ_TTL_SECS, Receipts, SendTiming, UNREAD_TTL_SECS, Verify,
};
use sc_mailbox::Standing;
use sc_proto::MailboxKind;
use sc_store::{Platform, PlatformError, TorTime};

// What the v0_1 sample was written with. v0_1 の見本を書いたときの値。
const V0_1: &str = "v0_1";
const NOW: u64 = 1_800_000_000;
const PASSCODE: &[u8] = b"24681357";
const PANIC_PIN: &[u8] = b"97531086";
const HARDWARE_KEY: [u8; 32] = [0x5c; 32];
const OPERATOR_SK: [u8; 32] = [0x21; 32];
const WIPE_DAYS: u8 = 14;
const DELAY_SECS: u32 = 600;
const BRIDGE: &[u8] = b"obfs4 192.0.2.1:443 0123456789ABCDEF0123456789ABCDEF01234567 \
cert=c2FtcGxlIG9ubHksIG5vdCBhIHJlYWwgYnJpZGdl iat-mode=0";
const PICTURE: [u8; 300] = [0xa5; 300];
const VOICE: [u8; 200] = [0x3c; 200];
const VOICE_SECS: u16 = 3;
const DESCRIPTOR: [u8; 48] = [0xd5; 48];
const INVITE_ENDS: u64 = NOW + 48 * 3600;
// A media message waiting to leave is padded to more than this.
// 送出待ちのメディアは、これより大きく詰めてある。
const MEDIA_MIN: usize = 60_000;

/// The keystore the samples were written with: its hardware key is fixed.
/// 見本を書いたときの鍵保管庫。ハードウェアの鍵は固定。
#[derive(Default)]
struct Hardware {
    destroyed: Cell<bool>,
}

impl Platform for Hardware {
    fn seal(&self, plain: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::seal(&Secret::new(HARDWARE_KEY), b"hwk", plain).map_err(|_| PlatformError)
    }

    fn unseal(&self, sealed: &[u8]) -> Result<Vec<u8>, PlatformError> {
        sc_crypto::open(&Secret::new(HARDWARE_KEY), b"hwk", sealed).map_err(|_| PlatformError)
    }

    fn fail_count(&self) -> Result<u32, PlatformError> {
        Ok(0)
    }

    fn set_fail_count(&self, _: u32) -> Result<(), PlatformError> {
        Ok(())
    }

    fn destroy(&self) -> Result<(), PlatformError> {
        self.destroyed.set(true);

        Ok(())
    }
}

fn sample(version: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(version)
}

/// Opening writes, so a sample is only ever opened as a copy.
/// 開くと書き込むので、見本は必ず写しを開く。
fn copy_of(version: &str) -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    for file in fs::read_dir(sample(version).join("store")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), copy.path().join(file.file_name())).unwrap();
    }

    copy
}

/// A message that reaches the owner only after the sample was taken.
/// 見本を取った後で、持ち主に届くメッセージ。
fn arriving(version: &str, from: &str) -> Vec<u8> {
    fs::read(sample(version).join("arriving").join(from)).unwrap()
}

struct Opened {
    core: Core,
    _copy: tempfile::TempDir,
}

fn open(version: &str) -> Opened {
    let copy = copy_of(version);
    let hardware = Hardware::default();
    let entered = sc_store::enter(&hardware, copy.path(), PASSCODE, NOW).unwrap();
    let store = entered.open(&hardware, TorTime::at(NOW)).unwrap();
    let mut core = Core::new(store).unwrap();
    // The sample's list of mailboxes is signed with a key made up for it.
    // 見本の預かり役の一覧は、見本用の鍵で署名してある。
    core.trust_operator_key(sc_crypto::sign_public(&OPERATOR_SK));

    Opened { core, _copy: copy }
}

fn contact(core: &Core, label: &str) -> ContactInfo {
    let contacts = core.contacts().unwrap();
    let mut named = contacts
        .into_iter()
        .filter(|contact| contact.label == label);

    named.next().unwrap()
}

#[derive(Debug, PartialEq)]
enum Way {
    Out,
    In,
}

type Line<'a> = (Way, &'a str, MessageState, ChatKind);

fn line(message: &ChatMessage) -> Line<'_> {
    let way = if message.outgoing { Way::Out } else { Way::In };

    (way, message.text.as_str(), message.state, message.kind)
}

fn lines(messages: &[ChatMessage]) -> Vec<Line<'_>> {
    messages.iter().map(line).collect()
}

/// A group's state, and how many others, reachable others and unread lines
/// it has.
/// グループの状態と、他の参加者、届く参加者、未読の行の数。
fn standing(group: &GroupInfo) -> (GroupState, [usize; 3]) {
    let counts = [group.others.into(), group.reachable.into(), group.unread];

    (group.state, counts)
}

#[test]
fn v0_1_contacts() {
    let sample = open(V0_1);
    let core = &sample.core;
    assert_eq!(core.contacts().unwrap().len(), 5);

    let bravo = contact(core, "bravo");
    assert_eq!((bravo.verify, bravo.unread), (Verify::InPerson, 2));
    assert!(bravo.can_send && bravo.sas_ready && !bravo.receive_broken);
    // Its app is newer than the one that wrote the sample.
    // 相手のアプリは、見本を書いたアプリより新しい。
    assert!(bravo.peer_newer && !contact(core, "charlie").peer_newer);

    // The owner answered echo and has not heard from it: what it has for
    // echo is held back.
    // 持ち主は echo に応答した側で、まだ何も受け取っていない。echo 宛ては、待たせている。
    let echo = contact(core, "echo");
    assert!(!echo.can_send && core.owes(echo.id) && core.queued(echo.id).is_empty());
    let golf = contact(core, "golf");
    assert_eq!((golf.verify, golf.sas_ready), (Verify::Introduced, false));
    let hotel = contact(core, "hotel");
    assert_eq!((hotel.verify, hotel.receive_broken), (Verify::Remote, true));
}

#[test]
fn v0_1_links() {
    let sample = open(V0_1);
    let core = &sample.core;
    let (bravo, echo) = (contact(core, "bravo").id, contact(core, "echo").id);

    let link = core.link_info(bravo).unwrap();
    assert!(link.dials && link.peer_onion.ends_with(".onion"));
    let kept = |carried: &sc_tor::Carried| (carried.name.clone(), carried.bytes.clone());
    let carried: Vec<_> = link.carried.iter().map(kept).collect();
    assert_eq!(carried, [("sample".to_owned(), vec![7; 40])]);
    assert!(!core.link_info(echo).unwrap().dials);

    // bravo told the owner of its two mailboxes; echo has none.
    // bravo は、自分の預かり役 2 つを持ち主に伝えた。echo には、ない。
    let (targets, _, _) = core.deposit_targets(bravo, NOW).unwrap();
    let kinds: Vec<_> = targets.iter().map(|(mailbox, _)| mailbox.kind).collect();
    assert_eq!(kinds, [MailboxKind::Own, MailboxKind::Public]);
    assert!(core.deposit_targets(echo, NOW).unwrap().0.is_empty());
}

#[test]
fn v0_1_direct_lines() {
    let sample = open(V0_1);
    let core = &sample.core;
    let (bravo, charlie) = (contact(core, "bravo").id, contact(core, "charlie").id);

    let messages = core.messages(bravo).unwrap();
    let with_bravo = [
        (Way::Out, "read by bravo", Read, Text),
        (Way::In, "seen by alpha", Seen, Text),
        (Way::Out, "delivered to bravo", Delivered, Text),
        (Way::Out, "", Delivered, Voice),
        (Way::In, "unread from bravo", Unread, Text),
        (Way::In, "", Unread, Image),
        (Way::Out, "sent to bravo", Sent, Text),
    ];
    assert_eq!(lines(&messages), with_bravo);
    assert!(messages.iter().all(|message| message.at == NOW));
    // The time of reading is stored: a line that was read goes sooner.
    // 読んだ時刻を保存している。読んだ行は、早く消える。
    assert_eq!(messages[0].erase_at, NOW + READ_TTL_SECS);
    assert_eq!(messages[2].erase_at, NOW + UNREAD_TTL_SECS);

    let waiting = core.messages(charlie).unwrap();
    let with_charlie = [
        (Way::Out, "waiting for charlie", Waiting, Text),
        (Way::Out, "", Waiting, Voice),
        (Way::Out, "by hand", Waiting, Text),
    ];
    assert_eq!(lines(&waiting), with_charlie);
    let leaves = core.leaves_at(&waiting[0].id);
    assert_eq!(leaves, Some(NOW + u64::from(DELAY_SECS)));
}

/// What waits for charlie is kept apart: the owner's own lines, and what the
/// app sends on its own.
/// charlie 宛てに待っているものは、区別して保存してある。持ち主が書いた行と、アプリが自分で
/// 送るもの。
#[test]
fn v0_1_unsent() {
    let mut sample = open(V0_1);
    let core = &mut sample.core;
    let charlie = contact(core, "charlie").id;
    let own = core.groups().unwrap()[0].chat;
    assert!(core.unsent());

    let mut lines = core.messages(charlie).unwrap();
    lines.extend(core.messages(own).unwrap());
    for line in lines.iter().filter(|line| line.state == Waiting) {
        core.mark_sent(charlie, &line.id).unwrap();
    }
    assert!(core.owes(charlie) && !core.unsent());
}

#[test]
fn v0_1_media() {
    let sample = open(V0_1);
    let core = &sample.core;
    let (bravo, charlie) = (contact(core, "bravo").id, contact(core, "charlie").id);
    let messages = core.messages(bravo).unwrap();
    let (voice, picture) = (&messages[3], &messages[5]);

    assert_eq!(core.media(bravo, &voice.id).unwrap(), VOICE);
    assert_eq!((voice.media_bytes, voice.seconds), (200, VOICE_SECS));
    assert_eq!(core.media(bravo, &picture.id).unwrap(), PICTURE);
    assert_eq!(picture.media_bytes, 300);

    // What waits for charlie: seven short ciphertexts kept with the contact,
    // and the voice message in a row of its own.
    // charlie 宛ての送出待ち。連絡先と一緒に置いた短い暗号文 7 つと、専用の行に置いた
    // 音声メッセージ。
    let size = |id| core.outgoing(charlie, id).unwrap().ciphertext.len();
    let queued = core.queued(charlie);
    let sizes: Vec<usize> = queued.iter().map(size).collect();
    assert_eq!(sizes.len(), 8);
    assert_eq!(sizes.iter().filter(|size| **size > MEDIA_MIN).count(), 1);
}

#[test]
fn v0_1_groups() {
    let sample = open(V0_1);
    let core = &sample.core;
    let bravo = contact(core, "bravo").id;

    let groups = core.groups().unwrap();
    let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["own group", "joined group", "asked group"]);
    let [own, joined, asked] = &groups[..] else {
        panic!("three groups");
    };
    assert_eq!(standing(own), (GroupState::Joined, [2, 2, 1]));
    assert_eq!(standing(joined), (GroupState::Joined, [2, 1, 2]));
    assert_eq!(standing(asked), (GroupState::Invited, [2, 1, 0]));
    assert!(own.mine && !joined.mine && !asked.mine);

    // A line for two receivers: bravo has it, charlie does not.
    // 受け手 2 人の行。bravo には届き、charlie には届いていない。
    let in_own = core.messages(own.chat).unwrap();
    let stored = [
        (Way::Out, "to both", Waiting, Text),
        (Way::In, "from bravo", Unread, Text),
    ];
    assert_eq!(lines(&in_own), stored);
    assert_eq!(in_own[0].reached, (1, 2));
    let members = core.group_members(own.chat).unwrap();
    let writer = members.iter().find(|member| member.contact == Some(bravo));
    assert_eq!(in_own[1].member, writer.map(|member| member.id));

    // Someone the owner does not know came into the group it had joined.
    // 持ち主が参加した後で、持ち主の知らない相手が加わった。
    let in_joined = core.messages(joined.chat).unwrap();
    let members = core.group_members(joined.chat).unwrap();
    assert_eq!(in_joined[1].notice, Some(Notice::Added));
    assert_eq!(in_joined[1].member, Some(members[2].id));
    assert_eq!(members[2].contact, None);
}

#[test]
fn v0_1_pending() {
    let sample = open(V0_1);
    let core = &sample.core;
    let bravo = contact(core, "bravo").id;

    let invites = core.invites().unwrap();
    assert_eq!(invites.len(), 1);
    assert_eq!(invites[0].digits.len(), 6);
    assert_eq!(invites[0].expires, INVITE_ENDS);

    // Two came with groups, one was bravo's own idea.
    // 2 つはグループに伴うもの。1 つは bravo 自身による紹介。
    let offers = core.intro_offers();
    let notes: Vec<&str> = offers.iter().map(|offer| offer.note.as_str()).collect();
    assert_eq!(notes, ["asked group", "joined group", "meet delta"]);
    assert!(offers.iter().all(|offer| offer.from == bravo));
}

#[test]
fn v0_1_mailboxes() {
    let mut sample = open(V0_1);
    let core = &mut sample.core;

    let list = core.mailbox_list();
    let labels: Vec<&str> = list.iter().map(|own| own.label.as_str()).collect();
    let kinds: Vec<MailboxKind> = list.iter().map(|own| own.kind).collect();
    assert_eq!(labels, ["home", "public"]);
    assert_eq!(kinds, [MailboxKind::Own, MailboxKind::Public]);
    assert!(list.iter().all(|own| own.onion.ends_with(".onion")));
    assert_eq!(core.descriptor(&list[1].onion), Some(DESCRIPTOR.to_vec()));

    // A contact was deleted: its key and its boxes are still to be taken
    // back from the mailboxes.
    // 連絡先を 1 人削除した。その鍵と箱は、まだ預かり役から取り消していない。
    let home = core.registration(0, NOW).unwrap();
    assert_eq!(home.retired.len(), 1);
    assert!(!home.boxes.is_empty() && !home.keys.is_empty());
    let public = core.registration(1, NOW).unwrap();
    assert!(!public.boxes.is_empty() && !public.dropped.is_empty());

    let official = core.official_mailboxes();
    let standings: Vec<_> = official.iter().map(|listed| listed.standing).collect();
    assert_eq!(standings, [Standing::Open, Standing::Closing]);
}

#[test]
fn v0_1_settings() {
    let mut sample = open(V0_1);
    let core = &mut sample.core;

    assert_eq!(core.receipts(), Receipts::Withheld);
    assert_eq!(core.send_timing(), SendTiming::Within(DELAY_SECS));
    let store = core.store_mut();
    assert_eq!((store.wipe_days(), store.bridge()), (WIPE_DAYS, BRIDGE));

    // The clock the store last saw. 保存が最後に見た時刻。
    let copy = copy_of(V0_1);
    let entered = sc_store::enter(&Hardware::default(), copy.path(), PASSCODE, NOW);
    assert_eq!(entered.unwrap().last_time(), NOW);
}

#[test]
fn v0_1_local_mode() {
    let mut sample = open(V0_1);
    let core = &mut sample.core;
    let charlie = contact(core, "charlie").id;

    // The device carries one envelope of its own. Another device takes it:
    // the message in it counts as sent.
    // 端末は、自分の封筒を 1 つ運んでいる。他の端末に渡ると、中のメッセージは送出済みになる。
    let kept = core.local_kept().unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!(core.local_handed(&kept[0].id).unwrap(), Some(charlie));
    let messages = core.messages(charlie).unwrap();
    assert_eq!(lines(&messages)[2], (Way::Out, "by hand", Sent, Text));
}

#[test]
fn v0_1_panic_pin_wipes() {
    let copy = copy_of(V0_1);
    let hardware = Hardware::default();

    let entered = sc_store::enter(&hardware, copy.path(), PANIC_PIN, NOW);

    assert!(matches!(entered, Err(sc_store::Error::Wiped)));
    assert!(hardware.destroyed.get() && !copy.path().exists());
}

/// The stored keys still work: what comes after the sample is read, and the
/// owner can write.
/// 保存した鍵が、まだ使える。見本の後に届いたものを読め、持ち主から送れる。
#[test]
fn v0_1_keys_still_work() {
    let mut sample = open(V0_1);
    let core = &mut sample.core;
    let (bravo, echo) = (contact(core, "bravo").id, contact(core, "echo").id);

    // A later message of bravo's came first: the key of this one was set
    // aside.
    // bravo の後の 1 通が、先に届いていた。この 1 通の鍵は、取り置いてある。
    let changes = core.receive(bravo, &arriving(V0_1, "bravo"), NOW).unwrap();
    assert_eq!(changes.chats, [bravo]);
    let messages = core.messages(bravo).unwrap();
    let last = (Way::In, "after the sample", Unread, Text);
    assert_eq!(lines(&messages).last(), Some(&last));

    // echo's first message lets out what the owner held back for it.
    // echo の最初の 1 通で、持ち主が待たせていたものを送れるようになる。
    core.receive(echo, &arriving(V0_1, "echo"), NOW).unwrap();
    assert!(contact(core, "echo").can_send && !core.queued(echo).is_empty());

    let sent = core.send_text(bravo, "from this version", NOW).unwrap();
    assert!(core.outgoing(bravo, &sent).is_some());
}
