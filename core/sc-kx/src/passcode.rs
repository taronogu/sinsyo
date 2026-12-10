use zeroize::Zeroize;

use crate::Error;

const DIGITS: usize = 6;
const SPACE: u32 = 1_000_000;

/// The six-digit code A shows and B types (spec 5.1). Valid for one exchange.
/// A が表示し B が入力する 6 桁の番号（仕様 5.1）。1 回の交換でだけ使う。
pub struct Passcode([u8; DIGITS]);

impl Passcode {
    /// Uniform over 000000..=999999. 000000〜999999 の一様乱数。
    pub fn random() -> Result<Self, Error> {
        // Reject the top of the range so the remainder is not biased.
        // 剰余が偏らないよう、範囲の上端を捨てる。
        let limit = u32::MAX - u32::MAX % SPACE;
        loop {
            let mut raw = [0u8; 4];
            sc_crypto::fill(&mut raw).map_err(|_| Error::Random)?;
            let value = u32::from_be_bytes(raw);
            if value < limit {
                return Ok(Self::from_number(value % SPACE));
            }
        }
    }

    /// Accepts exactly six ASCII digits. ASCII の数字 6 桁だけを受け付ける。
    pub fn parse(text: &str) -> Option<Self> {
        let bytes: [u8; DIGITS] = text.as_bytes().try_into().ok()?;
        if !bytes.iter().all(u8::is_ascii_digit) {
            return None;
        }

        Some(Self(bytes))
    }

    /// The digits, for display on A's screen. A の画面に出す数字。
    pub fn digits(&self) -> &str {
        std::str::from_utf8(&self.0).expect("only ASCII digits are stored")
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.0
    }

    fn from_number(mut value: u32) -> Self {
        let mut digits = [b'0'; DIGITS];
        for slot in digits.iter_mut().rev() {
            *slot = b'0' + (value % 10) as u8;
            value /= 10;
        }

        Self(digits)
    }
}

impl Drop for Passcode {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_leading_zeros() {
        assert_eq!(Passcode::from_number(42).digits(), "000042");
        assert_eq!(Passcode::from_number(999_999).digits(), "999999");
    }

    #[test]
    fn parse_accepts_only_six_digits() {
        assert!(Passcode::parse("012345").is_some());
        assert!(Passcode::parse("12345").is_none());
        assert!(Passcode::parse("1234567").is_none());
        assert!(Passcode::parse("12345a").is_none());
        assert!(Passcode::parse("１２３４５６").is_none());
    }

    #[test]
    fn random_is_six_digits() {
        let code = Passcode::random().unwrap();
        assert!(Passcode::parse(code.digits()).is_some());
    }
}
