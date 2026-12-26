//! How well a whole query fits the texts of one thing: every word has to stand in one of them.

use super::text::{Field, is_accent, is_punctuation, is_space, units};
use super::token::{self, Leniency, Token, WHOLE_WORD, WORD_START};

/// The query is the whole name.
pub(super) const WHOLE_NAME: f64 = 1.5;
const IN_NAME: f64 = 0.25;
/// Shorter words are too common to say that somebody typed a thing's name.
const TELLING_WORD: usize = 3;

/// A folded query, taken apart once for all that is searched.
#[derive(Debug)]
pub(super) struct Query {
    text: Vec<u16>,
    pub tokens: Vec<Token>,
    /// It has other words, so its fillers need no match.
    pub fillers_optional: bool,
    /// Typed in quotes: the words have to stand together.
    exact: bool,
}

impl Query {
    pub fn new(words: &str, exact: bool) -> Self {
        let tokens: Vec<Token> = words
            .split(' ')
            .filter(|word| !word.is_empty())
            .map(Token::new)
            .collect();
        Self {
            text: units(words),
            fillers_optional: tokens.iter().any(|token| !token.filler),
            tokens,
            exact,
        }
    }

    pub fn is_optional(&self, token: &Token) -> bool {
        self.fillers_optional && token.filler
    }

    /// Whether it is too short to look into what only describes a thing.
    pub fn is_short(&self) -> bool {
        const KEYWORD_QUERY: usize = 4;
        let telling: Vec<usize> = self
            .tokens
            .iter()
            .filter(|token| !token.filler)
            .map(Token::len)
            .collect();
        let length = if telling.is_empty() {
            self.text.len()
        } else {
            telling.iter().sum::<usize>() + telling.len() - 1
        };
        length < KEYWORD_QUERY
    }
}

/// What a text is to the thing it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// The name also matches in the middle of words.
    Name,
    Content,
    /// Where it belongs, such as its project.
    Context,
    /// Words that lead to it without being shown.
    Keyword {
        whole_words: bool,
    },
}

/// A text and how much a match in it counts.
#[derive(Debug)]
pub(super) struct Weighted {
    field: Field,
    weight: f64,
    role: Role,
    /// It is the name, or says the same.
    is_name: bool,
}

/// The texts of one thing, its name first.
#[derive(Debug)]
pub(super) struct Fields {
    list: Vec<Weighted>,
    count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Fit {
    pub quality: f64,
    /// Every telling word is there in full.
    pub whole_words: bool,
    /// Every word starts one of the thing's own words.
    pub strong: bool,
    /// Nothing but what it belongs to matches.
    pub context_only: bool,
    pub in_name: bool,
}

impl Fields {
    pub fn empty() -> Self {
        Self {
            list: Vec::with_capacity(4),
            count: 0,
        }
    }

    pub fn reset(&mut self, name: &str, role: Role) {
        self.count = 0;
        self.add_with_name(name, 1.0, role, name);
    }

    pub fn add(&mut self, name: &str, text: &str, weight: f64, role: Role) {
        self.add_with_name(text, weight, role, name);
    }

    fn add_with_name(&mut self, text: &str, weight: f64, role: Role, name: &str) {
        let is_name = text == name;
        if let Some(slot) = self.list.get_mut(self.count) {
            slot.field.fill(text);
            slot.weight = weight;
            slot.role = role;
            slot.is_name = is_name;
        } else {
            self.list.push(Weighted {
                field: Field::new(text),
                weight,
                role,
                is_name,
            });
        }
        self.count += 1;
    }

    fn entries(&self) -> &[Weighted] {
        &self.list[..self.count]
    }

