//! Introductions: a contact both sides have brings them together (spec 14.4).
//! 紹介。双方が登録している連絡先が、2 人を引き合わせる（仕様 14.4）。
//!
//! ```text
//!  C ── Offer ─▶ A, B          A, B ── Accept(bundle) ─▶ C
//!  C ── Forward(other's bundle) ─▶ A, B
//!  A, B ── Kem(ct for the other) ─▶ C ── Kem ─▶ the other
//!  A, B: K1 = X25519, K2 = both ML-KEM secrets, CRS, then the emoji steps
//! ```
//!
//! C carries every step, the ciphertexts too: before their secret exists the
//! two have no way to each other. C cannot open the ciphertexts. C could
//! swap the bundles, so the contact stays "not compared" until the two
//! compare emoji face to face.
//! 全ての手順を C が運ぶ。暗号文も同じ。CRS ができる前は、2 人の間に通り道がないため。
//! C は暗号文を開けない。束はすり替えられるので、2 人が対面で絵記号を照合するまで、
//! 「未照合」のままにする。

use minicbor::bytes::ByteVec;
use sc_crypto::{DhSecret, KEM_SEED_LEN, Label, Secret};
use sc_kx::Outcome;
use sc_proto::{
    Body, GroupSeat, Intro, IntroBundle, IntroId, KNOWN_TAG_LEN, SAS_NONCE_LEN, SasStep,
};
use sc_tor::{AuthKey, OnionKey};
use zeroize::Zeroizing;

use super::enroll::Joining;
use super::{
    Changes, Core, FreshKeys, INTROS_SETTING, clipped, control, queue, random_bytes, shuffle,
};
use crate::Error;
use crate::records::{
    Accepted, ContactId, IntroPart, IntroRecord, Introducing, Offer, SasPrep, Side, Verify,
};

// The list of tags is filled up to one of these sizes, so that it does not
// tell how many contacts the sender has.
// 目印の一覧は、このどれかの数まで埋める。送り手の連絡先の数が分からないようにする。
const KNOWN_SIZES: [usize; 4] = [32, 64, 128, 256];
const RELAYS_PER_INTRO: u8 = 2;
/// Introductions one contact may leave unanswered, and all contacts
/// together; a further one is dropped (provisional). One group of 12 brings
/// 10 from its creator.
/// 連絡先 1 人が、答えのないまま残せる紹介の数と、全員の合計。超えた分は捨てる（暫定）。
/// 12 人のグループ 1 つで、作成者から 10 件届く。
pub const OFFERS_PER_CONTACT: usize = 32;
/// See [`OFFERS_PER_CONTACT`]. [`OFFERS_PER_CONTACT`] を参照。
pub const OFFERS_MAX: usize = 128;
/// Bytes of an introduction's note that are kept (provisional).
/// 紹介に添えた言葉のうち、残すバイト数（暫定）。
pub const INTRO_NOTE_MAX_BYTES: usize = 300;

/// An introduction waiting for the user's answer. 利用者の答えを待っている紹介。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferInfo {
    /// Names the introduction. 紹介の番号。
    pub id: IntroId,
    /// The contact who introduces. 紹介する連絡先。
    pub from: ContactId,
    /// A word from the introducer. 紹介者のひとこと。
    pub note: String,
}

/// What the two sides of an introduction say to a member seat.
/// 紹介の双方に伝える、グループのメンバー番号。
#[derive(Default)]
pub(super) struct Seats {
    /// Told to the first contact: who the second is. 1 人目に伝える、2 人目のメンバー番号。
    pub for_first: Option<GroupSeat>,
    /// Told to the second contact: who the first is. 2 人目に伝える、1 人目のメンバー番号。
    pub for_second: Option<GroupSeat>,
}

impl Core {
    /// Offers two of my contacts to each other. 自分の連絡先の 2 人を引き合わせる。
    pub fn introduce(
        &mut self,
        first: ContactId,
        second: ContactId,
        note: &str,
        now: u64,
    ) -> Result<IntroId, Error> {
        self.whole(|core| core.introduce_steps(first, second, note, now))
    }

    fn introduce_steps(
        &mut self,
        first: ContactId,
        second: ContactId,
        note: &str,
        now: u64,
    ) -> Result<IntroId, Error> {
        self.offer_pair(first, second, note, Seats::default(), now)
    }

