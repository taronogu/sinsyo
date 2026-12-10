//! Onion addresses a user types. 利用者が手で入力する .onion アドレス。

use sc_tor::{OnionKey, is_onion};

#[test]
fn a_typed_onion_address_is_checked_down_to_its_checksum() {
    let address = OnionKey::generate().address();
    // One character changed: still the right length and alphabet.
    let swap = if address.starts_with('a') { "b" } else { "a" };
    let mistyped = format!("{swap}{}", &address[1..]);

    assert!(is_onion(&address));
    assert!(!is_onion(&mistyped));
    assert!(!is_onion(&address[..address.len() - 6]));
    assert!(!is_onion("example.com"));
    assert!(!is_onion(""));
}
