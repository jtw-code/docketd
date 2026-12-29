//! A ticket is one logical FTS document, with its note column split across
//! immutable index rows. SQLite bm25/snippet on the individual rows would
//! silently change ranking and lose phrases crossing an append boundary.
//! Read only indexed candidates, one ticket at a time. Never write on search.
use super::{terms, tokenizer::Tokenizer, Term};
use anyhow::{ensure, Result};
use rusqlite::Connection;
use std::time::{Duration, Instant};

const LIMIT: &str =
    "Search exceeded its execution budget. Narrow the filters or simplify the expression.";
// A single candidate is held in memory at a time. Check its character
// count before group_concat, and work/space before collecting positions.
const MAX_CHARS: usize = 2_000_000;

pub(crate) struct Context {
    scope: Option<String>,
    project: Option<String>,
    remaining: usize,
    started: Instant,
}
impl Context {
    pub(crate) fn new(started: Instant, scope: Option<String>, project: Option<String>) -> Self {
        Self {
            scope,
            project,
            remaining: 64_000_000,
            started,
        }
    }
    fn consume(&mut self, cost: usize) -> Result<()> {
        ensure!(
            cost <= self.remaining && self.started.elapsed() < Duration::from_secs(5),
            LIMIT
        );
        self.remaining -= cost;
        Ok(())
    }
}

struct Phrase {
    tokens: Vec<Vec<u8>>,
    prefix: bool,
    required: bool,
    documents: usize,
}

struct Tier {
    tokenizer: Tokenizer,
    phrases: Vec<Phrase>,
    candidates: String,
    width: usize,
}

#[derive(Default)]
struct Match {
    frequencies: Vec<u32>,
    length: usize,
    excerpt: String,
    best: usize,
}