    pub(super) fn offer_pair(
        &mut self,
        first: ContactId,
        second: ContactId,
        note: &str,
        seats: Seats,
        now: u64,
    ) -> Result<IntroId, Error> {
        if first == second {
            return Err(Error::Invalid);
        }
        let intro_id: IntroId = random_bytes()?;
        for (contact, seat) in [(first, seats.for_first), (second, seats.for_second)] {
            let offer = Intro::Offer {
                intro_id,
                note: note.to_owned(),
                seat,
            };
            self.send_control(contact, Body::Intro(offer))?;
        }

        let part = IntroPart::Introducer(Introducing {
            first,
            second,
            from_first: None,
            from_second: None,
            forwarded: false,
            relayed: 0,
        });
        self.intros.push(IntroRecord {
            intro_id,
            created: now,
            part,
        });
        self.save_intros()?;

        Ok(intro_id)
    }

    /// The introductions the user has not answered. 利用者がまだ答えていない紹介。
    pub fn intro_offers(&self) -> Vec<OfferInfo> {
        let offers = self.intros.iter().filter_map(|intro| match &intro.part {
            IntroPart::Offered(offer) => Some(OfferInfo {
                id: intro.intro_id,
                from: offer.from,
                note: offer.note.clone(),
            }),
            _ => None,
        });

        offers.collect()
    }

    /// The user agrees to be introduced and names the contact to come.
    /// 利用者が紹介を承諾し、これからできる連絡先に名前を付ける。
    pub fn intro_accept(&mut self, intro_id: &IntroId, label: &str) -> Result<(), Error> {
        self.whole(|core| core.intro_accept_steps(intro_id, label))
    }

    fn intro_accept_steps(&mut self, intro_id: &IntroId, label: &str) -> Result<(), Error> {
        let position = self.intro_position(intro_id)?;
        let IntroPart::Offered(offer) = &self.intros[position].part else {
            return Err(Error::NotFound);
        };
        let (from, seat) = (offer.from, offer.seat.clone());

        let keys = self.fresh_keys()?;
        let dh = DhSecret::random().map_err(|_| Error::Random)?;
        let kem_seed: [u8; KEM_SEED_LEN] = random_bytes()?;
        let (_, ek) = sc_crypto::kem_from_seed(kem_seed);
        let bundle = IntroBundle {
            pk: dh.public(),
            ek: ek.to_vec(),
            contact: keys.payload(&self.mailboxes),
            known: self.known_tags(intro_id, &dh.public())?,
        };
        let accepted = Accepted {
            from,
            seat,
            label: label.to_owned(),
            dh_sk: dh.to_bytes(),
            kem_seed,
            my_onion_sk: keys.my_onion.to_bytes(),
            my_auth_sk: keys.my_auth.to_bytes(),
            deposit_sk: keys.deposit.to_bytes(),
            ratchet_sk: keys.ratchet_sk.to_bytes(),
            my_bundle: bundle.to_bytes(),
            peer_bundle: None,
            my_shared: None,
            peer_ct: None,
        };

        let accept = Intro::Accept {
            intro_id: *intro_id,
            bundle,
        };
        self.send_control(from, Body::Intro(accept))?;
        self.intros[position].part = IntroPart::Accepted(Box::new(accepted));

        self.save_intros()
    }

    /// The user declines. Nobody is told: an offer that was declined and
    /// one that was never read look the same (spec 14.4).
    /// 利用者が断る。誰にも伝えない。断った紹介と、読まれていない紹介は、区別がつかない。
    pub fn intro_decline(&mut self, intro_id: &IntroId) -> Result<(), Error> {
        self.whole(|core| core.intro_decline_steps(intro_id))
    }

    fn intro_decline_steps(&mut self, intro_id: &IntroId) -> Result<(), Error> {
        self.drop_intro(intro_id)
    }

