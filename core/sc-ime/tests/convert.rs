//! Conversion against the real dictionary. Needs `tools/build-ime-dict.sh` to
//! have run; otherwise every test here prints SKIP and passes.
//! 実際の辞書を使う変換の試験。先に `tools/build-ime-dict.sh` を実行しておく。辞書が
//! なければ、各試験は SKIP と表示して通る。

use std::path::PathBuf;
use std::time::Instant;

use sc_ime::{Engine, Resize, Segment, to_katakana};

/// Overrides where the dictionary is looked for. 辞書の場所を上書きする環境変数。
const DICT_ENV: &str = "SC_IME_DICT";
const DICT_PATH: &str = "../../build/ime/sc-ime.dict";
/// Loading must stay well under the app's start-up budget. 起動時間の予算に収まること。
const LOAD_LIMIT_MS: u128 = 1_000;
/// Share of [`SENTENCES`] whose best conversion must match. The list was
/// written before the engine ran; the measured rate is in the test output.
/// SENTENCES のうち、最良の変換が一致すべき割合。一覧はエンジンを動かす前に書いた。
/// 実測値は試験の出力にある。
const PASS_FLOOR_PERCENT: usize = 70;

/// Everyday chat sentences and phrases with the expected best conversion.
/// 日常のやり取りの文と句。期待する最良の変換。
const SENTENCES: &[(&str, &str)] = &[
    ("あしたのけんばしょをかえたい", "明日の件場所を変えたい"),
    ("きょうはいいてんきですね", "今日はいい天気ですね"),
    ("おはようございます", "おはようございます"),
    ("ありがとうございます", "ありがとうございます"),
    ("よろしくおねがいします", "よろしくお願いします"),
    ("あしたはなんじにあいますか", "明日は何時に会いますか"),
    ("いまどこにいますか", "今どこにいますか"),
    ("えきについたられんらくします", "駅に着いたら連絡します"),
    ("でんしゃがおくれています", "電車が遅れています"),
    ("わたしはがくせいです", "私は学生です"),
    ("にほんごをべんきょうしています", "日本語を勉強しています"),
    ("かいぎはごごさんじからです", "会議は午後三時からです"),
    ("しゅくだいをわすれました", "宿題を忘れました"),
    ("あたらしいくるまをかいました", "新しい車を買いました"),
    ("このほんはおもしろい", "この本は面白い"),
    (
        "ひるごはんをたべにいきましょう",
        "昼ご飯を食べに行きましょう",
    ),
    (
        "らいしゅうのきんようびはあいていますか",
        "来週の金曜日は空いていますか",
    ),
    ("すこしおくれます", "少し遅れます"),
    ("りょうかいしました", "了解しました"),
    ("おつかれさまでした", "お疲れ様でした"),
    (
        "でんわばんごうをおしえてください",
        "電話番号を教えてください",
    ),
    ("もういちどおくってください", "もう一度送ってください"),
    ("かぎをなくしてしまった", "鍵をなくしてしまった"),
    (
        "あめがふっているのでかさをもっていく",
        "雨が降っているので傘を持っていく",
    ),
    ("えいがをみにいきませんか", "映画を見に行きませんか"),
    (
        "しごとがおわったらのみにいこう",
        "仕事が終わったら飲みに行こう",
    ),
    ("かれはとうきょうにすんでいます", "彼は東京に住んでいます"),
    ("こどもがねつをだした", "子供が熱を出した"),
    ("びょういんにいってきます", "病院に行ってきます"),
    ("おかねをふりこみました", "お金を振り込みました"),
    ("しゃしんをおくります", "写真を送ります"),
    (
        "へんじがおそくなってすみません",
        "返事が遅くなってすみません",
    ),
    ("きをつけてかえってね", "気をつけて帰ってね"),
    ("たんじょうびおめでとう", "誕生日おめでとう"),
    ("にもつはとどきましたか", "荷物は届きましたか"),
    ("よやくをかくにんしたい", "予約を確認したい"),
    (
        "じかんがないのでいそいでください",
        "時間がないので急いでください",
    ),
    ("ぱすわーどをへんこうする", "パスワードを変更する"),
    ("めーるをかくにんしてください", "メールを確認してください"),
    (
        "こーひーをのみながらはなしましょう",
        "コーヒーを飲みながら話しましょう",
    ),
    ("かれにあってはなしをきいた", "彼に会って話を聞いた"),
    ("らいげつひっこすよていです", "来月引っ越す予定です"),
    ("あんぜんなばしょでまっていて", "安全な場所で待っていて"),
    ("けいたいのでんちがきれそう", "携帯の電池が切れそう"),
    ("しけんにごうかくした", "試験に合格した"),
    ("ともだちとりょこうにいく", "友達と旅行に行く"),
    (
        "みせはなんじまであいていますか",
        "店は何時まで開いていますか",
    ),
    ("そのじょうほうはただしいですか", "その情報は正しいですか"),
    ("きょうはやすみます", "今日は休みます"),
    (
        "ごかぞくによろしくおつたえください",
        "ご家族によろしくお伝えください",
    ),
    ("さきにかえります", "先に帰ります"),
    ("まどをあけてもいいですか", "窓を開けてもいいですか"),
    ("せんせいにしつもんする", "先生に質問する"),
    ("ばしょをおしえて", "場所を教えて"),
    ("かいしゃをやすんだ", "会社を休んだ"),
    ("へやをそうじした", "部屋を掃除した"),
    ("とうきょうえき", "東京駅"),
    ("だいじょうぶです", "大丈夫です"),
    ("しんぱいしないで", "心配しないで"),
    ("またあした", "また明日"),
    ("げんきですか", "元気ですか"),
    ("いってきます", "行ってきます"),
    ("すぐにいきます", "すぐに行きます"),
    ("あたまがいたい", "頭が痛い"),
    ("ねむい", "眠い"),
    ("たすけてください", "助けてください"),
];

