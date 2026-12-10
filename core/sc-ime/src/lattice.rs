//! Word lattice over the input and the cheapest path through it (Viterbi).
//! 入力の上に作る語の格子と、その最小コスト経路（ビタビ）。
//!
//! ```text
//!  position  0    1    2    3    4
//!  input       あ   し   た   の
//!            ├─ 明日 ──────┤├ の ┤
//!            ├ 足 ────┤├ 田 ┤
//!            ├ あ ┤├ 下 ───┤        every word of the dictionary that fits
//!
//!  path cost = word costs + connection costs between neighbours
//! ```

use crate::dict::{Dict, Surface, Token};
use crate::kana;

/// "No node". ノードなし。
pub(crate) const NONE: u32 = u32::MAX;
/// Cost of an unreachable node. 到達できないノードのコスト。
pub(crate) const UNREACHED: i32 = i32::MAX / 4;
/// Id of the virtual words before and after the input. 入力の前後に置く仮想の語の ID。
pub(crate) const EDGE_ID: u16 = 0;
/// Cost of a single kana used as a word of its own; Mozc's value.
/// かな 1 文字を単独の語として使うコスト。Mozc と同じ値。
const UNKNOWN_COST: i32 = 32_767;

/// Which neighbours may be joined. 隣り合う語をつなげてよい条件。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Join {
    /// Any pair. 制限なし。
    Any,
    /// Only pairs that stay inside one segment. 同じ文節に収まる組だけ。
    Inside,
}

/// Half-open range of input positions. 入力位置の半開区間。
#[derive(Clone, Copy)]
pub(crate) struct Span {
    pub(crate) begin: usize,
    pub(crate) end: usize,
}

#[derive(Clone, Copy)]
pub(crate) enum NodeSurface {
    /// A dictionary word. 辞書の語。
    Word(Surface),
    /// The input characters as typed. 入力した文字のまま。
    Raw,
}

pub(crate) struct Node {
    pub(crate) begin: usize,
    pub(crate) end: usize,
    pub(crate) lid: u16,
    pub(crate) rid: u16,
    pub(crate) wcost: i32,
    pub(crate) surface: NodeSurface,
}

/// Cheapest cost to reach each node, and the node before it on that route.
/// 各ノードへの最小コストと、その経路で 1 つ前のノード。
pub(crate) struct Forward {
    pub(crate) cost: Vec<i32>,
    pub(crate) prev: Vec<u32>,
}

// Cheapest route that ends in a word with this right id. 右 ID がこの値の語で終わる最小経路。
struct Left {
    rid: u16,
    cost: i32,
    node: u32,
}

// Characters outside the dictionary's readings, by how they join.
// 辞書の読みにない文字の、つながり方による分類。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Kana,
    Digit,
    Period,
    Comma,
    Open,
    Close,
    Other,
}

fn class(ch: char) -> Class {
    if kana::code(ch) != kana::RAW {
        return Class::Kana;
    }
    match ch {
        '0'..='9' | '０'..='９' => Class::Digit,
        '。' | '．' | '.' | '！' | '？' | '!' | '?' | '…' | '‥' => Class::Period,
        '、' | '，' | ',' => Class::Comma,
        '（' | '(' | '「' | '『' | '【' | '［' | '[' | '｛' | '{' | '〈' | '《' => {
            Class::Open
        }
        '）' | ')' | '」' | '』' | '】' | '］' | ']' | '｝' | '}' | '〉' | '》' => {
            Class::Close
        }
        _ => Class::Other,
    }
}

pub(crate) struct Lattice<'a> {
    dict: &'a Dict,
    chars: Vec<char>,
    codes: Vec<u8>,
    /// Positions no word crosses: both ends of the input, and the segment
    /// ends the user set.
    /// 語がまたがない位置。入力の両端と、利用者が決めた文節の端。
    cuts: Vec<bool>,
    nodes: Vec<Node>,
    begins: Vec<Vec<u32>>,
    ends: Vec<Vec<u32>>,
}