    pub(super) fn on_intro(
        &mut self,
        contact: ContactId,
        step: Intro,
        now: u64,
    ) -> Result<Changes, Error> {
        let changes = match step {
            Intro::Offer {
                intro_id,
                note,
                seat,
            } => self.on_offer(contact, intro_id, note, seat, now),
            Intro::Accept { intro_id, bundle } => self.on_accept(contact, &intro_id, &bundle),
            Intro::Forward { intro_id, bundle } => self.on_forward(contact, &intro_id, bundle, now),
            Intro::Kem { intro_id, ct } => self.on_kem(contact, &intro_id, ct, now),
        };

        // A step that fits nothing is dropped: the sender learns nothing.
        // 当てはまらない手順は捨てる。送り手には何も伝わらない。
        match changes {
            Err(Error::NotFound | Error::Invalid) => Ok(Changes::default()),
            other => other,
        }
    }

    fn on_offer(
        &mut self,
        from: ContactId,
        intro_id: IntroId,
        note: String,
        seat: Option<GroupSeat>,
        now: u64,
    ) -> Result<Changes, Error> {
        if self.intro_position(&intro_id).is_ok() {
            return Err(Error::Invalid);
        }
        let note = clipped(note, INTRO_NOTE_MAX_BYTES);
        let offer = Offer { from, note, seat };
        let auto_label = self.seat_label(from, offer.seat.as_ref());
        // One that is answered at once does not stay. すぐに答えるものは、残らない。
        if auto_label.is_none() && self.offers_full(from) {
            return Err(Error::Invalid);
        }
        self.intros.push(IntroRecord {
            intro_id,
            created: now,
            part: IntroPart::Offered(offer),
        });
        self.save_intros()?;

        // The user already agreed to the group: its creator's introductions
        // to the other members need no second answer.
        // 利用者は、グループへの参加を承諾済み。作成者による他のメンバーへの紹介には、
        // 改めて答えなくてよい。
        if let Some(label) = auto_label {
            self.intro_accept(&intro_id, &label)?;
        }

        Ok(roster_changed())
    }

    /// Whether `from`, or everybody together, has left as many unanswered
    /// introductions as are kept.
    /// `from`、または全員の合計が、答えのない紹介を、残す数の上限まで残しているか。
    fn offers_full(&self, from: ContactId) -> bool {
        let senders = self.intros.iter().filter_map(|intro| match &intro.part {
            IntroPart::Offered(offer) => Some(offer.from),
            _ => None,
        });
        let theirs = senders.clone().filter(|sender| *sender == from).count();

        theirs >= OFFERS_PER_CONTACT || senders.count() >= OFFERS_MAX
    }

    // ---- the introducer ----

    fn on_accept(
        &mut self,
        from: ContactId,
        intro_id: &IntroId,
        bundle: &IntroBundle,
    ) -> Result<Changes, Error> {
        let position = self.intro_position(intro_id)?;
        let IntroPart::Introducer(state) = &mut self.intros[position].part else {
            return Err(Error::NotFound);
        };
        if state.forwarded {
            return Err(Error::Invalid);
        }
        let slot = match from {
            contact if contact == state.first => &mut state.from_first,
            contact if contact == state.second => &mut state.from_second,
            _ => return Err(Error::NotFound),
        };
        *slot = Some(bundle.to_bytes().into());

        let (first, second) = (state.first, state.second);
        let both = state.from_first.clone().zip(state.from_second.clone());
        let Some((from_first, from_second)) = both else {
            self.save_intros()?;
            return Ok(Changes::default());
        };

        for (to, theirs) in [(first, from_second), (second, from_first)] {
            let bundle = IntroBundle::from_bytes(&theirs).map_err(|_| Error::Invalid)?;
            let forward = Intro::Forward {
                intro_id: *intro_id,
                bundle,
            };
            self.send_control(to, Body::Intro(forward))?;
        }
        if let IntroPart::Introducer(state) = &mut self.intros[position].part {
            state.forwarded = true;
            state.from_first = None;
            state.from_second = None;
        }
        self.save_intros()?;

        Ok(queued())
    }

    fn relay_kem(
        &mut self,
        from: ContactId,
        intro_id: &IntroId,
        ct: Vec<u8>,
    ) -> Result<Changes, Error> {
        let position = self.intro_position(intro_id)?;
        let IntroPart::Introducer(state) = &mut self.intros[position].part else {
            return Err(Error::NotFound);
        };
        let to = match from {
            contact if contact == state.first => state.second,
            contact if contact == state.second => state.first,
            _ => return Err(Error::NotFound),
        };
        if !state.forwarded {
            return Err(Error::Invalid);
        }
        state.relayed += 1;
        let done = state.relayed >= RELAYS_PER_INTRO;

        let kem = Intro::Kem {
            intro_id: *intro_id,
            ct,
        };
        self.send_control(to, Body::Intro(kem))?;
        if done {
            self.intros.remove(position);
        }
        self.save_intros()?;

        Ok(queued())
    }

