//! Registering at a public mailbox, and leaving it (spec 6.5.2).
//! 公開の預かり役への登録と、登録の終了（仕様 6.5.2）。
//!
//! ```text
//!  dial (a lane of its own) ─▶ REG_HELLO ─▶ challenge, effort
//!       ─▶ solve on threads of their own ─▶ REGISTER ─▶ tenant_id
//!       ─▶ store ─▶ BOX_ADD on the same connection ─▶ hand it to the watcher
//! ```

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sc_mailbox::{
    CHALLENGE_TTL_SECS, Op, PUZZLE_NONCE_LEN, PUZZLE_SOLUTION_LEN, Puzzle, REG_EFFORT_MAX, Reply,
    Request,
};

use super::{Event, Post, Shared, ask, confirm, dial, dial_with_retry, reach, resume_wait, tell};
use crate::Error;
use crate::activity::Joining;
use crate::core::{BUNDLED_PUBLIC_MAILBOXES, OwnMailboxInfo, Registration, owner_door};
use crate::line::{Door, Line};
use crate::net::Net;
use sc_proto::MailboxKind;

// Two cores halve the wait and leave the rest of the phone responsive.
// 2 コアで待ち時間を半分にする。残りのコアは、端末の操作のために空けておく。
const SOLVER_THREADS: usize = 2;
// How often the screens hear how far the solving is.
// 解く作業の進み具合を、画面に知らせる間隔。
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
// The challenge must still be good when the solution arrives.
// 解が届く時点で、問題がまだ有効でなければならない。
const SOLVE_MARGIN_SECS: u64 = 60;

/// Ends the solver threads when the registration is given up.
/// 登録をやめたとき、解いているスレッドを止める。
struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Registers at the public mailbox at `onion` and hands the connection to
/// the watcher.
/// `onion` の公開の預かり役に登録し、その接続を見張りに渡す。
pub(super) async fn join<N: Net>(
    shared: &Arc<Shared<N>>,
    label: &str,
    onion: &str,
) -> Result<(), Error> {
    let mut mrk = [0u8; 32];
    sc_crypto::fill(&mut mrk).map_err(|_| Error::Random)?;
    // The owner's lane from the first request on: the mailbox sees the
    // registration and the later visits on circuits of this lane only.
    // 最初の要求から、持ち主のレーンを使う。預かり役には、登録もその後の接続も、このレーンの
    // 回線でしか見えない。
    let door = owner_door(onion, &mrk);

    // Until the solution leaves, the mailbox holds nothing of this
    // registration: the user may end it.
    // 解を送るまで、預かり役にはこの登録の何も残らない。利用者は、そこまでならやめられる。
    let stopped = shared.join_stop.notified();
    tokio::pin!(stopped);
    let solved = tokio::select! {
        solved = connect_and_solve(shared, onion, door) => Some(solved?),
        () = &mut stopped => None,
    };
    let Some((mut line, challenge, solution)) = solved else {
        // Dropped, the connection was parked for a door nobody uses again.
        // 破棄された接続は、もう誰も使わない入り方のために置かれている。
        if let Some(parked) = Line::parked(shared.net.lines(), onion, door) {
            parked.close();
        }
        return Err(Error::GivenUp);
    };
    note(shared, Joining::Registering);
    let register = Request::open(Op::Register {
        challenge,
        solution: solution.to_vec(),
        mrk,
    });
    // The mailbox closes a connection that stays silent, and solving can
    // take longer than that.
    // 預かり役は、何も送ってこない接続を閉じる。解くのに、それより長くかかることがある。
    let registered = match ask(shared, &mut line, &register).await {
        Ok(reply) => reply,
        Err(_) => {
            // Unanswered, the solution was not taken, or its challenge is
            // not taken again: ending here leaves no more than going on.
            // 応答のない解は、受け取られていないか、その問題がもう通らない。ここでやめても、
            // 続けた場合より多くは残らない。
            let stream = tokio::select! {
                stream = dial_with_retry(shared, onion, door) => stream?,
                () = &mut stopped => return Err(Error::GivenUp),
            };
            line = Line::new(stream, shared.net.lines(), onion, door);
            ask(shared, &mut line, &register).await?
        }
    };
    let Reply::Registered(tenant) = registered else {
        return Err(Error::Mailbox);
    };

    let index = shared
        .core()
        .add_public_mailbox(label, onion, tenant, mrk)?;
    shared.emit(Event::Contacts);

    // Register the boxes now, on this connection: until they exist every
    // deposit is refused. A failure here is made up for by the watcher.
    // この接続のうちに箱を登録する。箱ができるまで、預け入れは全て断られる。ここで失敗しても、
    // 見張りが登録する。
    let (_, _, owner) = shared.core().mailbox_owner(index, shared.net.now())?;
    let mut post = Post {
        index,
        line,
        owner,
        known: Registration::default(),
        changes: shared.roster.subscribe(),
        leftovers: Default::default(),
    };
    let told = match tell(shared, &mut post).await {
        Ok(told) => confirm(shared, &mut post, told).await,
        Err(error) => Err(error),
    };
    match told {
        Ok(()) => *shared.handover() = Some(post),
        Err(error) => log::warn!("mailbox: boxes not registered at once: {error}"),
    }

    Ok(())
}