impl<'a> Lattice<'a> {
    /// `cuts` has one entry per position, ends included; both ends are set.
    /// cuts は位置ごとに 1 要素（両端を含む）。両端は立っている。
    pub(crate) fn build(dict: &'a Dict, chars: Vec<char>, cuts: Vec<bool>) -> Lattice<'a> {
        let len = chars.len();
        let mut lattice = Lattice {
            dict,
            codes: chars.iter().map(|&ch| kana::code(ch)).collect(),
            chars,
            cuts,
            nodes: Vec::new(),
            begins: vec![Vec::new(); len + 1],
            ends: vec![Vec::new(); len + 1],
        };
        let mut tokens = Vec::new();

        for begin in 0..len {
            let limit = (begin + 1..len).find(|&p| lattice.cuts[p]).unwrap_or(len);

            if lattice.codes[begin] == kana::RAW {
                lattice.add_raw_run(begin, limit);
                continue;
            }
            lattice.add_words(begin, limit, &mut tokens);
            lattice.add(begin, begin + 1, dict.special.unknown, UNKNOWN_COST);
        }

        // Equal left ids sit together, so Viterbi works out each id once.
        // 同じ左 ID を隣に並べる。ビタビが ID ごとに 1 回だけ計算できる。
        let Lattice { nodes, begins, .. } = &mut lattice;
        for list in begins {
            list.sort_by_key(|&node| nodes[node as usize].lid);
        }
        lattice
    }

    // All dictionary words that start at `begin`. begin から始まる辞書の語を全て入れる。
    fn add_words(&mut self, begin: usize, limit: usize, tokens: &mut Vec<Token>) {
        for end in begin + 1..=limit {
            if self.codes[end - 1] == kana::RAW {
                break;
            }
            let probe = self.dict.probe(&self.codes[begin..end]);

            if let Some(span) = probe.tokens {
                tokens.clear();
                self.dict.tokens(span, tokens);
                for token in tokens.iter() {
                    let surface = NodeSurface::Word(token.surface);
                    self.push(begin, end, token.lid, token.rid, token.cost, surface);
                }
            }
            if !probe.extends {
                break;
            }
        }
    }

    // A run of non-kana characters of one class becomes one word.
    // かな以外の、同じ種類の文字の並びは 1 語にする。
    fn add_raw_run(&mut self, begin: usize, limit: usize) {
        let kind = class(self.chars[begin]);
        let continues = begin > 0 && !self.cuts[begin] && class(self.chars[begin - 1]) == kind;
        if continues {
            return;
        }

        let end = (begin + 1..limit)
            .find(|&p| class(self.chars[p]) != kind)
            .unwrap_or(limit);
        let special = self.dict.special;
        let id = match kind {
            Class::Digit => special.number,
            Class::Period => special.period,
            Class::Comma => special.comma,
            Class::Open => special.open,
            Class::Close => special.close,
            Class::Kana | Class::Other => special.unknown,
        };
        self.add(begin, end, id, 0);
    }

    fn add(&mut self, begin: usize, end: usize, id: u16, cost: i32) {
        self.push(begin, end, id, id, cost, NodeSurface::Raw);
    }

    fn push(
        &mut self,
        begin: usize,
        end: usize,
        lid: u16,
        rid: u16,
        cost: i32,
        surface: NodeSurface,
    ) {
        // A cut starts and ends a segment, like the ends of the input.
        // 切れ目は、入力の両端と同じく文節の始まりと終わりになる。
        let mut wcost = cost;
        if self.cuts[begin] {
            wcost += self.dict.prefix_penalty(lid);
        }
        if self.cuts[end] {
            wcost += self.dict.suffix_penalty(rid);
        }

        let node = self.nodes.len() as u32;
        self.nodes.push(Node {
            begin,
            end,
            lid,
            rid,
            wcost,
            surface,
        });
        self.begins[begin].push(node);
        self.ends[end].push(node);
    }

    pub(crate) fn len(&self) -> usize {
        self.chars.len()
    }

    pub(crate) fn node(&self, id: u32) -> &Node {
        &self.nodes[id as usize]
    }

    pub(crate) fn is_cut(&self, at: usize) -> bool {
        self.cuts[at]
    }

    pub(crate) fn dict(&self) -> &Dict {
        self.dict
    }

    pub(crate) fn text(&self, span: Span) -> String {
        self.chars[span.begin..span.end].iter().collect()
    }

    pub(crate) fn surface(&self, node: u32) -> String {
        let node = self.node(node);
        let span = Span {
            begin: node.begin,
            end: node.end,
        };

        match node.surface {
            NodeSurface::Raw => self.text(span),
            NodeSurface::Word(surface) => self
                .dict
                .surface(surface, &self.codes[node.begin..node.end]),
        }
    }

    /// Nodes that begin at `at` and end inside the span. at から始まり、区間内で終わるノード。
    pub(crate) fn starting(&self, at: usize, span: Span) -> impl Iterator<Item = u32> + '_ {
        let inside = move |&node: &u32| self.node(node).end <= span.end;
        self.begins[at].iter().copied().filter(inside)
    }

