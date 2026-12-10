//! The pictures of the confirmation string (spec 5.5).
//! 確認用の絵記号の表（仕様 5.5）。

/// The 64 pictures, indexed by a 6-bit symbol. The order is part of the
/// protocol: every device must show the same picture for the same index.
/// 6 ビットの番号で引く 64 種の絵。順番はプロトコルの一部で、どの端末も同じ番号に同じ絵を出す。
pub const SAS_EMOJI: [&str; 64] = [
    "🐶", "🐱", "🐭", "🐰", "🦊", "🐻", "🐼", "🐨", "🐯", "🦁", "🐮", "🐷", "🐸", "🐵", "🐔", "🐧",
    "🐦", "🦆", "🦉", "🐴", "🦄", "🐝", "🦋", "🐌", "🐞", "🐢", "🐍", "🐙", "🦀", "🐠", "🐬", "🐳",
    "🌵", "🌲", "🌴", "🍀", "🌻", "🌷", "🍄", "🌙", "⭐", "☀️", "☁️", "⚡", "🔥", "💧", "🌈", "❄️",
    "🍎", "🍊", "🍋", "🍌", "🍉", "🍇", "🍓", "🍒", "🔑", "🔔", "🎈", "🎁", "⚓", "🚀", "🚲", "⏰",
];

#[cfg(test)]
mod tests {
    use super::SAS_EMOJI;
    use std::collections::HashSet;

    #[test]
    fn pictures_are_distinct() {
        let distinct: HashSet<&str> = SAS_EMOJI.iter().copied().collect();

        assert_eq!(distinct.len(), SAS_EMOJI.len());
    }

    // The table is fixed: changing it breaks the comparison with older apps.
    // 表は固定。変えると、古いアプリとの照合が合わなくなる。
    #[test]
    fn table_is_unchanged() {
        assert_eq!(
            SAS_EMOJI.concat(),
            "🐶🐱🐭🐰🦊🐻🐼🐨🐯🦁🐮🐷🐸🐵🐔🐧🐦🦆🦉🐴🦄🐝🦋🐌🐞🐢🐍🐙🦀🐠🐬🐳🌵🌲🌴🍀🌻🌷🍄🌙⭐☀️☁️⚡🔥💧🌈❄️🍎🍊🍋🍌🍉🍇🍓🍒🔑🔔🎈🎁⚓🚀🚲⏰"
        );
    }
}
