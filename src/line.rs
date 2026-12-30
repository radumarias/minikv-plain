//! What stands in a line of `load`, `batch` or a client of a node.

use crate::log::{MAX_KEY, MAX_VALUE};
use crate::store::Change;

/// The longest line that can be carried out.
pub const MAX_LINE: usize = "put ".len() + MAX_KEY + 1 + MAX_VALUE + " ttl ".len() + 10;
/// The longest `swap` line of a client of a node.
pub const MAX_SWAP: usize = "swap ".len() + MAX_KEY + 1 + MAX_VALUE + 1 + MAX_VALUE;
const MAX_SECONDS: u64 = 1_000_000_000;

pub fn check_sizes(key: &[u8], value: &[u8]) -> Result<(), String> {
    if key.is_empty() {
        return Err("the key is empty".into());
    }
    if key.len() > MAX_KEY {
        return Err(format!("the key has {} bytes, more than {MAX_KEY}", key.len()));
    }
    if value.len() > MAX_VALUE {
        return Err(format!("the value has {} bytes, more than {MAX_VALUE}", value.len()));
    }
    Ok(())
}

pub fn parse_seconds(seconds: &[u8]) -> Result<u64, String> {
    std::str::from_utf8(seconds)
        .ok()
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .filter(|s| (1..=MAX_SECONDS).contains(s))
        .ok_or_else(|| format!("the seconds are not a whole number from 1 to {MAX_SECONDS}"))
}

pub enum Line<'a> {
    Change(Change<'a>),
    Compact,
}

/// Takes the value and the seconds apart, if the text ends like `V ttl SECONDS`.
fn split_seconds(text: &[u8]) -> Option<(&[u8], &[u8])> {
    let space = text.iter().rposition(|&b| b == b' ')?;
    let seconds = &text[space + 1..];
    let value = text[..space].strip_suffix(b" ttl")?;
    (!seconds.is_empty() && seconds.iter().all(u8::is_ascii_digit)).then_some((value, seconds))
}

/// The key, the old value and the new one of a `swap`. None: it isn't one.
pub fn parse_swap(line: &[u8]) -> Option<Result<[&[u8]; 3], String>> {
    let mut parts = line.strip_prefix(b"swap ")?.splitn(3, |&b| b == b' ');
    let (key, old, new) = (parts.next()?, parts.next()?, parts.next()?);
    Some(check_swap(key, old, new).map(|()| [key, old, new]))
}

pub fn check_swap(key: &[u8], old: &[u8], new: &[u8]) -> Result<(), String> {
    check_sizes(key, old).map_err(|why| why.replace("the value", "the old value"))?;
    check_sizes(key, new)
}

pub fn parse(line: &[u8]) -> Result<Line<'_>, String> {
    if line.len() > MAX_LINE {
        return Err("it is too long".into());
    }
    if line == b"compact" {
        return Ok(Line::Compact);
    }
    if let Some(rest) = line.strip_prefix(b"put ") {
        if let Some(space) = rest.iter().position(|&b| b == b' ') {
            let (key, rest) = (&rest[..space], &rest[space + 1..]);
            let (value, seconds) = match split_seconds(rest) {
                Some((value, seconds)) => (value, Some(parse_seconds(seconds)?)),
                None => (rest, None),
            };
            check_sizes(key, value)?;
            return Ok(Line::Change(Change { key, value: Some(value), seconds }));
        }
    } else if let Some(key) = line.strip_prefix(b"del ") {
        if !key.contains(&b' ') {
            check_sizes(key, b"")?;
            return Ok(Line::Change(Change { key, value: None, seconds: None }));
        }
    }
    Err("this is not `put K V`, `put K V ttl SECONDS`, `del K` or `compact`".into())
}