    /// Nodes that end at `at` and begin inside the span. at で終わり、区間内から始まるノード。
    pub(crate) fn ending(&self, at: usize, span: Span) -> impl Iterator<Item = u32> + '_ {
        let inside = move |&node: &u32| self.node(node).begin >= span.begin;
        self.ends[at].iter().copied().filter(inside)
    }

    pub(crate) fn allows(&self, join: Join, rid: u16, lid: u16) -> bool {
        join == Join::Any || !self.dict.is_boundary(rid, lid)
    }

    /// Viterbi over the nodes inside `span`, after a word with right id
    /// `left_rid`.
    /// 区間内のノードに対するビタビ。直前の語の右 ID は left_rid。
    pub(crate) fn forward(&self, span: Span, left_rid: u16, join: Join) -> Forward {
        let mut forward = Forward {
            cost: vec![UNREACHED; self.nodes.len()],
            prev: vec![NONE; self.nodes.len()],
        };

        for at in span.begin..span.end {
            let lefts = if at == span.begin {
                vec![Left {
                    rid: left_rid,
                    cost: 0,
                    node: NONE,
                }]
            } else {
                self.lefts(at, span, &forward.cost)
            };
            // The first word follows the context whatever the rule says.
            // 先頭の語は、条件に関係なく文脈に続く。
            let rule = if at == span.begin { Join::Any } else { join };
            let mut cached: Option<(u16, Option<(i32, u32)>)> = None;

            for node in self.starting(at, span) {
                let lid = self.node(node).lid;
                let best = match cached {
                    Some((id, best)) if id == lid => best,
                    _ => self.best_left(&lefts, lid, rule),
                };
                cached = Some((lid, best));

                if let Some((cost, prev)) = best {
                    forward.cost[node as usize] = cost + self.node(node).wcost;
                    forward.prev[node as usize] = prev;
                }
            }
        }
        forward
    }

    // One entry per right id among the reached nodes that end at `at`.
    // at で終わる到達済みノードを、右 ID ごとに 1 つにまとめる。
    fn lefts(&self, at: usize, span: Span, cost: &[i32]) -> Vec<Left> {
        let mut lefts: Vec<Left> = self
            .ending(at, span)
            .filter(|&node| cost[node as usize] < UNREACHED)
            .map(|node| Left {
                rid: self.node(node).rid,
                cost: cost[node as usize],
                node,
            })
            .collect();

        lefts.sort_by_key(|left| (left.rid, left.cost));
        lefts.dedup_by_key(|left| left.rid);
        lefts
    }

    fn best_left(&self, lefts: &[Left], lid: u16, join: Join) -> Option<(i32, u32)> {
        lefts
            .iter()
            .filter(|left| self.allows(join, left.rid, lid))
            .map(|left| (left.cost + self.dict.connection(left.rid, lid), left.node))
            .min_by_key(|&(cost, _)| cost)
    }

    /// Cheapest path over the whole input, as node ids in order.
    /// 入力全体の最小コスト経路。ノード ID を順に並べたもの。
    pub(crate) fn best_path(&self) -> Vec<u32> {
        let span = Span {
            begin: 0,
            end: self.len(),
        };
        let forward = self.forward(span, EDGE_ID, Join::Any);
        let total = |node: u32| {
            let rid = self.node(node).rid;
            forward.cost[node as usize] + self.dict.connection(rid, EDGE_ID)
        };

        let mut path = Vec::new();
        let mut node = self
            .ending(span.end, span)
            .filter(|&node| forward.cost[node as usize] < UNREACHED)
            .min_by_key(|&node| total(node))
            .unwrap_or(NONE);

        while node != NONE {
            path.push(node);
            node = forward.prev[node as usize];
        }
        path.reverse();
        path
    }
}
