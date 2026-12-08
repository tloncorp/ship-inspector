//! Nouns, and `cue` for the jammed results the ship sends back.

use std::collections::HashMap;
use std::sync::Arc;

/// An atom, as little-endian bytes with no trailing zeros.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct Atom(pub Vec<u8>);

impl Atom {
    pub fn from_bytes(mut bytes: Vec<u8>) -> Self {
        while bytes.last() == Some(&0) {
            bytes.pop();
        }
        Atom(bytes)
    }

    pub fn from_u64(v: u64) -> Self {
        Atom::from_bytes(v.to_le_bytes().to_vec())
    }

    pub fn from_str(s: &str) -> Self {
        Atom::from_bytes(s.as_bytes().to_vec())
    }

    pub fn is_zero(&self) -> bool {
        self.0.is_empty()
    }

    pub fn byte_len(&self) -> usize {
        self.0.len()
    }

    pub fn as_u64(&self) -> Option<u64> {
        if self.0.len() > 8 {
            return None;
        }
        let mut buf = [0u8; 8];
        buf[..self.0.len()].copy_from_slice(&self.0);
        Some(u64::from_le_bytes(buf))
    }

    pub fn as_u128(&self) -> Option<u128> {
        if self.0.len() > 16 {
            return None;
        }
        let mut buf = [0u8; 16];
        buf[..self.0.len()].copy_from_slice(&self.0);
        Some(u128::from_le_bytes(buf))
    }

    /// The atom read as a cord.
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.0).into_owned()
    }

    /// Hex digits, most significant first, without a prefix or separators.
    pub fn hex(&self) -> String {
        if self.0.is_empty() {
            return "0".to_string();
        }
        let mut s = String::with_capacity(self.0.len() * 2);
        for b in self.0.iter().rev() {
            s.push_str(&format!("{b:02x}"));
        }
        s.trim_start_matches('0').to_string()
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Noun {
    Atom(Atom),
    Cell(Arc<(Noun, Noun)>),
}

impl Noun {
    pub fn cell(head: Noun, tail: Noun) -> Noun {
        Noun::Cell(Arc::new((head, tail)))
    }

    pub fn atom(&self) -> Option<&Atom> {
        match self {
            Noun::Atom(a) => Some(a),
            Noun::Cell(_) => None,
        }
    }

    pub fn pair(&self) -> Option<(&Noun, &Noun)> {
        match self {
            Noun::Cell(c) => Some((&c.0, &c.1)),
            Noun::Atom(_) => None,
        }
    }

    pub fn tail(&self) -> Option<&Noun> {
        self.pair().map(|p| p.1)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Noun::Atom(a) if a.is_zero())
    }

    pub fn as_u64(&self) -> Option<u64> {
        self.atom().and_then(Atom::as_u64)
    }

    pub fn text(&self) -> Option<String> {
        self.atom().map(Atom::text)
    }

    /// The items of a null-terminated list. Stops at the first atom tail.
    pub fn list(&self) -> Vec<&Noun> {
        let mut out = Vec::new();
        let mut cur = self;
        while let Some((h, t)) = cur.pair() {
            out.push(h);
            cur = t;
        }
        out
    }

    /// The nodes of a `(tree)` (map or set), in no particular order.
    pub fn tree(&self) -> Vec<&Noun> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(node) = stack.pop() {
            let Some((n, lr)) = node.pair() else { continue };
            out.push(n);
            if let Some((l, r)) = lr.pair() {
                stack.push(l);
                stack.push(r);
            }
        }
        out
    }
}

struct Bits<'a> {
    bytes: &'a [u8],
}

