//! Render atoms the way Hoon prints them, by aura.
//!
//! The ship never formats values for us: it sends raw atoms and this module
//! does what `+scow` would have done.

use crate::noun::Atom;

const PREFIXES: &str = "dozmarbinwansamlitsighidfidlissogdirwacsabwissibrigsoldopmodfoglidhopdardorlorhodfolrintogsilmirholpaslacrovlivdalsatlibtabhanticpidtorbolfosdotlosdilforpilramtirwintadbicdifrocwidbisdasmidloprilnardapmolsanlocnovsitnidtipsicropwitnatpanminritpodmottamtolsavposnapnopsomfinfonbanmorworsipronnorbotwicsocwatdolmagpicdavbidbaltimtasmalligsivtagpadsaldivdactansidfabtarmonranniswolmispallasdismaprabtobrollatlonnodnavfignomnibpagsopralbilhaddocridmocpacravripfaltodtiltinhapmicfanpattaclabmogsimsonpinlomrictapfirhasbosbatpochactidhavsaplindibhosdabbitbarracparloddosbortochilmactomdigfilfasmithobharmighinradmashalraglagfadtopmophabnilnosmilfopfamdatnoldinhatnacrisfotribhocnimlarfitwalrapsarnalmoslandondanladdovrivbacpollaptalpitnambonrostonfodponsovnocsorlavmatmipfip";
const SUFFIXES: &str = "zodnecbudwessevpersutletfulpensytdurwepserwylsunrypsyxdyrnuphebpeglupdepdysputlughecryttyvsydnexlunmeplutseppesdelsulpedtemledtulmetwenbynhexfebpyldulhetmevruttylwydtepbesdexsefwycburderneppurrysrebdennutsubpetrulsynregtydsupsemwynrecmegnetsecmulnymtevwebsummutnyxrextebfushepbenmuswyxsymselrucdecwexsyrwetdylmynmesdetbetbeltuxtugmyrpelsyptermebsetdutdegtexsurfeltudnuxruxrenwytnubmedlytdusnebrumtynseglyxpunresredfunrevrefmectedrusbexlebduxrynnumpyxrygryxfeptyrtustyclegnemfermertenlusnussyltecmexpubrymtucfyllepdebbermughuttunbylsudpemdevlurdefbusbeprunmelpexdytbyttyplevmylwedducfurfexnulluclennerlexrupnedlecrydlydfenwelnydhusrelrudneshesfetdesretdunlernyrsebhulrylludremlysfynwerrycsugnysnyllyndyndemluxfedsedbecmunlyrtesmudnytbyrsenwegfyrmurtelreptegpecnelnevfes";

/// Seconds between the start of `@da` time and the Unix epoch.
const UNIX_EPOCH_SECS: i128 = 0x8000_000c_ce9e_0d80;

/// An aura without its size suffix: `tD` is `t`, `uvI` is `uv`.
pub fn root(aura: &str) -> &str {
    let end = aura
        .find(|c: char| !c.is_ascii_lowercase())
        .unwrap_or(aura.len());
    &aura[..end]
}

/// Whether atoms of this aura are text.
pub fn is_text(aura: &str) -> bool {
    matches!(root(aura), "t" | "ta" | "tas")
}

