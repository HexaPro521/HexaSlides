//! Editing operations on rich text. Positions are (paragraph, character) pairs.
use crate::model::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    pub para: usize,
    pub ch: usize,
}
impl Pos {
    pub fn new(para: usize, ch: usize) -> Self {
        Self { para, ch }
    }
}

pub fn end(b: &TextBody) -> Pos {
    let p = b.paras.len() - 1;
    Pos::new(p, b.paras[p].len())
}
/// Keeps a position valid after the text changed underneath it.
pub fn clamp(b: &TextBody, p: Pos) -> Pos {
    let para = p.para.min(b.paras.len() - 1);
    Pos::new(para, p.ch.min(b.paras[para].len()))
}

/// Splits so that a run starts exactly at `ch`; returns that run's index.
fn split_run(p: &mut Para, ch: usize) -> usize {
    let mut at = 0;
    for i in 0..p.runs.len() {
        let n = p.runs[i].text.chars().count();
        if ch == at {
            return i;
        }
        if ch < at + n {
            let byte = p.runs[i].text.char_indices().nth(ch - at).unwrap().0;
            let tail = p.runs[i].text.split_off(byte);
            let style = p.runs[i].style.clone();
            p.runs.insert(i + 1, Run { text: tail, style });
            return i + 1;
        }
        at += n;
    }
    p.runs.len()
}

/// Merges equal neighbours and drops empty runs, keeping at least one.
pub fn tidy(p: &mut Para) {
    let fallback = p.runs.first().map(|r| r.style.clone()).unwrap_or_default();
    let mut out: Vec<Run> = vec![];
    for r in p.runs.drain(..) {
        if r.text.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(l) if l.style == r.style => l.text.push_str(&r.text),
            _ => out.push(r),
        }
    }
    if out.is_empty() {
        out.push(Run { text: String::new(), style: fallback });
    }
    p.runs = out;
}

/// Style that typing at `p` would use: that of the character before it.
pub fn style_at(b: &TextBody, p: Pos) -> TextStyle {
    let para = &b.paras[p.para.min(b.paras.len() - 1)];
    let mut at = 0;
    for r in &para.runs {
        let n = r.text.chars().count();
        if p.ch <= at + n && (p.ch > at || p.ch == 0) {
            return r.style.clone();
        }
        at += n;
    }
    para.runs.last().unwrap().style.clone()
}

pub fn insert(b: &mut TextBody, at: Pos, text: &str, style: &TextStyle) -> Pos {
    let mut pos = at;
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            pos = split_para(b, pos);
        }
        let line: String = line.chars().filter(|c| !c.is_control() || *c == '\t').collect();
        if line.is_empty() {
            continue;
        }
        let p = &mut b.paras[pos.para];
        let i = split_run(p, pos.ch);
        pos.ch += line.chars().count();
        p.runs.insert(i, Run { text: line, style: style.clone() });
        tidy(p);
    }
    pos
}

pub fn split_para(b: &mut TextBody, at: Pos) -> Pos {
    let style = style_at(b, at);
    let p = &mut b.paras[at.para];
    let i = split_run(p, at.ch);
    let mut next = p.clone();
    next.runs = p.runs.split_off(i);
    for q in [&mut *p, &mut next] {
        if q.runs.is_empty() {
            q.runs.push(Run { text: String::new(), style: style.clone() });
        }
        tidy(q);
    }
    b.paras.insert(at.para + 1, next);
    Pos::new(at.para + 1, 0)
}

pub fn delete(b: &mut TextBody, a: Pos, z: Pos) -> Pos {
    let (a, z) = (a.min(z), a.max(z));
    if a == z {
        return a;
    }
    // Cut from the back so that indices stay valid.
    let j = split_run(&mut b.paras[z.para], z.ch);
    let tail = b.paras[z.para].runs.split_off(j);
    let i = split_run(&mut b.paras[a.para], a.ch);
    let mut keep = b.paras[a.para].runs[i.saturating_sub(1).min(b.paras[a.para].runs.len() - 1)].clone();
    keep.text.clear();
    b.paras[a.para].runs.truncate(i);
    b.paras[a.para].runs.push(keep);
    b.paras[a.para].runs.extend(tail);
    b.paras.drain(a.para + 1..=z.para);
    tidy(&mut b.paras[a.para]);
    a
}