impl Bits<'_> {
    fn bit(&self, at: usize) -> Result<bool, String> {
        let byte = self.bytes.get(at >> 3).ok_or("cue: ran past the end")?;
        Ok(byte >> (at & 7) & 1 == 1)
    }

    fn take(&self, at: usize, len: usize) -> Result<Vec<u8>, String> {
        if (at + len).div_ceil(8) > self.bytes.len() {
            return Err("cue: ran past the end".into());
        }
        let mut out = vec![0u8; len.div_ceil(8)];
        let shift = at & 7;
        let first = at >> 3;
        for (i, slot) in out.iter_mut().enumerate() {
            let lo = self.bytes[first + i] >> shift;
            let hi = if shift == 0 {
                0
            } else {
                self.bytes.get(first + i + 1).copied().unwrap_or(0) << (8 - shift)
            };
            *slot = lo | hi;
        }
        if len & 7 != 0 {
            if let Some(last) = out.last_mut() {
                *last &= (1u8 << (len & 7)) - 1;
            }
        }
        Ok(out)
    }

    /// Decode a length-prefixed atom at `at`. Returns the bits consumed and the atom.
    fn rub(&self, at: usize) -> Result<(usize, Atom), String> {
        let mut zeros = 0;
        while !self.bit(at + zeros)? {
            zeros += 1;
            if zeros > 64 {
                return Err("cue: length prefix too long".into());
            }
        }
        if zeros == 0 {
            return Ok((1, Atom::default()));
        }
        let extra = zeros - 1;
        let low = Atom::from_bytes(self.take(at + zeros + 1, extra)?)
            .as_u64()
            .ok_or("cue: length too long")? as usize;
        let len = (1usize << extra) | low;
        let atom = Atom::from_bytes(self.take(at + zeros + 1 + extra, len)?);
        Ok((zeros + 1 + extra + len, atom))
    }
}

/// Decode a jammed noun. Iterative, so long lists do not exhaust the stack.
pub fn cue(bytes: &[u8]) -> Result<Noun, String> {
    enum Frame {
        Head(usize),
        Tail(usize, Noun),
    }
    let bits = Bits { bytes };
    let mut seen: HashMap<usize, Noun> = HashMap::new();
    let mut stack: Vec<Frame> = Vec::new();
    let mut at = 0usize;
    loop {
        let start = at;
        let mut noun = if !bits.bit(at)? {
            let (used, atom) = bits.rub(at + 1)?;
            at += 1 + used;
            let noun = Noun::Atom(atom);
            seen.insert(start, noun.clone());
            noun
        } else if !bits.bit(at + 1)? {
            stack.push(Frame::Head(start));
            at += 2;
            continue;
        } else {
            let (used, reference) = bits.rub(at + 2)?;
            at += 2 + used;
            let key = reference.as_u64().ok_or("cue: bad backreference")? as usize;
            seen.get(&key)
                .cloned()
                .ok_or("cue: dangling backreference")?
        };
        loop {
            match stack.pop() {
                None => return Ok(noun),
                Some(Frame::Head(pos)) => {
                    stack.push(Frame::Tail(pos, noun));
                    break;
                }
                Some(Frame::Tail(pos, head)) => {
                    noun = Noun::cell(head, noun);
                    seen.insert(pos, noun.clone());
                }
            }
        }
    }
}

/// Serialise a noun. No back-references are emitted, which `+cue` accepts;
/// this is only used for the small requests we send.
pub fn jam(noun: &Noun) -> Atom {
    struct Out {
        bytes: Vec<u8>,
        len: usize,
    }
    impl Out {
        fn bit(&mut self, bit: bool) {
            if self.len.is_multiple_of(8) {
                self.bytes.push(0);
            }
            if bit {
                self.bytes[self.len / 8] |= 1 << (self.len % 8);
            }
            self.len += 1;
        }
        fn bits(&mut self, bytes: &[u8], count: usize) {
            for i in 0..count {
                self.bit(bytes.get(i / 8).is_some_and(|b| b >> (i % 8) & 1 == 1));
            }
        }
    }
    fn bit_len(bytes: &[u8]) -> usize {
        match bytes.last() {
            Some(&top) => bytes.len() * 8 - top.leading_zeros() as usize,
            None => 0,
        }
    }
    let mut out = Out {
        bytes: Vec::new(),
        len: 0,
    };
    let mut stack = vec![noun];
    while let Some(noun) = stack.pop() {
        match noun {
            Noun::Atom(atom) => {
                out.bit(false);
                let size = bit_len(&atom.0);
                if size == 0 {
                    out.bit(true);
                    continue;
                }
                let size_bytes = (size as u64).to_le_bytes();
                let size_len = 64 - (size as u64).leading_zeros() as usize;
                for _ in 0..size_len {
                    out.bit(false);
                }
                out.bit(true);
                out.bits(&size_bytes, size_len - 1);
                out.bits(&atom.0, size);
            }
            Noun::Cell(cell) => {
                out.bit(true);
                out.bit(false);
                stack.push(&cell.1);
                stack.push(&cell.0);
            }
        }
    }
    Atom::from_bytes(out.bytes)
}

