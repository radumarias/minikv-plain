//! How requests, responses and changes look as bytes, on the way to another node and on the disk.
//!
//! A frame is the length of what follows (4 bytes), its checksum (8), and then a request or a
//! response. An empty one only says that somebody is there. All numbers have their lowest byte first.

use std::io::{self, ErrorKind, Read};

use crate::crc::crc64;
use crate::log::{Moment, MAX_DATA, MAX_KEY, MAX_VALUE};
use crate::raft::{Entry, Last, Request, Response, Swap};
use crate::store::Change;

/// Longer than any frame that a node sends.
const MAX_FRAME: usize = 8 << 20;

// ---------------------------------------------------------------- changes

const PUT: u8 = 1;
const DEL: u8 = 2;
/// A `put` with a time. Behind the key stand the time of the group when it was carried out, which
/// only the leader can say, and for how many seconds the key stays.
const PUT_FOR: u8 = 3;
/// No change to a key. It only says how late it is.
const TIME: u8 = 4;

/// What stands in an entry that isn't empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Data<'a> {
    Put { key: &'a [u8], value: &'a [u8], ends: Option<Moment> },
    Del { key: &'a [u8] },
    Time,
}

/// The length of a `put`.
pub fn put_len(key: &[u8], value: &[u8], ends: bool) -> usize {
    3 + key.len() + if ends { 16 } else { 0 } + value.len()
}

/// A change as it stands in an entry. One with a time has to be stamped before it gets there.
pub fn encode_change(Change { key, value, seconds }: &Change) -> Vec<u8> {
    let mut b = Vec::with_capacity(put_len(key, value.unwrap_or_default(), seconds.is_some()));
    b.push(match (value, seconds) {
        (None, _) => DEL,
        (_, None) => PUT,
        (_, Some(_)) => PUT_FOR,
    });
    b.extend((key.len() as u16).to_le_bytes());
    b.extend(*key);
    if let Some(seconds) = seconds {
        put_numbers(&mut b, &[0, *seconds]);
    }
    b.extend(value.unwrap_or_default());
    b
}

pub fn encode_time(time: Moment) -> Vec<u8> {
    let mut b = vec![TIME];
    put_numbers(&mut b, &[time.0]);
    b
}

/// Says when a change is carried out, if that matters for it.
pub fn stamp(data: &mut [u8], time: Moment) {
    if let [PUT_FOR, a, b, rest @ ..] = data {
        let key = u16::from_le_bytes([*a, *b]) as usize;
        rest[key..key + 8].copy_from_slice(&time.0.to_le_bytes());
    }
}

/// What stands there, and how late it was in the group, if it says so.
pub fn decode_data(data: &[u8]) -> Option<(Data<'_>, Option<Moment>)> {
    let mut b = Bytes(data);
    let what = b.u8()?;
    if what == TIME {
        let time = b.u64()?;
        return b.0.is_empty().then_some((Data::Time, Some(Moment(time))));
    }
    let len = u16::from_le_bytes(b.array()?) as usize;
    let key = b.take(len)?;
    let (mut time, mut ends) = (None, None);
    if what == PUT_FOR {
        let (now, seconds) = (Moment(b.u64()?), b.u64()?);
        (time, ends) = (Some(now), Some(now.plus_seconds(seconds)));
    }
    let good = (1..=MAX_KEY).contains(&len) && b.0.len() <= MAX_VALUE;
    match what {
        PUT | PUT_FOR if good => Some((Data::Put { key, value: b.0, ends }, time)),
        DEL if good && b.0.is_empty() => Some((Data::Del { key }, None)),
        _ => None,
    }
}

/// Whether an entry has a number of its own.
pub fn is_write(data: &[u8]) -> bool {
    !matches!(data, [] | [TIME, ..])
}

// ---------------------------------------------------------------- bytes

