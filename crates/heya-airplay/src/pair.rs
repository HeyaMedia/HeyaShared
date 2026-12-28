//! Pairing without a PIN: SRP-6a (RFC 5054) with a group of 3072 bits and
//! SHA-512, with the code that speakers in a home take from everybody. Both
//! sides then have a key, and the connection is encrypted with it.
use anyhow::{Context, Result, bail, ensure};
use chacha20poly1305::{
    ChaCha20Poly1305, KeyInit,
    aead::{Aead, Payload},
};
use num_bigint::BigUint;
use sha2::{Digest, Sha512};

const USER: &str = "Pair-Setup";
const CODE: &str = "3939";
/// The group of 3072 bits from RFC 3526.
const PRIME: &str = "ffffffffffffffffc90fdaa22168c234c4c6628b80dc1cd129024e088a67cc74020bbea63b139b22514a08798e3404ddef9519b3cd3a431b302b0a6df25f14374fe1356d6d51c245e485b576625e7ec6f44c42e9a637ed6b0bff5cb6f406b7edee386bfb5a899fa5ae9f24117c4b1fe649286651ece45b3dc2007cb8a163bf0598da48361c55d39a69163fa8fd24cf5f83655d23dca3ad961c62f356208552bb9ed529077096966d670c354e4abc9804f1746c08ca18217c32905e462e36ce3be39e772c180e86039b2783a2ec07a28fb5c55df06f4c52c9de2bcbf6955817183995497cea956ae515d2261898fa051015728e5a8aaac42dad33170d04507a33a85521abdf1cba64ecfb850458dbef0a8aea71575d060c7db3970f85a6e1e4c7abf5ae8cdb0933d71e8c94e04a25619dcee3d2261ad2ee6bf12ffa06d98a0864d87602733ec86a64521f2b18177b200cbbe117577a615d6c770988c0bad946e208e24fa074e5ab3143db5bfce0fd108e4b82d120a93ad2caffffffffffffffff";
const LENGTH: usize = 384;

pub const METHOD: u8 = 0;
pub const SALT: u8 = 2;
pub const KEY: u8 = 3;
pub const PROOF: u8 = 4;
pub const STATE: u8 = 6;
pub const ERROR: u8 = 7;
pub const FLAGS: u8 = 19;