impl Noun {
    pub fn from_u64(value: u64) -> Noun {
        Noun::Atom(Atom::from_u64(value))
    }

    pub fn cord(text: &str) -> Noun {
        Noun::Atom(Atom::from_str(text))
    }

    /// A null-terminated list.
    pub fn list_of(items: impl IntoIterator<Item = Noun, IntoIter: DoubleEndedIterator>) -> Noun {
        items
            .into_iter()
            .rev()
            .fold(Noun::from_u64(0), |tail, item| Noun::cell(item, tail))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        let s: String = s.chars().filter(|c| c.is_ascii_hexdigit()).collect();
        let s = if s.len() % 2 == 1 { format!("0{s}") } else { s };
        let mut out: Vec<u8> = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect();
        out.reverse();
        out
    }

    #[test]
    fn cue_small() {
        // (jam [1 2 3]) from a live ship
        let noun = cue(&hex("34.4871")).unwrap();
        let (a, rest) = noun.pair().unwrap();
        let (b, c) = rest.pair().unwrap();
        assert_eq!(
            (a.as_u64(), b.as_u64(), c.as_u64()),
            (Some(1), Some(2), Some(3))
        );
    }

    #[test]
    fn cue_zero() {
        // (jam 0) is 2
        assert!(cue(&[2]).unwrap().is_null());
    }

    #[test]
    fn jam_matches_the_ship() {
        // (jam [1 2 3]) = 0x34.4871
        let noun = Noun::cell(
            Noun::from_u64(1),
            Noun::cell(Noun::from_u64(2), Noun::from_u64(3)),
        );
        assert_eq!(jam(&noun).0, hex("34.4871"));
        let big = Noun::list_of([Noun::cord("subscribe"), Noun::from_u64(0), Noun::cord("a")]);
        let back = cue(&jam(&big).0).unwrap();
        assert_eq!(back.list()[0].text().as_deref(), Some("subscribe"));
        assert_eq!(back.list().len(), 3);
    }

    #[test]
    fn cue_backref() {
        // (jam ['abcdefgh' 'abcdefgh' [1 2] 'abcdefgh']) from a live ship
        let noun = cue(&hex("49c8.c593.7433.b332.b231.b130.fe01")).unwrap();
        let (a, rest) = noun.pair().unwrap();
        let (b, rest) = rest.pair().unwrap();
        let (pair, c) = rest.pair().unwrap();
        for cord in [a, b, c] {
            assert_eq!(cord.text().as_deref(), Some("abcdefgh"));
        }
        assert_eq!(pair.pair().and_then(|p| p.0.as_u64()), Some(1));
        assert_eq!(pair.tail().and_then(Noun::as_u64), Some(2));
    }

    #[test]
    fn atom_roundtrip() {
        assert_eq!(Atom::from_u64(0), Atom::default());
        assert_eq!(Atom::from_u64(258).0, vec![2, 1]);
        assert_eq!(Atom::from_str("hi").text(), "hi");
        assert_eq!(Atom::from_u64(0xdead).hex(), "dead");
    }
}