/// One-line rendering of an atom, as Hoon would print it.
pub fn fmt(aura: &str, atom: &Atom) -> String {
    match root(aura) {
        "" | "u" | "ud" => ud(atom),
        "ux" | "x" => grouped("0x", &atom.hex(), 4),
        "uv" => grouped(
            "0v",
            &radix_pow2(atom, 5, b"0123456789abcdefghijklmnopqrstuv"),
            5,
        ),
        "uw" => grouped(
            "0w",
            &radix_pow2(
                atom,
                6,
                b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-~",
            ),
            5,
        ),
        "ub" => grouped("0b", &radix_pow2(atom, 1, b"01"), 4),
        "p" => patp(atom),
        "q" => patq(atom),
        "da" => da(atom).unwrap_or_else(|| grouped("0x", &atom.hex(), 4)),
        "dr" => dr(atom).unwrap_or_else(|| grouped("0x", &atom.hex(), 4)),
        "t" => format!("'{}'", one_line(&atom.text())),
        "ta" => format!("~.{}", one_line(&atom.text())),
        "tas" => {
            if atom.is_zero() {
                "%$".to_string()
            } else {
                format!("%{}", one_line(&atom.text()))
            }
        }
        "f" => match atom.as_u64() {
            Some(0) => "%.y".to_string(),
            Some(1) => "%.n".to_string(),
            _ => ud(atom),
        },
        "n" => {
            if atom.is_zero() {
                "~".to_string()
            } else {
                ud(atom)
            }
        }
        "if" => match atom.as_u64() {
            Some(v) if v <= u32::MAX as u64 => {
                format!(
                    ".{}.{}.{}.{}",
                    v >> 24 & 255,
                    v >> 16 & 255,
                    v >> 8 & 255,
                    v & 255
                )
            }
            _ => grouped("0x", &atom.hex(), 4),
        },
        "is" => match atom.as_u128() {
            Some(v) => {
                let groups: Vec<String> = (0..8)
                    .rev()
                    .map(|i| format!("{:x}", v >> (16 * i) & 0xffff))
                    .collect();
                format!(".{}", groups.join("."))
            }
            None => grouped("0x", &atom.hex(), 4),
        },
        "c" => match atom.as_u64().and_then(|v| char::from_u32(v as u32)) {
            Some(c) => format!("~-{c}"),
            None => grouped("0x", &atom.hex(), 4),
        },
        "rs" => match atom.as_u64() {
            Some(v) if v <= u32::MAX as u64 => format!(".{}", f32::from_bits(v as u32)),
            _ => grouped("0x", &atom.hex(), 4),
        },
        "rd" => match atom.as_u64() {
            Some(v) => format!(".~{}", f64::from_bits(v)),
            None => grouped("0x", &atom.hex(), 4),
        },
        "sd" | "s" => {
            let negative = atom.0.first().is_some_and(|b| b & 1 == 1);
            let magnitude = shift_right_one(atom, negative);
            format!("{}{}", if negative { "-" } else { "--" }, ud(&magnitude))
        }
        _ => grouped("0x", &atom.hex(), 4),
    }
}

/// A guess at how to show an atom whose type is unknown (`*` or `@`).
pub fn fmt_untyped(atom: &Atom) -> String {
    if atom.byte_len() >= 2 && looks_like_text(&atom.0) {
        return format!("'{}'", one_line(&atom.text()));
    }
    if atom.byte_len() <= 8 {
        ud(atom)
    } else {
        grouped("0x", &atom.hex(), 4)
    }
}

pub fn looks_like_text(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && std::str::from_utf8(bytes).is_ok_and(|s| {
            s.chars().all(|c| c == '\n' || c == '\t' || !c.is_control())
                && s.chars().any(|c| c.is_alphanumeric())
        })
}

/// Collapse control characters so the text fits on one line.
pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\n' => '⏎',
            '\t' => ' ',
            c if c.is_control() => '·',
            c => c,
        })
        .collect()
}

/// `@ud`: decimal, with a dot every three digits.
pub fn ud(atom: &Atom) -> String {
    grouped("", &decimal(atom), 3)
}

/// A `u64` as a Hoon `@ud` literal.
pub fn ud_u64(v: u64) -> String {
    grouped("", &v.to_string(), 3)
}

fn grouped(prefix: &str, digits: &str, every: usize) -> String {
    let mut out = String::with_capacity(prefix.len() + digits.len() + digits.len() / every);
    out.push_str(prefix);
    let lead = digits.len() % every;
    for (i, c) in digits.chars().enumerate() {
        if i != 0 && (i + every - lead).is_multiple_of(every) {
            out.push('.');
        }
        out.push(c);
    }
    out
}

