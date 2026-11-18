//! Related notes by TF-IDF cosine similarity over note prose. No stemming
//! beyond a trailing plural "s", accents folded, English and French stoplists.

use std::collections::HashMap;

use glyphdex_core::{Note, Vault};

use crate::mentions::load_texts;

const STOP: &[&str] = &[
    // English
    "the", "and", "for", "are", "but", "not", "you", "all", "any", "can", "had", "her", "was",
    "one", "our", "out", "has", "have", "him", "his", "how", "its", "may", "new", "now", "old",
    "see", "two", "who", "did", "get", "she", "use", "that", "this", "with", "from", "they",
    "will", "would", "there", "their", "what", "about", "which", "when", "your", "been", "were",
    "than", "then", "them", "these", "some", "into", "also", "more", "other", "such", "only",
    "just", "like", "over", "very", "should", "could", "does", "done", "where", "while", "being",
    // French
    "les", "des", "une", "est", "pas", "que", "qui", "dans", "pour", "sur", "par", "avec", "sans",
    "sous", "plus", "mais", "ont", "sont", "aux", "ces", "cet", "cette", "ses", "son", "leur",
    "leurs", "nous", "vous", "ils", "elle", "elles", "comme", "donc", "entre", "tout", "tous",
    "etre", "avoir", "fait", "faire", "aussi", "ete", "peut", "bien", "tres", "ainsi", "dont",
    "chez", "vers", "apres", "avant", "cela", "ceci", "meme", "autre", "autres",
];

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    }
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF)
}

fn push_word(w: &mut String, out: &mut Vec<String>) {
    if w.chars().count() >= 3 && !w.chars().all(|c| c.is_numeric()) {
        let mut t = std::mem::take(w);
        if STOP.contains(&t.as_str()) {
            return;
        }
        if t.len() > 3 && t.ends_with('s') && !t.ends_with("ss") {
            t.pop();
        }
        out.push(t);
    }
    w.clear();
}

/// Lowercase, accent folded terms of `text`. CJK text yields character bigrams.
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut w = String::new();
    let mut prev_cjk: Option<char> = None;
    for c in text.chars() {
        if is_cjk(c) {
            push_word(&mut w, &mut out);
            if let Some(p) = prev_cjk {
                out.push(format!("{p}{c}"));
            }
            prev_cjk = Some(c);
        } else {
            prev_cjk = None;
            if c.is_alphanumeric() {
                w.extend(c.to_lowercase().map(fold));
            } else {
                push_word(&mut w, &mut out);
            }
        }
    }
    push_word(&mut w, &mut out);
    out
}

pub struct Similarity {
    paths: Vec<String>,
    /// Per document: sorted `(term, weight)`, L2 normalised.
    docs: Vec<Vec<(u32, f32)>>,
    /// Per term: `(doc, weight)`.
    postings: HashMap<u32, Vec<(u32, f32)>>,
    index: HashMap<String, usize>,
}

impl Similarity {
    pub fn build(vault: &Vault) -> Similarity {
        let texts = load_texts(vault)
            .into_iter()
            .map(|(rel, t)| {
                let prose = Note::parse(&t).prose_text();
                (rel, prose)
            })
            .collect();
        Similarity::from_texts(texts)
    }