/// Takes bytes apart from the front. None: there aren't enough.
pub struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (front, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(front)
    }

    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    pub fn u8(&mut self) -> Option<u8> {
        self.array().map(|[b]| b)
    }

    pub fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }

    pub fn bool(&mut self) -> Option<bool> {
        self.u8().map(|b| b != 0)
    }

    pub fn last(&mut self) -> Option<Last> {
        Some((self.u64()?, self.u64()?))
    }

    fn data(&mut self) -> Option<Vec<u8>> {
        let len = u32::from_le_bytes(self.array()?) as usize;
        let data = self.take(len)?;
        (len <= MAX_DATA && decode_data(data).is_some()).then(|| data.to_vec())
    }

    fn swap(&mut self) -> Option<Swap> {
        let len = u32::from_le_bytes(self.array()?) as usize;
        let old = self.take(len)?.to_vec();
        let data = self.data()?;
        (len <= MAX_VALUE && data[0] == PUT).then_some(Swap { old, data })
    }

    fn option(&mut self) -> Option<Option<u64>> {
        let there = self.bool()?;
        let number = self.u64()?;
        Some(there.then_some(number))
    }
}

pub fn put_numbers(b: &mut Vec<u8>, numbers: &[u64]) {
    numbers.iter().for_each(|n| b.extend(n.to_le_bytes()));
}

fn put_data(b: &mut Vec<u8>, data: &[u8]) {
    b.extend((data.len() as u32).to_le_bytes());
    b.extend(data);
}

fn put_option(b: &mut Vec<u8>, number: Option<u64>) {
    b.push(number.is_some() as u8);
    put_numbers(b, &[number.unwrap_or(0)]);
}

// ---------------------------------------------------------------- frames

const FRONT: usize = 12;

pub fn frame(fill: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut b = vec![0; FRONT];
    fill(&mut b);
    let (len, crc) = ((b.len() - FRONT) as u32, crc64(&b[FRONT..]));
    b[..4].copy_from_slice(&len.to_le_bytes());
    b[4..FRONT].copy_from_slice(&crc.to_le_bytes());
    b
}

