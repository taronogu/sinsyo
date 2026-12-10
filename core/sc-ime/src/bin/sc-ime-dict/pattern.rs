//! The pattern syntax of Mozc's rule files: `*` is one field, `(a|b)` a
//! choice, `^` and `$` the ends. Everything else is literal.
//! Mozc の規則ファイルのパターン。`*` は 1 項目、`(a|b)` は選択、`^` と `$` は両端。

/// What may follow a match. 一致の後ろに許すもの。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Anchor {
    /// Anything. 何でもよい。
    Prefix,
    /// A comma or the end: the match stops at a field boundary.
    /// コンマか末尾。項目の境目で終わる。
    Field,
}

enum Item {
    Char(char),
    /// One or more characters other than a comma. コンマ以外の 1 文字以上。
    Field,
    Choice(Vec<Vec<Item>>),
    End,
}

pub(crate) struct Pattern {
    items: Vec<Item>,
}

impl Pattern {
    pub(crate) fn parse(text: &str) -> Result<Pattern, String> {
        let chars: Vec<char> = text.trim_start_matches('^').chars().collect();
        let mut at = 0;
        let items = sequence(&chars, &mut at)?;

        if at != chars.len() {
            return Err(format!("unbalanced pattern: {text}"));
        }
        Ok(Pattern { items })
    }

    /// Whether the pattern matches from the start of `feature`.
    /// feature の先頭からパターンが一致するか。
    pub(crate) fn matches(&self, feature: &str, anchor: Anchor) -> bool {
        let text: Vec<char> = feature.chars().collect();
        let mut ends = Vec::new();
        match_ends(&self.items, &text, 0, &mut ends);

        ends.into_iter()
            .any(|end| anchor == Anchor::Prefix || matches!(text.get(end), None | Some(',')))
    }
}

// Items up to a `|`, a `)` or the end. `|` か `)` か末尾までの要素。
fn sequence(chars: &[char], at: &mut usize) -> Result<Vec<Item>, String> {
    let mut items = Vec::new();

    while let Some(&ch) = chars.get(*at) {
        match ch {
            '|' | ')' => break,
            '(' => items.push(choice(chars, at)?),
            '*' => items.push(Item::Field),
            '$' => items.push(Item::End),
            _ => items.push(Item::Char(ch)),
        }
        if ch != '(' {
            *at += 1;
        }
    }
    Ok(items)
}

// `(a|b|c)`, starting at the bracket; leaves `at` after the closing one.
// 括弧から読む。at は閉じ括弧の次に進む。
fn choice(chars: &[char], at: &mut usize) -> Result<Item, String> {
    let mut options = Vec::new();

    loop {
        *at += 1;
        options.push(sequence(chars, at)?);
        match chars.get(*at) {
            Some('|') => {}
            Some(')') => break,
            _ => return Err("missing ')'".to_string()),
        }
    }
    *at += 1;
    Ok(Item::Choice(options))
}

// Collects every position where a match of `items` from `at` can end.
// at から items が一致し得る終了位置を全て集める。
fn match_ends(items: &[Item], text: &[char], at: usize, ends: &mut Vec<usize>) {
    let Some((item, rest)) = items.split_first() else {
        ends.push(at);
        return;
    };

    match item {
        Item::Char(ch) if text.get(at) == Some(ch) => match_ends(rest, text, at + 1, ends),
        Item::Char(_) => {}
        Item::End if at == text.len() => match_ends(rest, text, at, ends),
        Item::End => {}
        Item::Field => {
            let field = text[at..].iter().take_while(|&&ch| ch != ',').count();
            for len in 1..=field {
                match_ends(rest, text, at + len, ends);
            }
        }
        Item::Choice(options) => {
            let mut middles = Vec::new();
            for option in options {
                match_ends(option, text, at, &mut middles);
            }
            for middle in middles {
                match_ends(rest, text, middle, ends);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prefix(pattern: &str, feature: &str) -> bool {
        Pattern::parse(pattern)
            .unwrap()
            .matches(feature, Anchor::Prefix)
    }

    fn field(pattern: &str, feature: &str) -> bool {
        Pattern::parse(pattern)
            .unwrap()
            .matches(feature, Anchor::Field)
    }

    #[test]
    fn literal_prefix() {
        assert!(prefix("名詞,数", "名詞,数,アラビア数字,*,*,*,*"));
        assert!(prefix("^名詞,数", "名詞,数,アラビア数字,*,*,*,*"));
        assert!(!prefix("名詞,数", "接頭詞,数接続,*,*,*,*,*"));
        assert!(prefix("名詞", "名詞,一般,*,*,*,*,*"));
    }

    #[test]
    fn star_is_one_field() {
        assert!(prefix("助詞,*,*,*,*,*,は", "助詞,係助詞,*,*,*,*,は"));
        assert!(!prefix("助詞,*,*,*,*,*,は", "助詞,係助詞,*,*,*,は"));
        assert!(prefix(
            "動詞,*,*,*,*,基本形",
            "動詞,自立,*,*,一段,基本形,見る"
        ));
    }

    #[test]
    fn choice_and_end() {
        let rule = "^助詞,*,*,*,*,*,(は|に|で)";
        assert!(prefix(rule, "助詞,格助詞,一般,*,*,*,に"));
        assert!(prefix(rule, "助詞,格助詞,一般,*,*,*,にて"));
        assert!(!prefix(rule, "助詞,格助詞,一般,*,*,*,を"));

        let rule = "^助詞,*,*,*,*,*,(ヨ|ヨー)$";
        assert!(prefix(rule, "助詞,終助詞,*,*,*,*,ヨー"));
        assert!(!prefix(rule, "助詞,終助詞,*,*,*,*,ヨーン"));
        assert!(prefix("(形容詞,自立|連体詞),", "連体詞,*,*,*,*,*,*"));
        assert!(prefix(
            "^(助動詞|動詞),*,*,*,*,基本形",
            "動詞,自立,*,*,一段,基本形,見る"
        ));
    }

    #[test]
    fn field_anchor_stops_at_a_comma() {
        assert!(field("名詞,接尾,助数詞", "名詞,接尾,助数詞,*,*,*,*"));
        assert!(!field("名詞,接尾,助数", "名詞,接尾,助数詞,*,*,*,*"));
        assert!(field("助詞,(格助詞|連体化)", "助詞,連体化,*,*,*,*,の"));
        assert!(field("名詞,一般,*,*,*,*,*", "名詞,一般,*,*,*,*,*"));
    }

    #[test]
    fn unbalanced_is_an_error() {
        assert!(Pattern::parse("(a|b").is_err());
        assert!(Pattern::parse("a)b").is_err());
    }
}
