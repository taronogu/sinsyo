//! Candidates for one segment: the cheapest distinct paths across it, found
//! backwards with A*. The forward Viterbi cost is an exact estimate, so paths
//! come out cheapest first.
//! 1 文節の候補。区間を渡る経路を、A* で後ろから安い順に取り出す。前向きのビタビの
//! コストが正確な見積もりになるので、安い順に出てくる。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashSet};

use crate::kana;
use crate::lattice::{Join, Lattice, NONE, NodeSurface, Span, UNREACHED};

/// New candidates taken per search. 1 回の探索で取り出す新しい候補の数。
const PATH_LIMIT: usize = 20;
/// Paths this much dearer than the best are dropped: 500 x ln(10^6), as in
/// Mozc's candidate filter.
/// 最良よりこれ以上高い経路は捨てる。500 × ln(10^6)。Mozc の候補フィルターと同じ。
const COST_GAP: i32 = 6_907;
/// Upper bound on search steps, so a long segment cannot stall the keyboard.
/// 探索の手数の上限。長い文節でキーボードが止まらないようにする。
const STEP_LIMIT: usize = 2_000;

/// Ids of the words around a segment. 文節の前後の語の ID。
#[derive(Clone, Copy)]
pub(crate) struct Context {
    pub(crate) left_rid: u16,
    pub(crate) right_lid: u16,
}

/// Whether the user set the segment's length. 文節の長さを利用者が決めたか。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    Natural,
    Fixed,
}

/// Ordered candidates without repeats. 重複のない、順序つきの候補。
struct Candidates {
    list: Vec<String>,
    seen: HashSet<String>,
}

impl Candidates {
    /// False when the text was already there. 既にあれば false。
    fn add(&mut self, text: String) -> bool {
        let is_new = self.seen.insert(text.clone());
        if is_new {
            self.list.push(text);
        }
        is_new
    }
}

// A partial path from `node` to the end of the segment. node から文節の末尾までの経路。
struct Step {
    node: u32,
    /// Cost of everything after `node`. node より後ろのコスト。
    after: i32,
    /// Index of the next step towards the end. 末尾側の次の手。
    next: u32,
}

/// Candidates for `span`, best first. `first` is the conversion already
/// chosen for it; the reading in hiragana and katakana always follow.
/// span の候補を良い順に返す。first は既に選ばれた変換。ひらがなとカタカナは必ず入る。
pub(crate) fn candidates(
    lattice: &Lattice<'_>,
    span: Span,
    context: Context,
    origin: Origin,
    first: String,
) -> Vec<String> {
    let mut found = Candidates {
        list: Vec::new(),
        seen: HashSet::new(),
    };
    found.add(first);

    // A length the user chose may not be one segment, so allow any join too.
    // 利用者が決めた長さは 1 文節とは限らないので、制限なしのつなぎ方も試す。
    add_paths(lattice, span, context, Join::Inside, &mut found);
    if origin == Origin::Fixed {
        add_paths(lattice, span, context, Join::Any, &mut found);
    }
    add_words(lattice, span, context, &mut found);

    let reading = lattice.text(span);
    let katakana = kana::to_katakana(&reading);
    found.add(reading);
    found.add(katakana);
    found.list
}

fn add_paths(
    lattice: &Lattice<'_>,
    span: Span,
    context: Context,
    join: Join,
    found: &mut Candidates,
) {
    let dict = lattice.dict();
    let forward = lattice.forward(span, context.left_rid, join);
    let reached = |node: u32| forward.cost[node as usize] < UNREACHED;

    // Heap entries: estimated total, insertion number (ties stay in order), step.
    // ヒープの要素: 全体の見積もり、挿入番号（同点は挿入順）、手の番号。
    let mut heap = BinaryHeap::new();
    let mut steps: Vec<Step> = Vec::new();
    let push = |heap: &mut BinaryHeap<_>, steps: &mut Vec<Step>, step: Step| {
        let total = forward.cost[step.node as usize] + step.after;
        heap.push(Reverse((total, steps.len())));
        steps.push(step);
    };

    for node in lattice.ending(span.end, span).filter(|&n| reached(n)) {
        let after = dict.connection(lattice.node(node).rid, context.right_lid);
        let next = NONE;
        push(&mut heap, &mut steps, Step { node, after, next });
    }

    let mut best = None;
    let mut taken = 0;
    for _ in 0..STEP_LIMIT {
        let Some(Reverse((total, at))) = heap.pop() else {
            break;
        };
        let limit = *best.get_or_insert(total) + COST_GAP;
        if total > limit || taken >= PATH_LIMIT {
            break;
        }

        let node = lattice.node(steps[at].node);
        if node.begin == span.begin {
            taken += usize::from(found.add(path_text(lattice, &steps, at)));
            continue;
        }

        let after = steps[at].after + node.wcost;
        for prev in lattice.ending(node.begin, span).filter(|&n| reached(n)) {
            let rid = lattice.node(prev).rid;
            if !lattice.allows(join, rid, node.lid) {
                continue;
            }
            let after = after + dict.connection(rid, node.lid);
            if forward.cost[prev as usize] + after > limit {
                continue;
            }
            let step = Step {
                node: prev,
                after,
                next: at as u32,
            };
            push(&mut heap, &mut steps, step);
        }
    }
}

fn path_text(lattice: &Lattice<'_>, steps: &[Step], first: usize) -> String {
    let mut text = String::new();
    let mut at = first as u32;

    while at != NONE {
        let step = &steps[at as usize];
        text.push_str(&lattice.surface(step.node));
        at = step.next;
    }
    text
}

// Every dictionary word with exactly this reading, so no homophone is missing.
// 読みがちょうど一致する辞書の語を全て入れる。同音語が漏れないようにする。
fn add_words(lattice: &Lattice<'_>, span: Span, context: Context, found: &mut Candidates) {
    let dict = lattice.dict();
    let cost = |node: u32| {
        let node = &lattice.node(node);
        dict.connection(context.left_rid, node.lid)
            + node.wcost
            + dict.connection(node.rid, context.right_lid)
    };

    let mut words: Vec<u32> = lattice
        .starting(span.begin, span)
        .filter(|&node| lattice.node(node).end == span.end)
        .filter(|&node| matches!(lattice.node(node).surface, NodeSurface::Word(_)))
        .collect();
    words.sort_by_key(|&node| cost(node));

    for node in words {
        found.add(lattice.surface(node));
    }
}
