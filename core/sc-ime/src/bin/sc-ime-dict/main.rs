//! Compiles the Mozc open-source dictionary into the file `sc-ime` loads.
//! Run through `tools/build-ime-dict.sh`, which fetches and checks the source.
//! Mozc のオープンソース辞書を、sc-ime が読むファイルにコンパイルする。ソースの取得と
//! 検査を行う `tools/build-ime-dict.sh` から実行する。

mod mozc;
mod pattern;

use std::path::Path;
use std::process::ExitCode;

use sc_ime::builder::{self, Source};

const USAGE: &str = "usage: sc-ime-dict <dictionary_oss dir> <rules dir> <output file>";

fn compile(dictionary: &Path, rules: &Path, output: &Path) -> Result<(), String> {
    let features = mozc::read_ids(&dictionary.join("id.def"))?;
    let [prefix_penalty, suffix_penalty] = mozc::penalties(&features, &rules.join("boundary.def"))?;

    let source = Source {
        pos_count: features.len(),
        words: mozc::read_words(dictionary)?,
        connection: mozc::read_connection(
            &dictionary.join("connection_single_column.txt"),
            features.len(),
        )?,
        boundary: mozc::boundary(&features, &rules.join("segmenter.def"))?,
        prefix_penalty,
        suffix_penalty,
        special: mozc::special(&features)?,
    };
    let built = builder::build(&source).map_err(|error| error.to_string())?;

    std::fs::write(output, &built.bytes)
        .map_err(|error| format!("{}: {error}", output.display()))?;
    println!(
        "{}: {} bytes, {} words, {} skipped (reading not kana)",
        output.display(),
        built.bytes.len(),
        source.words.len() - built.skipped,
        built.skipped
    );
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dictionary, rules, output] = &args[..] else {
        eprintln!("{USAGE}");
        return ExitCode::FAILURE;
    };

    match compile(Path::new(dictionary), Path::new(rules), Path::new(output)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("sc-ime-dict: {reason}");
            ExitCode::FAILURE
        }
    }
}