fn decimal(atom: &Atom) -> String {
    if let Some(v) = atom.as_u128() {
        return v.to_string();
    }
    // Long division of the little-endian bytes by 10^9, most significant limb first.
    let mut limbs: Vec<u32> = atom
        .0
        .chunks(4)
        .map(|c| {
            let mut b = [0u8; 4];
            b[..c.len()].copy_from_slice(c);
            u32::from_le_bytes(b)
        })
        .collect();
    let mut parts: Vec<u32> = Vec::new();
    while limbs.iter().any(|&l| l != 0) {
        let mut rem: u64 = 0;
        for limb in limbs.iter_mut().rev() {
            let cur = (rem << 32) | *limb as u64;
            *limb = (cur / 1_000_000_000) as u32;
            rem = cur % 1_000_000_000;
        }
        parts.push(rem as u32);
    }
    let mut out = String::new();
    for (i, part) in parts.iter().rev().enumerate() {
        if i == 0 {
            out.push_str(&part.to_string());
        } else {
            out.push_str(&format!("{part:09}"));
        }
    }
    if out.is_empty() {
        out.push('0');
    }
    out
}

/// Digits of the atom in base 2^bits, most significant first.
fn radix_pow2(atom: &Atom, bits: usize, alphabet: &[u8]) -> String {
    let total = atom.0.len() * 8;
    let mut digits = Vec::new();
    let mut at = 0;
    while at < total {
        let mut v = 0usize;
        for i in 0..bits {
            let bit = at + i;
            if bit < total && atom.0[bit >> 3] >> (bit & 7) & 1 == 1 {
                v |= 1 << i;
            }
        }
        digits.push(alphabet[v]);
        at += bits;
    }
    while digits.len() > 1 && digits.last() == Some(&alphabet[0]) {
        digits.pop();
    }
    if digits.is_empty() {
        digits.push(alphabet[0]);
    }
    digits.reverse();
    String::from_utf8(digits).unwrap_or_default()
}

fn shift_right_one(atom: &Atom, round_up: bool) -> Atom {
    // (a + 1) / 2 for negatives, a / 2 for positives.
    let mut bytes = atom.0.clone();
    if round_up {
        let mut carry = true;
        for b in bytes.iter_mut() {
            if !carry {
                break;
            }
            let (v, c) = b.overflowing_add(1);
            *b = v;
            carry = c;
        }
        if carry {
            bytes.push(1);
        }
    }
    let mut carry = 0u8;
    for b in bytes.iter_mut().rev() {
        let next = *b & 1;
        *b = (*b >> 1) | (carry << 7);
        carry = next;
    }
    Atom::from_bytes(bytes)
}

fn syllable(table: &str, byte: u8) -> &str {
    let i = byte as usize * 3;
    &table[i..i + 3]
}

fn syllables(bytes_be: &[u8], out: &mut String) {
    let mut bytes = bytes_be.to_vec();
    if bytes.is_empty() {
        bytes.push(0);
    }
    if bytes.len() == 1 {
        out.push_str(syllable(SUFFIXES, bytes[0]));
        return;
    }
    if bytes.len() % 2 == 1 {
        bytes.insert(0, 0);
    }
    let pairs = bytes.len() / 2;
    for (i, pair) in bytes.chunks(2).enumerate() {
        if i != 0 {
            out.push_str(if (pairs - i).is_multiple_of(4) {
                "--"
            } else {
                "-"
            });
        }
        out.push_str(syllable(PREFIXES, pair[0]));
        out.push_str(syllable(SUFFIXES, pair[1]));
    }
}

/// `@p`: a ship name.
pub fn patp(atom: &Atom) -> String {
    let scrambled = match atom.as_u64() {
        Some(v) => Atom::from_u64(fein(v)),
        None => atom.clone(),
    };
    let mut be = scrambled.0.clone();
    be.reverse();
    let mut out = String::from("~");
    syllables(&be, &mut out);
    out
}

fn patq(atom: &Atom) -> String {
    let mut be = atom.0.clone();
    be.reverse();
    let mut out = String::from(".~");
    syllables(&be, &mut out);
    out
}

fn fein(v: u64) -> u64 {
    if (0x1_0000..=0xffff_ffff).contains(&v) {
        0x1_0000 + feis(v - 0x1_0000)
    } else if v > 0xffff_ffff {
        (v & 0xffff_ffff_0000_0000) | fein(v & 0xffff_ffff)
    } else {
        v
    }
}

