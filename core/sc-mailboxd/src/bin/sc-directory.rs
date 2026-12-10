//! The operator's tool for the signed list of public mailboxes (spec 6.5.6).
//!
//!     sc-directory new-key <key file>
//!     sc-directory sign <key file> <serial> <out file> <onion>[=closing] ...
//!     sc-directory show <public key> <signed file>
//!
//! The key file stays on the operator's own machine, never on a mailbox.
//! 運営者が、公開の預かり役の署名つき一覧を作る道具。鍵のファイルは運営者の手元に置き、
//! 預かり役のサーバーには置かない。

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use sc_crypto::{SIGN_PK_LEN, SIGN_SK_LEN};
use sc_mailbox::{Directory, Listed, Standing};

const USAGE: &str = "usage: sc-directory new-key <key file>\n       \
    sc-directory sign <key file> <serial> <out file> <onion>[=closing] ...\n       \
    sc-directory show <public key> <signed file>";
const CLOSING_MARK: &str = "=closing";

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let done = match words.as_slice() {
        ["new-key", file] => new_key(Path::new(file)),
        ["sign", key, serial, out, onions @ ..] => {
            sign(Path::new(key), serial, Path::new(out), onions)
        }
        ["show", pk, file] => show(pk, Path::new(file)),
        _ => Err(USAGE.to_owned()),
    };

    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
    }
}

fn new_key(file: &Path) -> Result<(), String> {
    let mut sk = [0u8; SIGN_SK_LEN];
    sc_crypto::fill(&mut sk).map_err(|_| "random source failed")?;
    // Never over an existing key: the apps trust it. 既存の鍵には上書きしない。アプリが信頼している。
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut out = options.open(file).map_err(|error| error.to_string())?;
    writeln!(out, "{}", to_hex(&sk)).map_err(|error| error.to_string())?;

    println!("public key: {}", to_hex(&sc_crypto::sign_public(&sk)));
    Ok(())
}

fn sign(key: &Path, serial: &str, out: &Path, onions: &[&str]) -> Result<(), String> {
    let sk = read_key(key)?;
    let serial = serial.parse().map_err(|_| USAGE)?;
    let mailboxes = onions.iter().map(|word| listed(word)).collect();
    let directory = Directory { serial, mailboxes };
    let signed = directory
        .sign(&sk)
        .map_err(|_| "not signed: an address is not a v3 onion, or the list is too long")?;
    std::fs::write(out, signed).map_err(|error| error.to_string())?;

    print(&directory);
    Ok(())
}

fn show(pk: &str, file: &Path) -> Result<(), String> {
    let pk: [u8; SIGN_PK_LEN] = from_hex(pk).ok_or(USAGE)?;
    let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
    let directory = Directory::open(&bytes, &[pk]).ok_or("not a list signed by this key")?;

    print(&directory);
    Ok(())
}

fn listed(word: &str) -> Listed {
    let (onion, standing) = match word.strip_suffix(CLOSING_MARK) {
        Some(onion) => (onion, Standing::Closing),
        None => (word, Standing::Open),
    };

    Listed {
        onion: onion.to_owned(),
        standing,
    }
}

fn print(directory: &Directory) {
    println!("serial: {}", directory.serial);
    for listed in &directory.mailboxes {
        println!("{:?}: {}", listed.standing, listed.onion);
    }
}

fn read_key(file: &Path) -> Result<[u8; SIGN_SK_LEN], String> {
    let text = std::fs::read_to_string(file).map_err(|error| error.to_string())?;

    from_hex(text.trim()).ok_or_else(|| "the key file is not a key".to_owned())
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != N * 2 || !text.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; N];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }

    Some(bytes)
}