/// Pieces with a type and a length. A long value comes in parts of 255 bytes.
pub fn pack(items: &[(u8, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (kind, value) in items {
        for part in value.chunks(255) {
            out.extend([*kind, part.len() as u8]);
            out.extend(part);
        }
    }
    out
}

pub fn unpack(mut data: &[u8]) -> Result<Vec<(u8, Vec<u8>)>> {
    let mut out: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut full = false;
    while let [kind, length, rest @ ..] = data {
        let length = *length as usize;
        ensure!(
            rest.len() >= length,
            "the speaker's pairing answer ends early"
        );
        let (value, next) = rest.split_at(length);
        match out.last_mut() {
            Some((last, all)) if full && last == kind => all.extend(value),
            _ => out.push((*kind, value.to_vec())),
        }
        full = length == 255;
        data = next;
    }
    Ok(out)
}

pub fn piece(items: &[(u8, Vec<u8>)], kind: u8) -> Option<&[u8]> {
    let found = items.iter().find(|(k, _)| *k == kind)?;
    Some(&found.1)
}

fn hash(parts: &[&[u8]]) -> [u8; 64] {
    let mut hash = Sha512::new();
    for part in parts {
        hash.update(part);
    }
    hash.finalize().into()
}

fn padded(number: &BigUint) -> Vec<u8> {
    let bytes = number.to_bytes_be();
    let mut out = vec![0; LENGTH.saturating_sub(bytes.len())];
    out.extend(bytes);
    out
}

/// Our half of the exchange.
pub struct Exchange {
    prime: BigUint,
    secret: BigUint,
    public: BigUint,
}

pub struct Agreed {
    pub proof: [u8; 64],
    /// What the speaker must answer.
    expected: [u8; 64],
    pub key: [u8; 64],
}

impl Exchange {
    pub fn new(secret: [u8; 32]) -> Self {
        let prime = BigUint::parse_bytes(PRIME.as_bytes(), 16).expect("a number");
        let secret = BigUint::from_bytes_be(&secret);
        let public = BigUint::from(5u8).modpow(&secret, &prime);
        Self {
            prime,
            secret,
            public,
        }
    }

    pub fn public(&self) -> Vec<u8> {
        padded(&self.public)
    }

    pub fn agree(&self, salt: &[u8], theirs: &[u8]) -> Result<Agreed> {
        let (n, g) = (&self.prime, BigUint::from(5u8));
        let b = BigUint::from_bytes_be(theirs);
        ensure!(&b % n != BigUint::ZERO, "the speaker sent an empty key");
        let u = hash(&[&self.public(), &padded(&b)]);
        let u = BigUint::from_bytes_be(&u);
        ensure!(u != BigUint::ZERO, "the speaker sent an empty key");
        let k = BigUint::from_bytes_be(&hash(&[&padded(n), &padded(&g)]));
        let inner = hash(&[USER.as_bytes(), b":", CODE.as_bytes()]);
        let x = BigUint::from_bytes_be(&hash(&[salt, &inner]));
        // (B - k * g^x) ^ (a + u * x), without going below zero.
        let taken = k * g.modpow(&x, n) % n;
        let base = (&b % n + n - taken) % n;
        let shared = base.modpow(&(&self.secret + u * x), n);
        let key = hash(&[&shared.to_bytes_be()]);
        let (hn, hg) = (hash(&[&n.to_bytes_be()]), hash(&[&g.to_bytes_be()]));
        let mixed: Vec<u8> = hn.iter().zip(hg).map(|(a, b)| a ^ b).collect();
        let user = hash(&[USER.as_bytes()]);
        let (a, b) = (self.public.to_bytes_be(), b.to_bytes_be());
        let proof = hash(&[&mixed, &user, salt, &a, &b, &key]);
        let expected = hash(&[&a, &proof, &key]);
        Ok(Agreed {
            proof,
            expected,
            key,
        })
    }
}

impl Agreed {
    pub fn check(&self, answer: &[u8]) -> Result<()> {
        let mut differs = answer.len() ^ self.expected.len();
        for (a, b) in answer.iter().zip(self.expected) {
            differs |= (a ^ b) as usize;
        }
        ensure!(differs == 0, "the speaker did not prove its key");
        Ok(())
    }
}

/// The speaker's half, for tests: its public key and the key of both.
#[cfg(any(test, feature = "testing"))]
pub fn speaker(salt: &[u8], secret: [u8; 32], ours: &[u8]) -> (Vec<u8>, [u8; 64]) {
    let n = BigUint::parse_bytes(PRIME.as_bytes(), 16).expect("a number");
    let g = BigUint::from(5u8);
    let inner = hash(&[USER.as_bytes(), b":", CODE.as_bytes()]);
    let x = BigUint::from_bytes_be(&hash(&[salt, &inner]));
    let v = g.modpow(&x, &n);
    let k = BigUint::from_bytes_be(&hash(&[&padded(&n), &padded(&g)]));
    let b = BigUint::from_bytes_be(&secret);
    let public = (k * &v + g.modpow(&b, &n)) % &n;
    let ours = BigUint::from_bytes_be(ours);
    let u = BigUint::from_bytes_be(&hash(&[&padded(&ours), &padded(&public)]));
    let shared = (ours * v.modpow(&u, &n)).modpow(&b, &n);
    (padded(&public), hash(&[&shared.to_bytes_be()]))
}

/// What the speaker answers to this proof.
#[cfg(any(test, feature = "testing"))]
pub fn answer(ours: &[u8], proof: &[u8], key: &[u8; 64]) -> [u8; 64] {
    let ours = BigUint::from_bytes_be(ours).to_bytes_be();
    hash(&[&ours, proof, key])
}

/// One direction of an encrypted connection.
pub struct Line {
    cipher: ChaCha20Poly1305,
    count: u64,
}

/// Four empty bytes, then eight of a number.
fn nonce(tail: [u8; 8]) -> [u8; 12] {
    let mut out = [0; 12];
    out[4..].copy_from_slice(&tail);
    out
}

pub fn cipher(key: &[u8; 32]) -> ChaCha20Poly1305 {
    ChaCha20Poly1305::new(key.into())
}

pub fn seal(cipher: &ChaCha20Poly1305, tail: [u8; 8], msg: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let sealed = cipher.encrypt(&nonce(tail).into(), Payload { msg, aad });
    sealed.ok().context("could not encrypt")
}

impl Line {
    pub fn new(key: &[u8; 64], salt: &str, info: &str) -> Self {
        let mut out = [0; 32];
        hkdf::Hkdf::<Sha512>::new(Some(salt.as_bytes()), key)
            .expand(info.as_bytes(), &mut out)
            .expect("a short key");
        Self {
            cipher: cipher(&out),
            count: 0,
        }
    }

    fn next(&mut self) -> [u8; 8] {
        self.count += 1;
        (self.count - 1).to_le_bytes()
    }

    pub fn close(&mut self, data: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(data.len() + 32);
        for part in data.chunks(1024) {
            let length = (part.len() as u16).to_le_bytes();
            let tail = self.next();
            out.extend(length);
            out.extend(seal(&self.cipher, tail, part, &length)?);
        }
        Ok(out)
    }

    /// Take whole pieces from the front of `data` and give what was in them.
    pub fn open(&mut self, data: &mut Vec<u8>) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        while let [a, b, rest @ ..] = &data[..] {
            let aad = [*a, *b];
            let length = u16::from_le_bytes(aad) as usize + 16;
            if rest.len() < length {
                break;
            }
            let part = Payload {
                msg: &rest[..length],
                aad: &aad,
            };
            let tail = self.next();
            let Ok(part) = self.cipher.decrypt(&nonce(tail).into(), part) else {
                bail!("the speaker's answer cannot be read");
            };
            out.extend(part);
            data.drain(..length + 2);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_pieces_come_together_again() {
        let long = vec![7; 384];
        let packed = pack(&[(STATE, &[1]), (KEY, &long), (PROOF, &[2, 3])]);
        let items = unpack(&packed).unwrap();
        assert_eq!(piece(&items, KEY), Some(&long[..]));
        assert_eq!(piece(&items, PROOF), Some(&[2, 3][..]));
        assert!(unpack(&packed[..packed.len() - 1]).is_err());
    }

    /// The speaker's side of the same sum must reach the same key.
    #[test]
    fn both_sides_agree_on_a_key() {
        let ours = Exchange::new([5; 32]);
        let (public, key) = speaker(&[9; 16], [6; 32], &ours.public());
        let agreed = ours.agree(&[9; 16], &public).unwrap();
        assert_eq!(agreed.key, key);
        let expected = answer(&ours.public(), &agreed.proof, &key);
        assert_eq!(agreed.expected, expected);
        assert!(agreed.check(&agreed.expected).is_ok());
        assert!(agreed.check(&[0; 64]).is_err() && agreed.check(&[]).is_err());
    }

    #[test]
    fn a_line_reads_what_the_other_end_wrote() {
        let line = || Line::new(&[1; 64], "Control-Salt", "a");
        let (mut write, mut read) = (line(), line());
        let said: Vec<u8> = (0..3000).map(|n| n as u8).collect();
        let mut wire = write.close(&said).unwrap();
        let rest = wire.split_off(2000);
        let mut got = read.open(&mut wire).unwrap();
        wire.extend(rest);
        got.extend(read.open(&mut wire).unwrap());
        assert_eq!(got, said);
        assert!(wire.is_empty());
    }
}