    pub fn fit(&self, query: &Query, typos: bool) -> Option<Fit> {
        if query.exact {
            return self.fit_phrase(query);
        }
        let mut total = 0.0;
        let mut counted = 0_u32;
        let mut fit = Fit {
            quality: 0.0,
            whole_words: true,
            strong: true,
            context_only: true,
            in_name: false,
        };
        let entries = self.entries();
        for token in &query.tokens {
            let mut best: f64 = 0.0;
            let mut at_word_start = false;
            let mut in_content = false;
            for (at, weighted) in entries.iter().enumerate() {
                if weighted.field.text.is_empty()
                    || (at > 0 && best >= weighted.weight && at_word_start)
                {
                    continue;
                }
                let is_keyword = matches!(weighted.role, Role::Keyword { .. });
                let score = token::score(
                    &weighted.field,
                    token,
                    Leniency {
                        typos: typos && !is_keyword,
                        joined: weighted.is_name,
                        mid_word: weighted.role == Role::Name,
                    },
                );
                let needed = match weighted.role {
                    Role::Keyword { whole_words: true } => WHOLE_WORD,
                    Role::Keyword { whole_words: false } => WORD_START,
                    _ => 0.0,
                };
                if score == 0.0 || score < needed {
                    continue;
                }
                fit.in_name |= weighted.is_name;
                if weighted.role != Role::Context {
                    in_content = true;
                    at_word_start |= score >= WORD_START;
                }
                best = best.max(score * weighted.weight);
            }
            let is_optional = query.is_optional(token);
            if best == 0.0 {
                if is_optional {
                    continue;
                }
                return None;
            }
            fit.strong &= at_word_start;
            fit.context_only &= !in_content || is_optional;
            fit.whole_words &= if token.filler {
                query.fillers_optional
            } else {
                token.len() >= TELLING_WORD && best >= WHOLE_WORD
            };
            total += best;
            counted += 1;
        }
        if counted == 0 {
            return None;
        }
        fit.quality = total / f64::from(counted) + self.name_bonus(query);
        Some(fit)
    }

    fn name_bonus(&self, query: &Query) -> f64 {
        let Some(Weighted { field: name, .. }) = self.entries().first() else {
            return 0.0;
        };
        if name.text.is_empty() {
            0.0
        } else if name.match_at(&query.text, 0) == Some(name.len()) {
            WHOLE_NAME - WHOLE_WORD
        } else if query.tokens.len() > 1 && name.find(&query.text).next().is_some() {
            IN_NAME
        } else {
            0.0
        }
    }

    /// The words side by side in one text, each of them whole.
    fn fit_phrase(&self, query: &Query) -> Option<Fit> {
        let mut best: f64 = 0.0;
        let mut context_only = true;
        let mut in_name = None;
        for (at, weighted) in self.entries().iter().enumerate() {
            let Some(place) = find_phrase(&weighted.field, &query.tokens) else {
                continue;
            };
            best = best.max(weighted.weight);
            context_only &= weighted.role == Role::Context;
            if at == 0 {
                in_name = Some(place == (0, weighted.field.len()));
            }
        }
        if best == 0.0 {
            return None;
        }
        let bonus = match in_name {
            Some(true) => WHOLE_NAME - WHOLE_WORD,
            Some(false) if query.tokens.len() > 1 => IN_NAME,
            _ => 0.0,
        };
        Some(Fit {
            quality: best + bonus,
            whole_words: best >= WHOLE_WORD,
            strong: true,
            context_only,
            in_name: in_name.is_some(),
        })
    }
}

/// The first place where words stand side by side, each of them whole.
pub(super) fn find_phrase(field: &Field, words: &[Token]) -> Option<(usize, usize)> {
    let (first, others) = words.split_first()?;
    let is_free = is_punctuation(*first.text.first()?);
    field.find(&first.text).find_map(|(start, end)| {
        if !field.starts[start] && !is_free {
            return None;
        }
        let end = others.iter().try_fold(end, |end, word| {
            let end = field.skip_accents(end);
            let spaces = field.text[end..]
                .iter()
                .take_while(|unit| is_space_unit(**unit));
            let next = end + spaces.count();
            (next > end)
                .then(|| field.match_at(&word.text, next))
                .flatten()
        })?;
        let end = field.skip_accents(end);
        field.ends_word(end).then_some((start, end))
    })
}

fn is_space_unit(unit: u16) -> bool {
    !is_accent(unit) && char::from_u32(u32::from(unit)).is_some_and(is_space)
}

/// Whether a text by itself holds a query, reusing `scratch`.
pub(super) fn holds_in(scratch: &mut Fields, text: &str, query: &Query, typos: bool) -> bool {
    scratch.reset(text, Role::Content);
    scratch.fit(query, typos).is_some()
}
