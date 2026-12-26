//! What a search shows of a hit: which letters of a path it matched, and the part of a long line
//! around the first match. Places count in UTF-16 units, as TSX does.

/// The most of a line that is shown.
const LINE: usize = 300;
/// How far into the line the first match may stand before the start is cut.
const LEAD: usize = 60;
/// What is kept in front of it then.
const BEFORE: usize = 30;

/// The letters of `query` in `path`: together in the name, else together anywhere, else one
/// after another.
#[must_use]
pub fn letters(path: &str, query: &str) -> Vec<u32> {
    if path.is_ascii() && query.is_ascii() {
        return letters_ascii(path.as_bytes(), query.as_bytes());
    }
    let lower = |letter: char| letter.to_lowercase().next().unwrap_or(letter);
    let wanted: Vec<char> = query
        .chars()
        .filter(|letter| *letter != ' ')
        .map(lower)
        .collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut place = 0;
    let text: Vec<(u32, char)> = path
        .chars()
        .map(|letter| {
            let at = place;
            place += u32::try_from(letter.len_utf16()).unwrap_or(1);
            (at, lower(letter))
        })
        .collect();
    let together = |part: &[(u32, char)]| {
        let found = part
            .windows(wanted.len())
            .find(|window| window.iter().map(|(_, letter)| letter).eq(&wanted))?;
        Some(found.iter().map(|(at, _)| *at).collect())
    };
    if let Some(whole) = text
        .rsplit_once(|(_, letter)| *letter == '/')
        .and_then(|(_, name)| together(name))
        .or_else(|| together(&text))
    {
        return whole;
    }
    let mut hits = Vec::new();
    let mut left = text.iter();
    for letter in &wanted {
        match left.find(|(_, found)| found == letter) {
            Some((at, _)) => hits.push(*at),
            // The server found it another way.
            None => return Vec::new(),
        }
    }
    hits
}

fn letters_ascii(path: &[u8], query: &[u8]) -> Vec<u32> {
    let mut stack = [0u8; 64];
    let mut heap = Vec::new();
    let wanted: &[u8] = if query.len() <= stack.len() {
        let mut len = 0;
        for &byte in query {
            if byte != b' ' {
                stack[len] = byte.to_ascii_lowercase();
                len += 1;
            }
        }
        &stack[..len]
    } else {
        heap.extend(
            query
                .iter()
                .copied()
                .filter(|&byte| byte != b' ')
                .map(|byte| byte.to_ascii_lowercase()),
        );
        &heap
    };
    if wanted.is_empty() {
        return Vec::new();
    }
    let together = |offset: usize, part: &[u8]| -> Option<Vec<u32>> {
        let found = part.windows(wanted.len()).position(|window| {
            window
                .iter()
                .zip(wanted)
                .all(|(a, b)| a.to_ascii_lowercase() == *b)
        })?;
        let from = u32::try_from(offset + found).unwrap_or(u32::MAX);
        Some((0..wanted.len()).map(|i| from + i as u32).collect())
    };
    let name_hit = path
        .iter()
        .rposition(|&byte| byte == b'/')
        .and_then(|slash| together(slash + 1, &path[slash + 1..]));
    if let Some(whole) = name_hit.or_else(|| together(0, path)) {
        return whole;
    }
    let mut hits = Vec::with_capacity(wanted.len());
    let mut from = 0;
    for &letter in wanted {
        match path[from..]
            .iter()
            .position(|byte| byte.to_ascii_lowercase() == letter)
        {
            Some(at) => {
                let place = from + at;
                hits.push(u32::try_from(place).unwrap_or(u32::MAX));
                from = place + 1;
            }
            None => return Vec::new(),
        }
    }
    hits
}

/// The part of a line that is shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Excerpt {
    pub text: String,
    /// The matches in `text`.
    pub ranges: Vec<(u32, u32)>,
}

