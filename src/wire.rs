//! How requests, responses and changes look as bytes, on the way to another node and on the disk.
//!
//! A frame is the length of what follows (4 bytes), its checksum (8), and then a request or a
//! response. An empty one only says that somebody is there. All numbers have their lowest byte first.

use std::io::{self, ErrorKind, Read};

use crate::crc::crc64;
use crate::log::{MAX_DATA, MAX_KEY, MAX_VALUE};
use crate::raft::{Entry, Last, Request, Response, Swap};

/// Longer than any frame that a node sends.
const MAX_FRAME: usize = 8 << 20;

// ---------------------------------------------------------------- changes

const PUT: u8 = 1;
const DEL: u8 = 2;

pub fn change_len(key: &[u8], value: &[u8]) -> usize {
    3 + key.len() + value.len()
}

/// A change as it stands in an entry.
pub fn encode_change(key: &[u8], value: Option<&[u8]>) -> Vec<u8> {
    let mut b = Vec::with_capacity(change_len(key, value.unwrap_or_default()));
    b.push(if value.is_some() { PUT } else { DEL });
    b.extend((key.len() as u16).to_le_bytes());
    b.extend(key);
    b.extend(value.unwrap_or_default());
    b
}

/// The key, and the value unless it is taken away.
pub fn decode_change(data: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    let mut b = Bytes(data);
    let (what, len) = (b.u8()?, u16::from_le_bytes(b.array()?) as usize);
    let key = b.take(len)?;
    let good = (1..=MAX_KEY).contains(&len) && b.0.len() <= MAX_VALUE;
    match what {
        PUT if good => Some((key, Some(b.0))),
        DEL if good && b.0.is_empty() => Some((key, None)),
        _ => None,
    }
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

    fn change(&mut self) -> Option<Vec<u8>> {
        let len = u32::from_le_bytes(self.array()?) as usize;
        let data = self.take(len)?;
        (len <= MAX_DATA && decode_change(data).is_some()).then(|| data.to_vec())
    }

    fn swap(&mut self) -> Option<Swap> {
        let len = u32::from_le_bytes(self.array()?) as usize;
        let old = self.take(len)?.to_vec();
        let data = self.change()?;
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
                let data = if empty { b.take(4).map(|_| Vec::new())? } else { b.change()? };
                entries.push(Entry { term, n, data });
            }
            Request::Append { term, round, prev, commit, ticket, known, entries }
        }
        3 => {
            let (id, term, ticket) = (b.u64()?, b.u64()?, b.u64()?);
            let mut data = Vec::new();
            while !b.0.is_empty() {
                data.push(b.change()?);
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
        let put = encode_change(b"k", Some(b"v v"));
        let del = encode_change(b"kk", None);
        assert_eq!(decode_change(&put), Some((&b"k"[..], Some(&b"v v"[..]))));
        assert_eq!(decode_change(&del), Some((&b"kk"[..], None)));
        let swap = |old: &[u8], data: &Vec<u8>| Swap { old: old.to_vec(), data: data.clone() };
        let entry = |n, data: &[u8]| Entry { term: 7, n, data: data.to_vec() };
        let entries = vec![entry(1, &put), entry(1, b""), entry(2, &del)];
        let append = |entries| Request::Append {
            term: 1, round: 2, prev: (3, 4), commit: 5, ticket: 6, known: 7, entries,
        };
        for request in [
            Request::Hello,
            Request::Vote { term: 1, trial: true, last: (2, 3), known: 4 },
            append(vec![]),
            append(entries),
            Request::Swap { id: 1, term: 2, ticket: 3, swaps: vec![swap(b"", &put), swap(b"o", &put)] },
            Request::Write { id: 1, term: 2, ticket: 3, data: vec![put, del] },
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
        assert_eq!(decode_change(b""), None);
        assert_eq!(decode_change(&[PUT, 0, 0]), None);
        assert_eq!(decode_change(&[DEL, 1, 0, b'a', b'b']), None);
        assert_eq!(decode_change(&[9, 1, 0, b'a']), None);
    }
}