/// Applies `f` to each run in the range, and to empty paragraphs inside it.
pub fn restyle(b: &mut TextBody, a: Pos, z: Pos, mut f: impl FnMut(&mut TextStyle)) {
    let (a, z) = (a.min(z), a.max(z));
    for i in a.para..=z.para {
        let p = &mut b.paras[i];
        let from = if i == a.para { a.ch } else { 0 };
        let to = if i == z.para { z.ch } else { p.len() };
        if p.is_empty() {
            f(&mut p.runs[0].style);
            continue;
        }
        let s = split_run(p, from);
        let e = split_run(p, to);
        p.runs[s..e].iter_mut().for_each(|r| f(&mut r.style));
        tidy(p);
    }
}

/// The part of the text between two positions, with its formatting.
pub fn slice(b: &TextBody, a: Pos, z: Pos) -> Vec<Para> {
    let (a, z) = (a.min(z), a.max(z));
    let mut t = b.clone();
    let e = end(&t);
    delete(&mut t, z, e);
    delete(&mut t, Pos::default(), a);
    t.paras
}
pub fn slice_text(b: &TextBody, a: Pos, z: Pos) -> String {
    slice(b, a, z).iter().map(Para::text).collect::<Vec<_>>().join("\n")
}

pub fn insert_paras(b: &mut TextBody, at: Pos, paras: &[Para]) -> Pos {
    let mut pos = at;
    for (i, p) in paras.iter().enumerate() {
        if i > 0 {
            pos = split_para(b, pos);
            let q = &mut b.paras[pos.para];
            (q.align, q.list, q.level) = (p.align, p.list.clone(), p.level);
        }
        for r in &p.runs {
            pos = insert(b, pos, &r.text, &r.style);
        }
    }
    pos
}

pub fn left(b: &TextBody, p: Pos) -> Pos {
    if p.ch > 0 {
        Pos::new(p.para, p.ch - 1)
    } else if p.para > 0 {
        Pos::new(p.para - 1, b.paras[p.para - 1].len())
    } else {
        p
    }
}
pub fn right(b: &TextBody, p: Pos) -> Pos {
    if p.ch < b.paras[p.para].len() {
        Pos::new(p.para, p.ch + 1)
    } else if p.para + 1 < b.paras.len() {
        Pos::new(p.para + 1, 0)
    } else {
        p
    }
}
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '\''
}
pub fn word_left(b: &TextBody, p: Pos) -> Pos {
    if p.ch == 0 {
        return left(b, p);
    }
    let t: Vec<char> = b.paras[p.para].text().chars().collect();
    let mut i = p.ch;
    while i > 0 && !is_word(t[i - 1]) {
        i -= 1;
    }
    while i > 0 && is_word(t[i - 1]) {
        i -= 1;
    }
    Pos::new(p.para, i)
}
pub fn word_right(b: &TextBody, p: Pos) -> Pos {
    let t: Vec<char> = b.paras[p.para].text().chars().collect();
    if p.ch == t.len() {
        return right(b, p);
    }
    let mut i = p.ch;
    while i < t.len() && is_word(t[i]) {
        i += 1;
    }
    while i < t.len() && !is_word(t[i]) {
        i += 1;
    }
    Pos::new(p.para, i)
}
pub fn word_at(b: &TextBody, p: Pos) -> (Pos, Pos) {
    let t: Vec<char> = b.paras[p.para].text().chars().collect();
    let (mut s, mut e) = (p.ch.min(t.len()), p.ch.min(t.len()));
    while s > 0 && is_word(t[s - 1]) {
        s -= 1;
    }
    while e < t.len() && is_word(t[e]) {
        e += 1;
    }
    if s == e && e < t.len() {
        e += 1;
    }
    (Pos::new(p.para, s), Pos::new(p.para, e))
}