/// Cuts a line around its first match and drops the space in front of it.
#[must_use]
pub fn excerpt(line: &str, matches: &[(u64, u64)]) -> Excerpt {
    if line.is_ascii() {
        return excerpt_ascii(line, matches);
    }
    let units: Vec<u16> = line.encode_utf16().collect();
    let place = |at: u64| usize::try_from(at).unwrap_or(usize::MAX).min(units.len());
    let first = matches.first().map_or(0, |(start, _)| place(*start));
    let space = units
        .iter()
        .take_while(|unit| matches!(**unit, 9 | 32))
        .count();
    let mut start = space.min(first);
    let lead = first - start > LEAD;
    if lead {
        start = first - BEFORE;
    }
    // Not through the middle of a character of two units.
    let inside = |at: usize| {
        units
            .get(at)
            .is_some_and(|unit| (0xdc00..0xe000).contains(unit))
    };
    if inside(start) {
        start -= 1;
    }
    let mut end = units.len().min(start + LINE);
    if inside(end) {
        end -= 1;
    }
    let mut text = String::from_utf16_lossy(&units[start..end]);
    if lead {
        text.insert(0, '…');
    }
    if end < units.len() {
        text.push('…');
    }
    let shown = |at: u64| {
        let at = place(at).clamp(start, end) - start + usize::from(lead);
        u32::try_from(at).unwrap_or(u32::MAX)
    };
    let ranges = matches.iter().map(|(from, to)| (shown(*from), shown(*to)));
    Excerpt {
        ranges: ranges.filter(|(from, to)| to > from).collect(),
        text,
    }
}

fn excerpt_ascii(line: &str, matches: &[(u64, u64)]) -> Excerpt {
    let bytes = line.as_bytes();
    let place = |at: u64| usize::try_from(at).unwrap_or(usize::MAX).min(bytes.len());
    let first = matches.first().map_or(0, |(start, _)| place(*start));
    let space = bytes
        .iter()
        .take_while(|byte| matches!(**byte, b'\t' | b' '))
        .count();
    let mut start = space.min(first);
    let lead = first - start > LEAD;
    if lead {
        start = first - BEFORE;
    }
    let end = bytes.len().min(start + LINE);
    let trail = end < bytes.len();
    let mut text = String::with_capacity(
        (end - start) + usize::from(lead) * '…'.len_utf8() + usize::from(trail) * '…'.len_utf8(),
    );
    if lead {
        text.push('…');
    }
    text.push_str(&line[start..end]);
    if trail {
        text.push('…');
    }
    let shown = |at: u64| {
        let at = place(at).clamp(start, end) - start + usize::from(lead);
        u32::try_from(at).unwrap_or(u32::MAX)
    };
    let ranges = matches
        .iter()
        .map(|(from, to)| (shown(*from), shown(*to)))
        .filter(|(from, to)| to > from)
        .collect();
    Excerpt { text, ranges }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_prefer_the_name() {
        assert_eq!(letters("app/src/app.ts", "APP"), [8, 9, 10]);
        assert_eq!(letters("app/src/b.ts", "app"), [0, 1, 2]);
        assert_eq!(letters("src/queue/worker.ts", "qw"), [4, 10]);
        assert_eq!(letters("😀/ab", "a b"), [3, 4]);
        assert_eq!(letters("abc", "x"), Vec::<u32>::new());
    }

    #[test]
    fn a_long_line_shows_its_first_match() {
        let short = excerpt("    let a = 1;", &[(8, 9)]);
        assert_eq!(
            (short.text.as_str(), short.ranges),
            ("let a = 1;", vec![(4, 5)])
        );
        let line = format!("{}hit{}", "x".repeat(500), "y".repeat(500));
        let cut = excerpt(&line, &[(500, 503), (900, 903)]);
        assert_eq!(cut.ranges, [(31, 34)]);
        assert!(cut.text.starts_with("…xxx") && cut.text.ends_with("yyy…"));
        assert_eq!(&cut.text[cut.text.find("hit").unwrap()..][..3], "hit");
    }
}
