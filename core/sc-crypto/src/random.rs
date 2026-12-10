use crate::Error;

/// Fills from the OS generator only; sensor values are never mixed in.
/// OS の乱数だけを使う。センサー値は混ぜない。
pub fn fill(out: &mut [u8]) -> Result<(), Error> {
    getrandom::fill(out).map_err(|_| Error::Random)
}