    // ---- the introduced sides ----

    fn on_forward(
        &mut self,
        from: ContactId,
        intro_id: &IntroId,
        bundle: IntroBundle,
        now: u64,
    ) -> Result<Changes, Error> {
        let position = self.intro_position(intro_id)?;
        let IntroPart::Accepted(state) = &self.intros[position].part else {
            return Err(Error::NotFound);
        };
        let my_pk = DhSecret::from_bytes(state.dh_sk).public();
        if state.from != from || state.peer_bundle.is_some() || bundle.pk == my_pk {
            return Err(Error::Invalid);
        }
        let seat = state.seat.clone();

        let (ct, shared) = sc_crypto::kem_encap(&bundle.ek).map_err(|_| Error::Invalid)?;
        let kem = Intro::Kem {
            intro_id: *intro_id,
            ct: ct.to_vec(),
        };

        // The two are registered already: nothing new is made. The
        // ciphertext leaves all the same, or the introducer would see who
        // knew each other; the other side drops it, as this side drops
        // theirs.
        // 2 人は既に登録済み。新しいものは作らない。暗号文は、それでも送る。送らないと、
        // 紹介者に、2 人が連絡先だと分かる。相手は、それを捨てる（こちらも、相手のものを捨てる）。
        if let Some(known) = self.known_contact(intro_id, &bundle) {
            self.intros.remove(position);
            self.save_intros()?;
            self.send_control(from, Body::Intro(kem))?;
            let noted = self.seat_taken(from, seat.as_ref(), known, now)?;
            return Ok(roster_and(noted));
        }

        let IntroPart::Accepted(state) = &mut self.intros[position].part else {
            return Err(Error::NotFound);
        };
        state.peer_bundle = Some(bundle.to_bytes().into());
        state.my_shared = Some(*shared.bytes());
        let early = state.peer_ct.take();
        self.save_intros()?;

        self.send_control(from, Body::Intro(kem))?;
        match early {
            Some(ct) => self.finish_intro(intro_id, &ct, now),
            None => Ok(queued()),
        }
    }

    fn on_kem(
        &mut self,
        from: ContactId,
        intro_id: &IntroId,
        ct: Vec<u8>,
        now: u64,
    ) -> Result<Changes, Error> {
        let position = self.intro_position(intro_id)?;
        let state = match &mut self.intros[position].part {
            IntroPart::Introducer(_) => return self.relay_kem(from, intro_id, ct),
            IntroPart::Accepted(state) => state,
            IntroPart::Offered(_) => return Err(Error::NotFound),
        };
        if state.from != from {
            return Err(Error::Invalid);
        }
        // Deposits may come in any order: the bundle is still to come.
        // 預け入れは順不同に届く。束は、これから届く。
        if state.peer_bundle.is_none() {
            state.peer_ct = Some(ByteVec::from(ct));
            self.save_intros()?;
            return Ok(Changes::default());
        }

        self.finish_intro(intro_id, &ct, now)
    }