fn feis(m: u64) -> u64 {
    let c = fen(m);
    if c < 0xffff_ffff {
        c
    } else {
        fen(c)
    }
}

/// Four Feistel rounds over a 65535 x 65536 domain, as in Hoon's `+ob`.
fn fen(m: u64) -> u64 {
    const A: u64 = 0xffff;
    const B: u64 = 0x1_0000;
    const RAKU: [u32; 4] = [0xb76d_5eed, 0xee28_1300, 0x85bc_ae01, 0x4b38_7af7];
    let mut ell = m % A;
    let mut arr = m / A;
    for (j, seed) in RAKU.iter().enumerate() {
        let f = muk(*seed, arr as u16) as u64;
        let tmp = if j % 2 == 0 {
            (f + ell) % A
        } else {
            (f + ell) % B
        };
        ell = arr;
        arr = tmp;
    }
    if arr == A {
        arr * A + ell
    } else {
        ell * A + arr
    }
}

/// MurmurHash3 (x86, 32-bit) of the two little-endian bytes of `key`.
fn muk(seed: u32, key: u16) -> u32 {
    let mut k = key as u32;
    k = k.wrapping_mul(0xcc9e_2d51);
    k = k.rotate_left(15);
    k = k.wrapping_mul(0x1b87_3593);
    let mut h = seed ^ k;
    h ^= 2;
    h ^= h >> 16;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 13;
    h = h.wrapping_mul(0xc2b2_ae35);
    h ^= h >> 16;
    h
}

fn fraction(frac: u64) -> String {
    if frac == 0 {
        return String::new();
    }
    let mut groups: Vec<String> = (0..4)
        .rev()
        .map(|i| format!("{:04x}", frac >> (16 * i) & 0xffff))
        .collect();
    while groups.last().is_some_and(|g| g == "0000") {
        groups.pop();
    }
    format!("..{}", groups.join("."))
}

/// `@da`: an absolute date.
pub fn da(atom: &Atom) -> Option<String> {
    let v = atom.as_u128()?;
    let secs = (v >> 64) as i128 - UNIX_EPOCH_SECS;
    let frac = v as u64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil-from-days, proleptic Gregorian.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + if month <= 2 { 1 } else { 0 };
    if !(1..=9_999_999).contains(&year) {
        return None;
    }
    let mut out = format!("~{year}.{month:02}.{day:02}");
    if rem != 0 || frac != 0 {
        out.push_str(&format!(
            "..{:02}.{:02}.{:02}",
            rem / 3600,
            rem / 60 % 60,
            rem % 60
        ));
        out.push_str(&fraction(frac));
    }
    Some(out)
}

/// The `@da` of a time given in seconds since 1970.
pub fn da_unix(secs: u64) -> String {
    let date = (secs as u128 + UNIX_EPOCH_SECS as u128) << 64;
    da(&Atom(date.to_le_bytes().to_vec())).unwrap_or_default()
}

/// `@dr`: a span of time.
pub fn dr(atom: &Atom) -> Option<String> {
    let v = atom.as_u128()?;
    let secs = (v >> 64) as u64;
    let frac = v as u64;
    let mut parts = Vec::new();
    for (unit, size) in [("d", 86_400), ("h", 3_600), ("m", 60), ("s", 1)] {
        let n = if unit == "d" {
            secs / size
        } else {
            secs / size % if unit == "h" { 24 } else { 60 }
        };
        if n != 0 {
            parts.push(format!("{unit}{}", ud_u64(n)));
        }
    }
    if parts.is_empty() {
        parts.push("s0".to_string());
    }
    Some(format!("~{}{}", parts.join("."), fraction(frac)))
}