fn engine() -> Option<Engine> {
    let path = match std::env::var(DICT_ENV) {
        Ok(path) => PathBuf::from(path),
        Err(_) => PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(DICT_PATH),
    };
    if !path.exists() {
        eprintln!(
            "SKIP: no dictionary at {}; run tools/build-ime-dict.sh",
            path.display()
        );
        return None;
    }
    Some(Engine::open(&path.to_string_lossy()).expect("dictionary loads"))
}

fn best(segments: &[Segment]) -> String {
    segments.iter().map(|s| s.candidates[0].as_str()).collect()
}

fn lens(segments: &[Segment]) -> Vec<u32> {
    segments
        .iter()
        .map(|s| s.reading.chars().count() as u32)
        .collect()
}

#[test]
fn everyday_sentences() {
    let Some(engine) = engine() else { return };
    let mut failed = Vec::new();

    for &(reading, expected) in SENTENCES {
        let found = best(&engine.convert(reading, &[]));
        if found != expected {
            failed.push(format!("  {reading}: expected {expected}, got {found}"));
        }
    }

    let passed = SENTENCES.len() - failed.len();
    eprintln!(
        "everyday sentences: {passed}/{} top-1 exact\n{}",
        SENTENCES.len(),
        failed.join("\n")
    );
    assert!(passed * 100 >= SENTENCES.len() * PASS_FLOOR_PERCENT);
}

#[test]
fn segments_cover_the_input() {
    let Some(engine) = engine() else { return };

    for &(reading, _) in SENTENCES {
        let segments = engine.convert(reading, &[]);
        let joined: String = segments.iter().map(|s| s.reading.as_str()).collect();
        assert_eq!(joined, reading);

        for segment in &segments {
            let mut unique = segment.candidates.clone();
            unique.sort();
            unique.dedup();

            assert_eq!(unique.len(), segment.candidates.len(), "{reading}");
            assert!(segment.candidates.contains(&segment.reading), "{reading}");
            assert!(segment.candidates.contains(&to_katakana(&segment.reading)));
        }
    }
}