/// Matches of `needle` as (start, end) positions, none spanning paragraphs.
pub fn find(b: &TextBody, needle: &str, case: bool) -> Vec<(Pos, Pos)> {
    // Folding one character to one keeps indices aligned with the original text.
    let fold = |c: char| if case { c } else { c.to_lowercase().next().unwrap_or(c) };
    let n: Vec<char> = needle.chars().map(fold).collect();
    let mut out = vec![];
    if n.is_empty() {
        return out;
    }
    for (pi, p) in b.paras.iter().enumerate() {
        let t: Vec<char> = p.text().chars().map(fold).collect();
        let mut i = 0;
        while i + n.len() <= t.len() {
            if t[i..i + n.len()] == n[..] {
                out.push((Pos::new(pi, i), Pos::new(pi, i + n.len())));
                i += n.len();
            } else {
                i += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    fn body(t: &str) -> TextBody {
        TextBody::new(t, TextStyle::default(), Align::Left, Anchor::Top)
    }

    #[test]
    fn insert_and_split() {
        let mut b = body("héllo");
        let p = insert(&mut b, Pos::new(0, 2), "X\nY", &TextStyle::default());
        assert_eq!(b.plain(), "héX\nYllo");
        assert_eq!(p, Pos::new(1, 1));
    }
    #[test]
    fn delete_across_paragraphs_keeps_styles() {
        let mut b = body("one\ntwo\nthree");
        restyle(&mut b, Pos::new(2, 0), Pos::new(2, 5), |s| s.bold = true);
        delete(&mut b, Pos::new(0, 1), Pos::new(2, 2));
        assert_eq!(b.plain(), "oree");
        assert_eq!(b.paras[0].runs.len(), 2);
        assert!(!b.paras[0].runs[0].style.bold && b.paras[0].runs[1].style.bold);
    }
    #[test]
    fn deleting_everything_keeps_the_style() {
        let mut b = body("abc");
        b.each_style(|s| s.size = 44.0);
        let e = end(&b);
        delete(&mut b, Pos::default(), e);
        assert!(b.is_empty());
        assert_eq!(b.paras[0].runs[0].style.size, 44.0);
    }
    #[test]
    fn restyle_middle_then_undo_merges() {
        let mut b = body("abcdef");
        restyle(&mut b, Pos::new(0, 2), Pos::new(0, 4), |s| s.italic = true);
        assert_eq!(b.paras[0].runs.len(), 3);
        restyle(&mut b, Pos::new(0, 0), Pos::new(0, 6), |s| s.italic = false);
        assert_eq!(b.paras[0].runs.len(), 1);
    }
    #[test]
    fn slices() {
        let b = body("one\ntwo\nthree");
        assert_eq!(slice_text(&b, Pos::new(0, 1), Pos::new(2, 2)), "ne\ntwo\nth");
        let mut c = body("[]");
        insert_paras(&mut c, Pos::new(0, 1), &slice(&b, Pos::new(0, 1), Pos::new(1, 2)));
        assert_eq!(c.plain(), "[ne\ntw]");
    }
    #[test]
    fn words_and_find() {
        let b = body("Hello big world");
        assert_eq!(word_right(&b, Pos::new(0, 0)), Pos::new(0, 6));
        assert_eq!(word_left(&b, Pos::new(0, 15)), Pos::new(0, 10));
        assert_eq!(word_at(&b, Pos::new(0, 7)), (Pos::new(0, 6), Pos::new(0, 9)));
        assert_eq!(find(&b, "BIG", false), vec![(Pos::new(0, 6), Pos::new(0, 9))]);
        assert!(find(&b, "BIG", true).is_empty());
    }
}