/// Read a `@uw` literal such as `0w1.d6Fqa`.
pub fn uw_parse(text: &str) -> Option<Atom> {
    let digits = text.trim().strip_prefix("0w")?;
    let mut bytes = Vec::with_capacity(digits.len() * 3 / 4 + 1);
    let (mut acc, mut held) = (0u32, 0u32);
    for ch in digits.bytes().rev() {
        let value = match ch {
            b'.' => continue,
            b'0'..=b'9' => ch - b'0',
            b'a'..=b'z' => ch - b'a' + 10,
            b'A'..=b'Z' => ch - b'A' + 36,
            b'-' => 62,
            b'~' => 63,
            _ => return None,
        };
        acc |= (value as u32) << held;
        held += 6;
        while held >= 8 {
            bytes.push(acc as u8);
            acc >>= 8;
            held -= 8;
        }
    }
    if held > 0 {
        bytes.push(acc as u8);
    }
    Some(Atom::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(v: u128) -> Atom {
        Atom::from_bytes(v.to_le_bytes().to_vec())
    }

    // Expected values are what `+scot` printed on a live ship (vere 4.6).
    #[test]
    fn ships() {
        assert_eq!(patp(&a(0)), "~zod");
        assert_eq!(patp(&a(255)), "~fes");
        assert_eq!(patp(&a(256)), "~marzod");
        assert_eq!(patp(&a(65_535)), "~fipfes");
        assert_eq!(patp(&a(65_536)), "~dapnep-ronmyl");
        assert_eq!(patp(&a(4_294_967_295)), "~dostec-risfen");
        assert_eq!(patp(&a(4_294_967_296)), "~doznec-dozzod-dozzod");
        assert_eq!(
            patp(&a(0x1234_5678_9abc_def0)),
            "~doprut-posfel-torter-noctux"
        );
        assert_eq!(patp(&a(1 << 64)), "~doznec--dozzod-dozzod-dozzod-dozzod");
        assert_eq!(
            patp(&a(0xdead_beef_cafe_f00d_1234_5678_9abc_def0)),
            "~ribmug-hilmun-masnev-lapser--doprut-posfel-tilbyt-riblyr"
        );
    }

    #[test]
    fn dates() {
        let epoch = (UNIX_EPOCH_SECS as u128) << 64;
        assert_eq!(da(&a(epoch)).unwrap(), "~1970.01.01");
        let y2k = ((UNIX_EPOCH_SECS as u128 + 946_684_800) << 64) | 0;
        assert_eq!(da(&a(y2k)).unwrap(), "~2000.01.01");
        // ~2026.12.8..16.02.17..abcd
        let secs = UNIX_EPOCH_SECS as u128 + 1_796_745_737;
        let t = (secs << 64) | (0xabcd << 48);
        assert_eq!(da(&a(t)).unwrap(), "~2026.12.08..16.02.17..abcd");
    }

    #[test]
    fn spans() {
        let secs: u128 = 86_400 + 2 * 3_600 + 3 * 60 + 4;
        assert_eq!(dr(&a(secs << 64)).unwrap(), "~d1.h2.m3.s4");
        assert_eq!(dr(&a((1 << 64) | (1 << 48))).unwrap(), "~s1..0001");
    }

    #[test]
    fn numbers() {
        assert_eq!(fmt("ud", &a(0)), "0");
        assert_eq!(fmt("ud", &a(1_234_567)), "1.234.567");
        assert_eq!(fmt("ux", &a(0xdead_beef_1234)), "0xdead.beef.1234");
        assert_eq!(fmt("uv", &a(0xdead_beef_1234)), "0v6ulmv.eu4hk");
        assert_eq!(fmt("uw", &a(0xdead_beef_1234)), "0wTGS.-XN8Q");
        assert_eq!(uw_parse("0wTGS.-XN8Q"), Some(a(0xdead_beef_1234)));
        assert_eq!(uw_parse("0w0"), Some(a(0)));
        assert_eq!(uw_parse("nope"), None);
        assert_eq!(fmt("if", &a(0x7f00_0001)), ".127.0.0.1");
        assert_eq!(fmt("uvJ", &a(0)), "0v0");
        assert_eq!(fmt("f", &a(0)), "%.y");
        assert_eq!(fmt("tas", &Atom::from_str("known")), "%known");
        assert_eq!(fmt("t", &Atom::from_str("hi there")), "'hi there'");
    }

    #[test]
    fn big_decimal() {
        // 2^128
        let mut bytes = vec![0u8; 17];
        bytes[16] = 1;
        assert_eq!(
            ud(&Atom::from_bytes(bytes)),
            "340.282.366.920.938.463.463.374.607.431.768.211.456"
        );
    }
}