#[test]
fn homophones_are_all_offered() {
    let Some(engine) = engine() else { return };

    for (reading, expected) in [
        (
            "こうえん",
            vec!["公園", "講演", "公演", "後援", "こうえん", "コウエン"],
        ),
        ("はし", vec!["橋", "箸", "端"]),
        ("きしゃ", vec!["記者", "汽車", "貴社", "帰社"]),
        ("かえる", vec!["帰る", "変える", "買える", "蛙", "カエル"]),
        ("てれび", vec!["テレビ"]),
    ] {
        let candidates = engine.candidates(reading);
        for word in expected {
            assert!(candidates.iter().any(|c| c == word), "{reading}: {word}");
        }
    }
}

#[test]
fn same_input_same_output() {
    let Some(engine) = engine() else { return };
    let reading = "らいしゅうのきんようびはあいていますか";

    let first = engine.convert(reading, &[]);
    engine.convert("かいぎはごごさんじからです", &[]);
    engine.candidates("きんようび");

    assert_eq!(engine.convert(reading, &[]), first);
}

#[test]
fn resizing_a_segment() {
    let Some(engine) = engine() else { return };
    let reading = "ここではきものをぬぐ";
    let auto = engine.convert(reading, &[]);
    let auto_lens = lens(&auto);
    assert!(auto_lens.len() >= 2);

    // Growing the first segment keeps the input and moves the boundary.
    // 最初の文節を伸ばしても入力は変わらず、境目だけが動く。
    let grown = engine.resize(reading, &auto_lens, 0, Resize::Grow);
    assert_eq!(lens(&grown)[0], auto_lens[0] + 1);
    assert_eq!(lens(&grown).iter().sum::<u32>(), 10);

    let shrunk = engine.resize(reading, &lens(&grown), 0, Resize::Shrink);
    assert_eq!(lens(&shrunk)[0], auto_lens[0]);

    // The two classic readings come from two first-segment lengths.
    // 有名な 2 通りの読みは、最初の文節の長さの違いで出る。
    assert_eq!(best(&engine.convert(reading, &[4])), "ここでは着物を脱ぐ");
    assert_eq!(best(&engine.convert(reading, &[3])), "ここで履物を脱ぐ");

    // A later segment can be resized while earlier ones stay.
    // 前の文節を保ったまま、後ろの文節を変えられる。
    let later = engine.resize(reading, &[4, 4, 2], 1, Resize::Shrink);
    assert_eq!(lens(&later)[..2], [4, 3]);

    // A segment never shrinks to nothing or grows past the end.
    // 文節は 0 文字にならず、末尾を越えない。
    let one = engine.resize("あめ", &[1, 1], 0, Resize::Shrink);
    assert_eq!(lens(&one)[0], 1);
    let whole = engine.resize("あめ", &[2], 0, Resize::Grow);
    assert_eq!(lens(&whole), [2]);
}

#[test]
fn other_text_passes_through() {
    let Some(engine) = engine() else { return };

    let segments = engine.convert("あした、3じにABCであう。", &[]);
    let joined: String = segments.iter().map(|s| s.reading.as_str()).collect();
    let text = best(&segments);

    assert_eq!(joined, "あした、3じにABCであう。");
    assert!(text.starts_with("明日、3"), "{text}");
    assert!(text.contains("ABC") && text.ends_with('。'), "{text}");
    assert!(engine.convert("", &[]).is_empty());
    assert!(engine.candidates("").is_empty());
}

#[test]
fn unknown_words_still_convert() {
    let Some(engine) = engine() else { return };
    let reading = "ぬぬぬぬぬ";

    let segments = engine.convert(reading, &[]);
    let joined: String = segments.iter().map(|s| s.reading.as_str()).collect();
    assert_eq!(joined, reading);

    let candidates = engine.candidates(reading);
    assert!(candidates.contains(&"ぬぬぬぬぬ".to_string()));
    assert!(candidates.contains(&"ヌヌヌヌヌ".to_string()));
}

#[test]
fn loads_and_converts_fast() {
    let Some(_) = engine() else { return };

    let started = Instant::now();
    let engine = engine().expect("dictionary present");
    let load = started.elapsed();

    let started = Instant::now();
    for &(reading, _) in SENTENCES {
        engine.convert(reading, &[]);
    }
    let each = started.elapsed() / SENTENCES.len() as u32;

    eprintln!("load {load:?}, mean conversion {each:?}");
    assert!(load.as_millis() < LOAD_LIMIT_MS);
}