    /// Builds from `(path, prose)` pairs. Terms present in one document only, or
    /// in more than half of them, are ignored (they cannot discriminate).
    pub fn from_texts(texts: Vec<(String, String)>) -> Similarity {
        let n = texts.len();
        let mut ids: HashMap<String, u32> = HashMap::new();
        let mut tfs: Vec<HashMap<u32, u32>> = Vec::with_capacity(n);
        let mut df: HashMap<u32, u32> = HashMap::new();
        for (_, text) in &texts {
            let mut tf: HashMap<u32, u32> = HashMap::new();
            for tok in tokenize(text) {
                let next = ids.len() as u32;
                let id = *ids.entry(tok).or_insert(next);
                *tf.entry(id).or_default() += 1;
            }
            for &t in tf.keys() {
                *df.entry(t).or_default() += 1;
            }
            tfs.push(tf);
        }
        let max_df = if n >= 10 { n as u32 / 2 } else { n as u32 };
        let mut docs = Vec::with_capacity(n);
        let mut postings: HashMap<u32, Vec<(u32, f32)>> = HashMap::new();
        for (d, tf) in tfs.iter().enumerate() {
            let mut v: Vec<(u32, f32)> = tf
                .iter()
                .filter(|(t, _)| (2..=max_df).contains(&df[t]))
                .map(|(&t, &c)| {
                    let idf = (n as f32 / df[&t] as f32).ln() + 1.0;
                    (t, (1.0 + (c as f32).ln()) * idf)
                })
                .collect();
            v.sort_by_key(|&(t, _)| t);
            let norm = v.iter().map(|&(_, w)| w * w).sum::<f32>().sqrt();
            if norm > 0.0 {
                for e in &mut v {
                    e.1 /= norm;
                }
            }
            for &(t, w) in &v {
                postings.entry(t).or_default().push((d as u32, w));
            }
            docs.push(v);
        }
        let paths: Vec<String> = texts.into_iter().map(|(p, _)| p).collect();
        let index = paths
            .iter()
            .cloned()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        Similarity {
            paths,
            docs,
            postings,
            index,
        }
    }

    /// The `k` most similar notes to `path`, best first (cosine, 0..1), ties by
    /// path. Empty when the note is unknown. The note itself is excluded.
    pub fn related(&self, path: &str, k: usize) -> Vec<(String, f32)> {
        let Some(&d) = self.index.get(path) else {
            return Vec::new();
        };
        let mut score: HashMap<u32, f32> = HashMap::new();
        for &(t, w) in &self.docs[d] {
            for &(o, ow) in &self.postings[&t] {
                if o as usize != d {
                    *score.entry(o).or_default() += w * ow;
                }
            }
        }
        let mut v: Vec<(usize, f32)> = score.into_iter().map(|(o, s)| (o as usize, s)).collect();
        v.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.paths[a.0].cmp(&self.paths[b.0]))
        });
        v.truncate(k);
        v.into_iter()
            .map(|(o, s)| (self.paths[o].clone(), s))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus() -> Similarity {
        Similarity::from_texts(vec![
            (
                "a.md".into(),
                "The cockpit design system uses angular components and tokens".into(),
            ),
            (
                "b.md".into(),
                "Angular components for the cockpit: design tokens and themes".into(),
            ),
            (
                "c.md".into(),
                "Recette de la tarte aux pommes avec de la cannelle".into(),
            ),
            (
                "d.md".into(),
                "Tarte aux poires et cannelle, une recette facile".into(),
            ),
            (
                "e.md".into(),
                "Quarterly budget forecast spreadsheet".into(),
            ),
        ])
    }

    #[test]
    fn neighbours_are_the_topical_twins() {
        let s = corpus();
        assert_eq!(s.related("a.md", 1)[0].0, "b.md");
        assert_eq!(s.related("b.md", 1)[0].0, "a.md");
        assert_eq!(s.related("c.md", 1)[0].0, "d.md");
        assert!(s.related("e.md", 3).is_empty());
        assert!(s.related("missing.md", 3).is_empty());
    }

    #[test]
    fn excludes_self_and_orders_by_score() {
        let r = corpus().related("a.md", 10);
        assert!(r.iter().all(|(p, _)| p != "a.md"));
        assert!(r.windows(2).all(|w| w[0].1 >= w[1].1));
    }

    #[test]
    fn tokenizer_folds_accents_plurals_and_stopwords() {
        assert_eq!(
            tokenize("Les Réunions, the cockpits 42"),
            vec!["reunion", "cockpit"]
        );
        assert_eq!(tokenize("設計図面"), vec!["設計", "計図", "図面"]);
    }
}