    /// Both bundles and both ciphertexts are here: makes the contact.
    /// 双方の束と暗号文がそろった。連絡先を作る。
    fn finish_intro(
        &mut self,
        intro_id: &IntroId,
        peer_ct: &[u8],
        now: u64,
    ) -> Result<Changes, Error> {
        let position = self.intro_position(intro_id)?;
        let IntroPart::Accepted(state) = self.intros.remove(position).part else {
            return Err(Error::NotFound);
        };
        self.save_intros()?;
        let peer_bytes = state.peer_bundle.as_ref().ok_or(Error::NotFound)?;
        let peer = IntroBundle::from_bytes(peer_bytes).map_err(|_| Error::Invalid)?;
        let my_shared = Secret::new(state.my_shared.ok_or(Error::NotFound)?);

        let dh = DhSecret::from_bytes(state.dh_sk);
        let (kem, _) = sc_crypto::kem_from_seed(state.kem_seed);
        let k1 = dh.agree(&peer.pk).map_err(|_| Error::Invalid)?;
        let their_shared = sc_crypto::kem_decap(&kem, peer_ct).map_err(|_| Error::Invalid)?;

        // The side with the smaller key starts (spec 14.4).
        // 公開鍵の小さい方が、開始側。
        let starts = dh.public() < peer.pk;
        let crs = match starts {
            true => intro_root(
                intro_id,
                [&state.my_bundle, peer_bytes],
                &k1,
                [&my_shared, &their_shared],
            ),
            false => intro_root(
                intro_id,
                [peer_bytes, &state.my_bundle],
                &k1,
                [&their_shared, &my_shared],
            ),
        };

        let keys = FreshKeys {
            my_onion: OnionKey::from_bytes(state.my_onion_sk)?,
            my_auth: AuthKey::from_bytes(state.my_auth_sk),
            deposit: AuthKey::from_bytes(state.deposit_sk),
            ratchet_sk: DhSecret::from_bytes(state.ratchet_sk),
        };
        let joining = Joining {
            label: &state.label,
            side: if starts { Side::A } else { Side::B },
            verify: Verify::Introduced,
            sas: None,
        };
        let outcome = Outcome {
            crs,
            peer: peer.contact,
            sas: [0; sc_kx::SAS_SYMBOLS],
        };
        let contact = self.add_contact(joining, keys, &outcome)?;
        if starts {
            self.start_sas(contact)?;
        }
        let noted = self.seat_taken(state.from, state.seat.as_ref(), contact, now)?;

        Ok(roster_and(noted))
    }

    // ---- emoji for an introduced contact (spec 14.4) ----

    fn start_sas(&mut self, contact: ContactId) -> Result<(), Error> {
        let ra: [u8; SAS_NONCE_LEN] = random_bytes()?;
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        record.sas_prep = Some(SasPrep {
            ra: Some(ra),
            ..SasPrep::default()
        });
        let commit = sc_crypto::sha256(&[&ra]);

        self.send_control(contact, Body::Sas(SasStep::Commit(commit)))
    }

    pub(super) fn on_sas(&mut self, contact: ContactId, step: SasStep) -> Result<Changes, Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        let Some(prep) = record.sas_prep.clone() else {
            return Ok(Changes::default());
        };
        let crs = Secret::new(record.crs);

        let reply = match (step, record.side, prep) {
            // The answering side picks Rb only after the commit came.
            // 応答側は、約束が届いてから Rb を決める。
            (SasStep::Commit(commit), Side::B, SasPrep { commit: None, .. }) => {
                let rb: [u8; SAS_NONCE_LEN] = random_bytes()?;
                record.sas_prep = Some(SasPrep {
                    ra: None,
                    rb: Some(rb),
                    commit: Some(commit),
                });
                Some(SasStep::Nonce(rb))
            }
            (SasStep::Nonce(rb), Side::A, SasPrep { ra: Some(ra), .. }) => {
                record.sas = sc_kx::sas_symbols(&crs, &ra, &rb);
                record.sas_prep = None;
                Some(SasStep::Reveal(ra))
            }
            (
                SasStep::Reveal(ra),
                Side::B,
                SasPrep {
                    rb: Some(rb),
                    commit: Some(commit),
                    ..
                },
            ) if sc_crypto::sha256(&[&ra]) == commit => {
                record.sas = sc_kx::sas_symbols(&crs, &ra, &rb);
                record.sas_prep = None;
                None
            }
            // Out of order, repeated, or a reveal that breaks its commit:
            // the emoji never come, and the contact cannot be compared.
            // 順序の違い、繰り返し、約束と合わない公開。絵記号はできず、照合もできない。
            _ => return Ok(Changes::default()),
        };
        self.save_contact(contact)?;
        if let Some(step) = reply {
            self.send_control(contact, Body::Sas(step))?;
        }