impl Tier {
    fn new(db: &Connection, terms: &[Term<'_>], grams: bool) -> Result<Self> {
        let mut tokenizer = Tokenizer::new(db, grams)?;
        let mut phrases = Vec::new();
        let mut candidates = Vec::new();
        for term in terms.iter().filter(|t| !grams || t.fragment) {
            let mut tokens = Vec::new();
            let mut first = 0..0;
            tokenizer.scan(term.text, |token, a, b| {
                if tokens.is_empty() {
                    first = a..b;
                }
                tokens.push(token.to_vec());
            })?;
            let prefix = !grams && term.prefix;
            // A word phrase may cross note boundaries. Its first token
            // must still be in some row. Unquoted trigrams cannot cross
            // the newline between notes, so we can use the entire term.
            let seed = if grams { term.text } else { &term.text[first] };
            let suffix = if prefix && tokens.len() == 1 { "*" } else { "" };
            candidates.push(format!("\"{seed}\"{suffix}"));
            phrases.push(Phrase {
                tokens,
                prefix,
                required: !term.fragment,
                documents: 0,
            });
        }
        if candidates.is_empty() {
            candidates.push("\"\"".into());
        }
        Ok(Self {
            tokenizer,
            phrases,
            candidates: candidates.join(" OR "),
            width: if grams { 64 } else { 22 },
        })
    }

    fn analyze(&mut self, fields: &[&str], rank: bool, ctx: &mut Context) -> Result<Match> {
        let mut m = Match {
            frequencies: vec![0; self.phrases.len()],
            ..Match::default()
        };
        for (text, weight) in fields.iter().zip([6, 2, 3, 1, 1]) {
            if self.phrases.is_empty() {
                break;
            }
            // Pack normalized tokens together. Each position stores its
            // original byte range plus one offset into the normalized data.
            let mut data = Vec::new();
            let mut offsets = Vec::new();
            self.tokenizer.scan(text, |token, a, b| {
                data.extend_from_slice(token);
                offsets.push((a as u32, b as u32, data.len() as u32));
            })?;
            let comparisons = self
                .phrases
                .iter()
                .map(|p| p.tokens.len().max(1))
                .sum::<usize>();
            ctx.consume(offsets.len() * comparisons)?;
            m.length += offsets.len();
            let mut instances = Vec::new();
            for pos in 0..offsets.len() {
                for (i, p) in self.phrases.iter().enumerate() {
                    let end = pos + p.tokens.len();
                    if p.tokens.is_empty() || end > offsets.len() {
                        continue;
                    }
                    let mut start = if pos == 0 {
                        0
                    } else {
                        offsets[pos - 1].2 as usize
                    };
                    let found = p.tokens.iter().enumerate().all(|(j, t)| {
                        let next = offsets[pos + j].2 as usize;
                        let token = &data[start..next];
                        start = next;
                        if p.prefix && pos + j + 1 == end {
                            token.starts_with(t)
                        } else {
                            token == t
                        }
                    });
                    if found {
                        m.frequencies[i] += weight;
                        if rank {
                            ensure!(instances.len() < 1_000_000, LIMIT);
                            instances.push((pos, i));
                        }
                    }
                }
            }
            if !instances.is_empty() {
                ctx.consume(instances.len() * self.width * self.phrases.len())?;
                self.snippet(text, &offsets, &instances, &mut m);
            }
        }
        for (p, f) in self.phrases.iter_mut().zip(&m.frequencies) {
            p.documents += usize::from(*f > 0);
        }
        Ok(m)
    }

    // FTS5 snippet(): reward distinct phrases first, then frequency and
    // sentence starts. Empty highlight markers need only the winning slice.
    fn snippet(
        &self,
        text: &str,
        offsets: &[(u32, u32, u32)],
        hits: &[(usize, usize)],
        m: &mut Match,
    ) {
        let width = self.width;
        let n = offsets.len();
        let mut seen = vec![0; self.phrases.len()];
        let mut generation = 0;
        let mut sentence = 0;
        let mut last_sentence = None;
        let mut next = 0;
        let mut whitespace_start = 0;
        let mut cursor = 0;
        let mut winner = None;
        for &(pos, _) in hits {
            while next <= pos {
                let a = offsets[next].0 as usize;
                // Advance once across whitespace. Trigram offsets overlap,
                // so scanning backward at each token could be quadratic.
                for &byte in &text.as_bytes()[cursor..a] {
                    cursor += 1;
                    if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                        whitespace_start = cursor;
                    }
                }
                if whitespace_start < a
                    && whitespace_start > 0
                    && matches!(text.as_bytes()[whitespace_start - 1], b'.' | b':')
                {
                    sentence = next;
                }
                next += 1;
            }
            for (start, bonus) in [(pos, 0), (sentence, if sentence == 0 { 120 } else { 100 })] {
                // A sentence and all its matches have the same score
                // each time. Each phrase contributes at most one match
                // per position, and ties never displace the first winner.
                if bonus > 0 {
                    if n <= width || start == pos || last_sentence == Some(start) {
                        continue;
                    }
                    last_sentence = Some(start);
                }
                if m.best >= bonus + (999 + width) * self.phrases.len() {
                    continue;
                }
                generation += 1;
                let mut score = bonus;
                let mut last = start;
                let i = hits.partition_point(|&(at, _)| at < start);
                for &(at, p) in &hits[i..] {
                    if at >= start + width {
                        break;
                    }
                    score += if seen[p] == generation { 1 } else { 1000 };
                    seen[p] = generation;
                    last = at + self.phrases[p].tokens.len();
                }
                if score > m.best {
                    m.best = score;
                    let adjusted = start as isize - (width as isize - (last - start) as isize) / 2;
                    winner = Some(if bonus > 0 {
                        start
                    } else {
                        (adjusted.max(0) as usize).min(n.saturating_sub(width))
                    });
                }
            }
        }
        if let Some(start) = winner {
            let end = start + width;
            let a = if start == 0 {
                0
            } else {
                offsets[start].0 as usize
            };
            let b = if end >= n {
                text.len()
            } else {
                offsets[end - 1].1 as usize
            };
            m.excerpt = if a > 0 { "…".into() } else { String::new() };
            m.excerpt.extend(text[a..b].chars().take(280));
            if b < text.len() {
                m.excerpt.push('…');
            }
        }
    }