pub fn read_frame(input: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut front = [0; FRONT];
    input.read_exact(&mut front)?;
    let mut front = Bytes(&front);
    let len = front.array().map_or(0, u32::from_le_bytes) as usize;
    let crc = front.u64();
    if len > MAX_FRAME {
        return Err(ErrorKind::InvalidData.into());
    }
    let mut b = Vec::new();
    input.take(len as u64).read_to_end(&mut b)?;
    if b.len() < len {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    if crc != Some(crc64(&b)) {
        return Err(ErrorKind::InvalidData.into());
    }
    Ok(b)
}

pub fn encode_request(request: &Request) -> Vec<u8> {
    frame(|b| match request {
        Request::Hello => b.push(0),
        Request::Vote { term, trial, last, known } => {
            b.extend([1, *trial as u8, *known]);
            put_numbers(b, &[*term, last.0, last.1]);
        }
        Request::Append { term, round, prev, commit, ticket, known, entries } => {
            b.extend([2, *known]);
            put_numbers(b, &[*term, *round, prev.0, prev.1, *commit, *ticket]);
            for entry in entries {
                put_numbers(b, &[entry.term, entry.n]);
                put_data(b, &entry.data);
            }
        }
        Request::Write { id, term, ticket, data } => {
            b.push(3);
            put_numbers(b, &[*id, *term, *ticket]);
            data.iter().for_each(|data| put_data(b, data));
        }
        Request::Read { id, term } => {
            b.push(4);
            put_numbers(b, &[*id, *term]);
        }
        Request::Swap { id, term, ticket, swaps } => {
            b.push(5);
            put_numbers(b, &[*id, *term, *ticket]);
            for swap in swaps {
                put_data(b, &swap.old);
                put_data(b, &swap.data);
            }
        }
    })
}

pub fn decode_request(b: &[u8]) -> Option<Request> {
    let mut b = Bytes(b);
    let request = match b.u8()? {
        0 => Request::Hello,
        1 => {
            let (trial, known) = (b.bool()?, b.u8()?);
            Request::Vote { trial, known, term: b.u64()?, last: b.last()? }
        }
        2 => {
            let known = b.u8()?;
            let (term, round, prev) = (b.u64()?, b.u64()?, b.last()?);
            let (commit, ticket) = (b.u64()?, b.u64()?);
            let mut entries = Vec::new();
            while !b.0.is_empty() {
                let (term, n) = (b.u64()?, b.u64()?);
                let empty = b.0.starts_with(&[0; 4]);
                let data = if empty { b.take(4).map(|_| Vec::new())? } else { b.data()? };
                entries.push(Entry { term, n, data });
            }
            Request::Append { term, round, prev, commit, ticket, known, entries }
        }
        3 => {
            let (id, term, ticket) = (b.u64()?, b.u64()?, b.u64()?);
            let mut data = Vec::new();
            while !b.0.is_empty() {
                data.push(b.data().filter(|data| is_write(data))?);
            }
            Request::Write { id, term, ticket, data }
        }
        4 => Request::Read { id: b.u64()?, term: b.u64()? },
        5 => {
            let (id, term, ticket) = (b.u64()?, b.u64()?, b.u64()?);
            let mut swaps = Vec::new();
            while !b.0.is_empty() {
                swaps.push(b.swap()?);
            }
            Request::Swap { id, term, ticket, swaps }
        }
        _ => return None,
    };
    b.0.is_empty().then_some(request)
}

pub fn encode_response(response: &Response) -> Vec<u8> {
    frame(|b| match response {
        Response::Hello { born, known, term, last } => {
            b.extend([0, *born as u8, *known]);
            put_numbers(b, &[*term, last.0, last.1]);
        }
        Response::NotReady => b.push(1),
        Response::Vote { asked, trial, term, granted } => {
            b.extend([2, *trial as u8, *granted as u8]);
            put_numbers(b, &[*asked, *term]);
        }
        Response::Append { asked, term, round, fits, more, upto, known } => {
            b.extend([3, *fits as u8, *more as u8, *known]);
            put_numbers(b, &[*asked, *term, *round, *upto]);
        }
        Response::Write { id, first } => {
            b.push(4);
            put_numbers(b, &[*id]);
            put_option(b, *first);
        }
        Response::Read { id, index } => {
            b.push(5);
            put_numbers(b, &[*id]);
            put_option(b, *index);
        }
        Response::Swap { id, swapped } => {
            b.extend([6, swapped.is_some() as u8]);
            put_numbers(b, &[*id]);
            swapped.iter().flatten().for_each(|&n| put_option(b, n));
        }
    })
}

pub fn decode_response(b: &[u8]) -> Option<Response> {
    let mut b = Bytes(b);
    let response = match b.u8()? {
        0 => Response::Hello { born: b.bool()?, known: b.u8()?, term: b.u64()?, last: b.last()? },
        1 => Response::NotReady,
        2 => {
            let (trial, granted) = (b.bool()?, b.bool()?);
            Response::Vote { trial, granted, asked: b.u64()?, term: b.u64()? }
        }
        3 => {
            let (fits, more, known) = (b.bool()?, b.bool()?, b.u8()?);
            let (asked, term, round, upto) = (b.u64()?, b.u64()?, b.u64()?, b.u64()?);
            Response::Append { asked, term, round, fits, more, upto, known }
        }
        4 => Response::Write { id: b.u64()?, first: b.option()? },
        5 => Response::Read { id: b.u64()?, index: b.option()? },
        6 => {
            let (there, id) = (b.bool()?, b.u64()?);
            let mut swapped = Vec::new();
            while !b.0.is_empty() {
                swapped.push(b.option()?);
            }
            // There is an answer to each of them, and never to none.
            if there == swapped.is_empty() {
                return None;
            }
            Response::Swap { id, swapped: there.then_some(swapped) }
        }
        _ => return None,
    };
    b.0.is_empty().then_some(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_comes_back_as_it_was() {
        let change = |key, value, seconds| encode_change(&Change { key, value, seconds });
        let put = change(b"k", Some(b"v v"), None);
        let del = change(b"kk", None, None);
        let mut put_for = change(b"kk", Some(b"v"), Some(3));
        stamp(&mut put_for, Moment(5));
        let time = encode_time(Moment(7));
        let is_put = |key, value, ends| Data::Put { key, value, ends };
        assert_eq!(decode_data(&put), Some((is_put(b"k", b"v v", None), None)));
        assert_eq!(decode_data(&del), Some((Data::Del { key: b"kk" }, None)));
        let ends = Some(Moment(3_000_005));
        assert_eq!(decode_data(&put_for), Some((is_put(b"kk", b"v", ends), Some(Moment(5)))));
        assert_eq!(decode_data(&time), Some((Data::Time, Some(Moment(7)))));
        assert_eq!(put.len(), put_len(b"k", b"v v", false));
        assert_eq!(put_for.len(), put_len(b"kk", b"v", true));
        for (data, writes) in [(&put, true), (&put_for, true), (&del, true), (&time, false)] {
            assert_eq!(is_write(data), writes);
        }
        let swap = |old: &[u8], data: &Vec<u8>| Swap { old: old.to_vec(), data: data.clone() };
        let entry = |n, data: &[u8]| Entry { term: 7, n, data: data.to_vec() };
        let entries = vec![entry(1, &put), entry(1, b""), entry(2, &del), entry(3, &put_for), entry(3, &time)];
        let append = |entries| Request::Append {
            term: 1, round: 2, prev: (3, 4), commit: 5, ticket: 6, known: 7, entries,
        };
        for request in [
            Request::Hello,
            Request::Vote { term: 1, trial: true, last: (2, 3), known: 4 },
            append(vec![]),
            append(entries),
            Request::Swap { id: 1, term: 2, ticket: 3, swaps: vec![swap(b"", &put), swap(b"o", &put)] },
            Request::Write { id: 1, term: 2, ticket: 3, data: vec![put, del, put_for] },
            Request::Read { id: 1, term: 2 },
        ] {
            let b = read_frame(&mut &encode_request(&request)[..]).unwrap();
            assert_eq!(decode_request(&b), Some(request));
            for len in 0..b.len() {
                // Cut off anywhere, it is something else or nothing, but no panic.
                let _ = decode_request(&b[..len]);
            }
        }
        for response in [
            Response::Hello { born: true, known: 5, term: 1, last: (2, 3) },
            Response::NotReady,
            Response::Vote { asked: 1, trial: false, term: 2, granted: true },
            Response::Append { asked: 1, term: 2, round: 3, fits: true, more: false, upto: 4, known: 5 },
            Response::Write { id: 1, first: Some(2) },
            Response::Read { id: 1, index: None },
            Response::Swap { id: 1, swapped: None },
        ] {
            let b = read_frame(&mut &encode_response(&response)[..]).unwrap();
            assert_eq!(decode_response(&b), Some(response));
            for len in 0..b.len() {
                assert_eq!(decode_response(&b[..len]), None);
            }
        }
        let swapped = Response::Swap { id: 1, swapped: Some(vec![Some(2), None, Some(3)]) };
        let b = read_frame(&mut &encode_response(&swapped)[..]).unwrap();
        assert_eq!(decode_response(&b), Some(swapped));
    }

    #[test]
    fn a_wrong_frame_is_refused() {
        let good = encode_request(&Request::Read { id: 1, term: 2 });
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0x40;
            assert!(read_frame(&mut &bad[..]).is_err(), "byte {at}");
        }
        for bad in [
            &b""[..], &[PUT, 0, 0], &[DEL, 1, 0, b'a', b'b'], &[9, 1, 0, b'a'], &[TIME, 1],
            &[PUT_FOR, 1, 0, b'a', 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
        ] {
            assert_eq!(decode_data(bad), None);
        }
    }
}