        Ok(roster_changed())
    }

    // ---- helpers ----

    /// One tag per contact, bound to this introduction and to my key, so
    /// that only someone who shares a contact secret with me can tell which
    /// tag is real; then random ones up to a fixed size, in random order.
    /// 連絡先ごとの目印。この紹介と自分の鍵に結び付けるので、自分と CRS を共有する者にしか、
    /// 本物の目印は分からない。決まった数まで乱数で埋め、順不同に並べる。
    fn known_tags(
        &self,
        intro_id: &IntroId,
        my_pk: &[u8; 32],
    ) -> Result<Vec<minicbor::bytes::ByteArray<KNOWN_TAG_LEN>>, Error> {
        let mut tags: Vec<[u8; KNOWN_TAG_LEN]> = self
            .contacts
            .values()
            .map(|record| known_tag(&record.crs, intro_id, my_pk))
            .collect();
        let size = KNOWN_SIZES
            .into_iter()
            .find(|size| *size >= tags.len())
            .unwrap_or(tags.len());
        while tags.len() < size {
            tags.push(random_bytes()?);
        }
        shuffle(&mut tags)?;

        Ok(tags.into_iter().map(Into::into).collect())
    }

    /// My contact that the other side of this introduction already is.
    /// この紹介の相手に当たる、既に登録済みの連絡先。
    fn known_contact(&self, intro_id: &IntroId, peer: &IntroBundle) -> Option<ContactId> {
        self.contacts.iter().find_map(|(id, record)| {
            let tag = known_tag(&record.crs, intro_id, &peer.pk);
            let listed = peer.known.iter().any(|known| **known == tag);

            listed.then_some(*id)
        })
    }

    pub(super) fn send_control(&mut self, contact: ContactId, body: Body) -> Result<(), Error> {
        let record = self.contacts.get_mut(&contact).ok_or(Error::NotFound)?;
        queue(record, &control(body)?, self.mode.route())?;

        self.save_contact(contact)
    }

    fn intro_position(&self, intro_id: &IntroId) -> Result<usize, Error> {
        self.intros
            .iter()
            .position(|intro| intro.intro_id == *intro_id)
            .ok_or(Error::NotFound)
    }

    fn drop_intro(&mut self, intro_id: &IntroId) -> Result<(), Error> {
        let position = self.intro_position(intro_id)?;
        self.intros.remove(position);

        self.save_intros()
    }

    fn save_intros(&mut self) -> Result<(), Error> {
        let intros = self.intros.clone();

        self.save_list(INTROS_SETTING, &intros)
    }
}

fn known_tag(crs: &[u8; 32], intro_id: &IntroId, pk: &[u8; 32]) -> [u8; KNOWN_TAG_LEN] {
    let key = sc_crypto::derive(crs, Label::IntroKnown, &[intro_id, pk]);
    let mut tag = [0u8; KNOWN_TAG_LEN];
    tag.copy_from_slice(&key.bytes()[..KNOWN_TAG_LEN]);

    tag
}

/// `CRS = HKDF(TH, K1 || K2, "SC1 contact root intro")`. TH covers the
/// introduction and both bundles, the starting side's first; K2 is both
/// ML-KEM secrets in the same order. Swapped bundles give the two sides
/// different secrets.
/// TH は、紹介の番号と双方の束（開始側が先）。K2 は、双方の ML-KEM の共有鍵を同じ順に
/// 並べたもの。束がすり替えられると、2 人の CRS は一致しない。
fn intro_root(
    intro_id: &IntroId,
    bundles: [&[u8]; 2],
    k1: &Secret,
    shared: [&Secret; 2],
) -> Secret {
    let th = sc_crypto::sha512(&[
        intro_id,
        &(bundles[0].len() as u32).to_be_bytes(),
        bundles[0],
        &(bundles[1].len() as u32).to_be_bytes(),
        bundles[1],
    ]);
    let ikm =
        Zeroizing::new([k1.bytes().as_slice(), shared[0].bytes(), shared[1].bytes()].concat());

    sc_crypto::derive_salted(&th, &ikm, Label::ContactRootIntro, &[])
}

fn roster_changed() -> Changes {
    Changes {
        chats: Vec::new(),
        roster: true,
        queued: true,
    }
}

/// The roster changed, and maybe a group's chat got a line.
/// 一覧が変わった。グループのトークに行が増えたかもしれない。
fn roster_and(noted: Option<ContactId>) -> Changes {
    Changes {
        chats: noted.into_iter().collect(),
        ..roster_changed()
    }
}

fn queued() -> Changes {
    Changes {
        chats: Vec::new(),
        roster: false,
        queued: true,
    }
}