    fn score(&self, m: &Match, n: f64, total: f64) -> f64 {
        let norm = 1.2 * (0.25 + 0.75 * m.length as f64 / (total / n));
        self.phrases
            .iter()
            .zip(&m.frequencies)
            .map(|(p, &f)| {
                let df = p.documents as f64;
                let idf = ((n - df + 0.5) / (df + 0.5)).ln();
                let idf = if idf <= 0. { 1e-6 } else { idf };
                let f = f as f64;
                -idf * ((f * 2.2) / (f + norm))
            })
            .sum()
    }
}

pub(crate) fn matches(
    db: &Connection,
    q: &str,
    any: bool,
    rank: bool,
    ctx: &mut Context,
) -> Result<String> {
    let terms = terms(q);
    let mut words = Tier::new(db, &terms, false)?;
    let mut parts = Tier::new(db, &terms, true)?;
    let mut stmt = db.prepare_cached(include_str!("candidates.sql"))?;
    let mut rows = stmt.query(rusqlite::params![
        words.candidates,
        parts.candidates,
        MAX_CHARS,
        ctx.scope,
        ctx.project
    ])?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let field = |i: usize| -> rusqlite::Result<&str> { Ok(row.get_ref(i)?.as_str()?) };
        ensure!(
            !matches!(row.get_ref(4)?, rusqlite::types::ValueRef::Null),
            LIMIT
        );
        let fields = [field(1)?, field(2)?, field(3)?, field(4)?, field(5)?];
        let bytes = fields.iter().map(|x| x.len()).sum::<usize>();
        ctx.consume(bytes + 128)?;
        let w = if row.get::<_, bool>(6)? {
            words.analyze(&fields, rank, ctx)?
        } else {
            Match::default()
        };
        let pass = |m: &Match| {
            !m.frequencies.is_empty()
                && (if any {
                    m.frequencies.iter().any(|&f| f != 0)
                } else {
                    m.frequencies.iter().all(|&f| f != 0)
                })
        };
        let word_match = pass(&w);
        let required_missing = !any
            && words
                .phrases
                .iter()
                .enumerate()
                .any(|(i, p)| p.required && w.frequencies.get(i).copied().unwrap_or_default() == 0);
        let eligible = !word_match && !required_missing;
        let rid = row.get::<_, i64>(0)?;
        if word_match {
            found.push((rid, w, 0));
        }
        if row.get::<_, bool>(7)? {
            // Even a word winner affects global fragment IDF. For one
            // unquoted term the trigram index gives that fact exactly.
            if !eligible && parts.phrases.len() == 1 {
                parts.phrases[0].documents += 1;
            } else if rank || eligible {
                let f = parts.analyze(&fields, rank && eligible, ctx)?;
                if eligible && pass(&f) {
                    found.push((rid, f, 1));
                }
            }
        }
        if let Some((_, m, _)) = found.last().filter(|h| h.0 == rid) {
            ctx.consume(m.frequencies.len() * 4 + m.excerpt.len() * 4)?;
        }
    }
    let (n, lengths) = if rank && !found.is_empty() {
        // Use only the visible corpus for IDF, document count and mean
        // length. Otherwise hidden projects could alter visible ordering.
        db.query_row(
            "SELECT count(*),sum(words+note_words),sum(grams+max(0,note_chars-2))
             FROM search_lengths JOIN tickets USING(id)
             WHERE (?1 IS NULL OR project IN (SELECT value FROM json_each(?1)))
               AND (?2 IS NULL OR project=?2)",
            rusqlite::params![ctx.scope, ctx.project],
            |r| {
                Ok((
                    r.get::<_, f64>(0)?,
                    [r.get::<_, f64>(1)?, r.get::<_, f64>(2)?],
                ))
            },
        )?
    } else {
        (0., [0., 0.])
    };
    let tiers = [words, parts];
    let results: Vec<_> = found
        .into_iter()
        .map(|(rid, m, i)| {
            let score = if rank {
                tiers[i].score(&m, n, lengths[i])
            } else {
                0.
            };
            (rid, m.excerpt, score, i)
        })
        .collect();
    Ok(serde_json::to_string(&results)?)
}
