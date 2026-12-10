//! The composing state machine against the real dictionary. Needs
//! `tools/build-ime-dict.sh` to have run; otherwise every test prints SKIP
//! and passes.
//! 変換中の状態機械を、実際の辞書で確かめる。辞書がなければ、各試験は SKIP と表示して通る。

use std::path::PathBuf;
use std::sync::Arc;

use sc_ime::{Composer, Engine, Erase, Resize};

const DICT_ENV: &str = "SC_IME_DICT";
const DICT_PATH: &str = "../../build/ime/sc-ime.dict";

fn composer() -> Option<Composer> {
    let path = std::env::var(DICT_ENV).map_or_else(
        |_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DICT_PATH),
        PathBuf::from,
    );
    if !path.exists() {
        println!("SKIP: no dictionary at {}", path.display());
        return None;
    }
    let engine = Engine::open(path.to_str()?).expect("the dictionary loads");

    Some(Composer::new(Arc::new(engine)))
}

fn type_romaji(composer: &mut Composer, letters: &str) -> sc_ime::View {
    let mut view = sc_ime::View::default();
    for letter in letters.chars() {
        view = composer.type_romaji(letter);
    }

    view
}

#[test]
fn romaji_becomes_kana_and_offers_the_whole_sentence_first() {
    let Some(mut composer) = composer() else {
        return;
    };
    let view = type_romaji(&mut composer, "kyouhaiitenkidesune");

    assert_eq!(view.composing, "きょうはいいてんきですね");
    assert_eq!(view.candidates[0], "今日はいい天気ですね");
    assert_eq!(view.commit, "");
    assert_eq!(view.selected, None);
}

#[test]
fn picking_the_whole_sentence_ends_the_composition() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "ryoukaishimashita");
    let view = composer.pick(0);

    assert_eq!(view.commit, "了解しました");
    assert_eq!(view.composing, "");
    assert!(view.candidates.is_empty());
}

#[test]
fn picking_a_first_segment_keeps_the_rest_composing() {
    let Some(mut composer) = composer() else {
        return;
    };
    let view = type_romaji(&mut composer, "ashitanokenbashowokaetai");
    // After the whole sentence come the forms of the first segment.
    // 文全体の次に、先頭の文節の表記が並ぶ。
    let first = view
        .candidates
        .iter()
        .position(|form| form == "明日の" || form == "明日")
        .expect("the first segment is offered");
    let picked = composer.pick(first as u32);

    assert!(picked.commit.starts_with("明日"));
    assert!(picked.composing.ends_with("ばしょをかえたい"));
    assert!(!picked.candidates.is_empty());
}

#[test]
fn the_convert_key_walks_the_candidates_and_commit_takes_the_chosen_one() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "basho");
    let first = composer.advance();
    let second = composer.advance();
    assert_eq!((first.selected, second.selected), (Some(0), Some(1)));

    let chosen = second.candidates[1].clone();
    assert_eq!(composer.commit().commit, chosen);
}

#[test]
fn commit_without_a_choice_keeps_the_kana() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "bashon");
    let view = composer.commit();

    // A lone n at the end is ん. 末尾の n は「ん」。
    assert_eq!(view.commit, "ばしょん");
    assert_eq!(view.composing, "");
}

#[test]
fn backspace_takes_letters_then_kana_then_the_field() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "kak");
    assert_eq!(composer.backspace().composing, "か");
    assert_eq!(composer.backspace().composing, "");

    let view = composer.backspace();
    assert_eq!(view.erase, Erase::OneBefore);
}

#[test]
fn plain_text_commits_what_was_composing_first() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "kagi");
    let view = composer.type_plain("123");

    assert_eq!(view.commit, "かぎ123");
    assert_eq!(view.composing, "");
}

#[test]
fn flick_kana_and_the_modify_key_compose_too() {
    let Some(mut composer) = composer() else {
        return;
    };
    composer.type_kana("か");
    let voiced = composer.cycle_last();
    assert_eq!(voiced.composing, "が");

    composer.type_kana("っ");
    composer.type_kana("こ");
    let view = composer.type_kana("う");
    assert_eq!(view.candidates[0], "学校");
}

#[test]
fn resizing_the_first_segment_changes_what_is_offered() {
    let Some(mut composer) = composer() else {
        return;
    };
    let before = type_romaji(&mut composer, "kyouhaiitenki");
    let shorter = composer.resize(Resize::Shrink);

    assert_eq!(shorter.composing, before.composing);
    assert_ne!(shorter.candidates, before.candidates);
}

#[test]
fn clearing_leaves_nothing_behind() {
    let Some(mut composer) = composer() else {
        return;
    };
    type_romaji(&mut composer, "himitsu");
    composer.clear();
    let view = composer.commit();

    assert_eq!(view, sc_ime::View::default());
}