/// Connects to the mailbox at `onion` and solves the puzzle it asks for.
/// `onion` の預かり役に接続し、求められた問題を解く。
async fn connect_and_solve<N: Net>(
    shared: &Arc<Shared<N>>,
    onion: &str,
    door: Door,
) -> Result<(Line<N::Stream>, Vec<u8>, [u8; PUZZLE_SOLUTION_LEN]), Error> {
    note(shared, Joining::Connecting);
    let stream = dial_with_retry(shared, onion, door).await?;
    let mut line = Line::new(stream, shared.net.lines(), onion, door);
    let hello = Request::open(Op::RegHello);
    let Reply::Challenge { challenge, effort } = ask(shared, &mut line, &hello).await? else {
        return Err(Error::Mailbox);
    };
    // A mailbox must not be able to keep the phone busy for hours.
    // 預かり役が、端末に何時間も計算させることがあってはならない。
    if effort > REG_EFFORT_MAX {
        return Err(Error::Mailbox);
    }
    let solution = solve(shared, Puzzle::new(onion, &challenge, effort)).await?;

    Ok((line, challenge, solution))
}

/// Solves `puzzle` on threads of their own, so the engine's tasks go on
/// meanwhile, and tells the screens how far it is.
/// `puzzle` を専用のスレッドで解く。その間も、窓口の処理は動き続ける。進み具合を画面に知らせる。
async fn solve<N: Net>(
    shared: &Arc<Shared<N>>,
    puzzle: Puzzle,
) -> Result<[u8; PUZZLE_SOLUTION_LEN], Error> {
    let puzzle = Arc::new(puzzle);
    let expected = puzzle.expected_tries();
    let tried = Arc::new(AtomicU64::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let _stopper = StopOnDrop(stop.clone());
    let give_up = Instant::now() + Duration::from_secs(CHALLENGE_TTL_SECS - SOLVE_MARGIN_SECS);

    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    let mut solvers = tokio::task::JoinSet::new();
    for _ in 0..threads.min(SOLVER_THREADS) {
        let mut first = [0u8; PUZZLE_NONCE_LEN];
        sc_crypto::fill(&mut first).map_err(|_| Error::Random)?;
        let (puzzle, tried, stop) = (puzzle.clone(), tried.clone(), stop.clone());
        let go_on = move || {
            tried.fetch_add(1, Ordering::Relaxed);
            !stop.load(Ordering::Relaxed) && Instant::now() < give_up
        };
        solvers.spawn_blocking_on(move || puzzle.solve(first, go_on), &shared.handle);
    }

    let mut progress = tokio::time::interval(PROGRESS_EVERY);
    loop {
        tokio::select! {
            solved = solvers.join_next() => match solved {
                Some(Ok(Some(solution))) => return Ok(solution),
                // One thread gave up or failed: the others may still find it.
                // 1 つのスレッドがあきらめた、または失敗した。ほかのスレッドが見つけるかもしれない。
                Some(_) => continue,
                None => return Err(Error::Expired),
            },
            _ = progress.tick() => {
                let tried = tried.load(Ordering::Relaxed);
                note(shared, Joining::Solving { tried, expected });
            }
        }
    }
}

// The lane for asking a mailbox for the list: not the lane of a registration.
// 預かり役に一覧を求めるときのレーン。登録のレーンとは別にする。
const DIRECTORY_USE: &[u8] = b"directory";

/// Asks my public mailbox for the operator's list on the owner's
/// connection (spec 6.5.6). A mailbox without one, or an older program,
/// changes nothing.
/// 持ち主の接続で、自分の公開の預かり役に、運営者の一覧を求める（仕様 6.5.6）。一覧を持たない
/// 預かり役や、古いプログラムの預かり役では、何も変わらない。
pub(super) async fn learn_directory<N: Net>(
    shared: &Shared<N>,
    post: &mut Post<N::Stream>,
) -> Result<(), Error> {
    let kinds = shared.core().mailbox_list();
    let is_public = |own: &OwnMailboxInfo| own.kind == MailboxKind::Public;
    if !kinds.get(post.index).is_some_and(is_public) {
        return Ok(());
    }
    let reply = ask(shared, &mut post.line, &Request::open(Op::Directory)).await?;

    take_directory(shared, reply)
}

/// Asks the operator's mailboxes for the list: those of the list held, and
/// the ones shipped with the app that it does not name. A new version of
/// the app can name new ones that way, whatever became of the listed ones.
/// 運営者の預かり役に一覧を求める。持っている一覧の預かり役と、そこに載っていない同梱の
/// 預かり役。一覧の預かり役がどうなっていても、新しい版のアプリで新しい預かり役を知らせられる。
pub(super) async fn refresh_directory<N: Net>(shared: &Arc<Shared<N>>) -> Result<(), Error> {
    let official = shared.core().official_mailboxes();
    let listed: Vec<String> = official.into_iter().map(|mailbox| mailbox.onion).collect();
    let bundled = BUNDLED_PUBLIC_MAILBOXES.map(str::to_owned);
    let unlisted: Vec<String> = bundled
        .into_iter()
        .filter(|onion| !listed.contains(onion))
        .collect();

    let from_list = ask_in_turn(shared, &listed).await;
    let from_bundled = ask_in_turn(shared, &unlisted).await;

    from_list.or(from_bundled)
}

/// Asks `onions` in turn, each on a lane of its own, until one answers.
/// `onions` に、それぞれ専用のレーンで順に求める。どれかが応答するまで続ける。
async fn ask_in_turn<N: Net>(shared: &Shared<N>, onions: &[String]) -> Result<(), Error> {
    let mut last = Error::Mailbox;
    for onion in onions {
        match fetch_directory(shared, onion).await {
            Ok(()) => return Ok(()),
            Err(error) => last = error,
        }
    }

    Err(last)
}

async fn fetch_directory<N: Net>(shared: &Shared<N>, onion: &str) -> Result<(), Error> {
    let door = Door::lane(onion, DIRECTORY_USE);
    let stream = dial(shared, onion, door).await?;
    let mut line = Line::new(stream, shared.net.lines(), onion, door);
    let reply = ask(shared, &mut line, &Request::open(Op::Directory)).await;
    line.close();

    take_directory(shared, reply?)
}

fn take_directory<N: Net>(shared: &Shared<N>, reply: Reply) -> Result<(), Error> {
    let Reply::Directory(signed) = reply else {
        return Ok(());
    };
    if shared.core().keep_directory(&signed)? {
        shared.emit(Event::Contacts);
    }

    Ok(())
}

fn note<N: Net>(shared: &Shared<N>, state: Joining) {
    shared.note(|board| board.joining = Some(state));
}

/// Asks my public mailbox number `index` to end the registration, with what
/// it holds, on the connection kept for it or on a new one.
/// `index` 番目の公開の預かり役に、登録と中身の削除を求める。保ってある接続か、新しい接続を使う。
pub(super) async fn leave<N: Net>(shared: &Arc<Shared<N>>, index: usize) -> Result<(), Error> {
    let (onion, _, mut owner) = shared.core().mailbox_owner(index, shared.net.now())?;
    let door = shared.core().mailbox_door(index)?;
    let request = owner.sign(Op::Unregister);
    shared.core().save_mailbox_counter(index, &owner)?;

    if let Some(reply) = leave_on_kept(shared, &onion, door, &request).await {
        return done(reply);
    }
    let stream = reach(shared, &onion, door).await?;
    let mut line = Line::new(stream, shared.net.lines(), &onion, door);
    let reply = ask(shared, &mut line, &request).await;
    line.close();

    done(reply?)
}

/// The answer on the connection kept from the watcher, when it still works.
/// Replies to the watcher's last requests come first and are skipped.
/// 見張りが使っていた接続が生きていれば、その接続で得た応答。先に、見張りの最後の要求への
/// 応答が来るので、読み捨てる。
async fn leave_on_kept<N: Net>(
    shared: &Shared<N>,
    onion: &str,
    door: Door,
    request: &Request,
) -> Option<Reply> {
    let mut line = Line::parked(shared.net.lines(), onion, door)?;
    let owed = line.owed();
    let asked = async {
        line.send(request, shared.tuning.mailbox_reply).await.ok()?;
        line.skip(owed, resume_wait(shared)).await.ok()?;
        line.reply(shared.tuning.mailbox_reply).await.ok()
    };
    let reply = asked.await;
    line.close();

    reply
}

fn done(reply: Reply) -> Result<(), Error> {
    match reply {
        Reply::Done => Ok(()),
        _ => Err(Error::Mailbox),
    }
}
