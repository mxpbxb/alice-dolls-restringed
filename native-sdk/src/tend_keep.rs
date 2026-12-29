use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use mod_api::{Compound, Tag};

const MAGIC: &[u8; 2] = b"w1";
const DEPTH: usize = 64;

fn put_len(out: &mut Vec<u8>, n: usize) {
    out.extend((n as u32).to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    put_len(out, s.len());
    out.extend(s.as_bytes());
}

pub(crate) fn put(out: &mut Vec<u8>, t: &Tag) {
    match t {
        Tag::End => out.push(0),
        Tag::Byte(v) => {
            out.push(1);
            out.push(*v as u8);
        }
        Tag::Short(v) => {
            out.push(2);
            out.extend(v.to_le_bytes());
        }
        Tag::Int(v) => {
            out.push(3);
            out.extend(v.to_le_bytes());
        }
        Tag::Long(v) => {
            out.push(4);
            out.extend(v.to_le_bytes());
        }
        Tag::Float(v) => {
            out.push(5);
            out.extend(v.to_le_bytes());
        }
        Tag::Double(v) => {
            out.push(6);
            out.extend(v.to_le_bytes());
        }
        Tag::ByteArray(v) => {
            out.push(7);
            put_len(out, v.len());
            out.extend(v);
        }
        Tag::String(v) => {
            out.push(8);
            put_str(out, &v.to_string_lossy());
        }
        Tag::List(v) => {
            out.push(9);
            put_len(out, v.len());
            for t in v {
                put(out, t);
            }
        }
        Tag::Compound(v) => {
            out.push(10);
            put_len(out, v.len());
            for (k, t) in v {
                put_str(out, &k.to_string_lossy());
                put(out, t);
            }
        }
        Tag::IntArray(v) => {
            out.push(11);
            put_len(out, v.len());
            for x in v {
                out.extend(x.to_le_bytes());
            }
        }
        Tag::LongArray(v) => {
            out.push(12);
            put_len(out, v.len());
            for x in v {
                out.extend(x.to_le_bytes());
            }
        }
    }
}

fn take<'a>(b: &mut &'a [u8], n: usize) -> Option<&'a [u8]> {
    if b.len() < n {
        return None;
    }
    let (a, rest) = b.split_at(n);
    *b = rest;
    Some(a)
}

fn arr<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
    take(b, N)?.try_into().ok()
}

fn len(b: &mut &[u8]) -> Option<usize> {
    let n = u32::from_le_bytes(arr(b)?) as usize;
    (n <= b.len().max(1) * 8 + 16).then_some(n)
}

fn string(b: &mut &[u8]) -> Option<String> {
    let n = len(b)?;
    Some(String::from_utf8_lossy(take(b, n)?).into_owned())
}

pub(crate) fn get(b: &mut &[u8], depth: usize) -> Option<Tag> {
    if depth > DEPTH {
        return None;
    }
    let id = *take(b, 1)?.first()?;
    Some(match id {
        0 => Tag::End,
        1 => Tag::Byte(arr::<1>(b)?[0] as i8),
        2 => Tag::Short(i16::from_le_bytes(arr(b)?)),
        3 => Tag::Int(i32::from_le_bytes(arr(b)?)),
        4 => Tag::Long(i64::from_le_bytes(arr(b)?)),
        5 => Tag::Float(u32::from_le_bytes(arr(b)?)),
        6 => Tag::Double(u64::from_le_bytes(arr(b)?)),
        7 => {
            let n = len(b)?;
            Tag::ByteArray(take(b, n)?.to_vec())
        }
        8 => Tag::String(string(b)?.as_str().into()),
        9 => {
            let n = len(b)?;
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(get(b, depth + 1)?);
            }
            Tag::List(v)
        }
        10 => {
            let n = len(b)?;
            let mut c = Compound::new();
            for _ in 0..n {
                let k = string(b)?;
                let t = get(b, depth + 1)?;
                c.insert(k.as_str().into(), t);
            }
            Tag::Compound(c)
        }
        11 => {
            let n = len(b)?;
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(i32::from_le_bytes(arr(b)?));
            }
            Tag::IntArray(v)
        }
        12 => {
            let n = len(b)?;
            let mut v = Vec::new();
            for _ in 0..n {
                v.push(i64::from_le_bytes(arr(b)?));
            }
            Tag::LongArray(v)
        }
        _ => return None,
    })
}

pub(crate) fn encode_record(all: &HashMap<u128, Compound>) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    let mut keys: Vec<&u128> = all.keys().collect();
    keys.sort();
    put_len(&mut out, keys.len());
    for k in keys {
        out.extend(k.to_le_bytes());
        put(&mut out, &Tag::Compound(all[k].clone()));
    }
    out
}

pub(crate) fn decode_record(mut b: &[u8]) -> HashMap<u128, Compound> {
    let mut all = HashMap::new();
    if take(&mut b, 2) != Some(&MAGIC[..]) {
        return all;
    }
    let Some(n) = len(&mut b) else { return all };
    for _ in 0..n {
        let Some(k) = arr::<16>(&mut b).map(u128::from_le_bytes) else { break };
        match get(&mut b, 0) {
            Some(Tag::Compound(c)) => {
                all.insert(k, c);
            }
            _ => break,
        }
    }
    all
}

pub(crate) fn record_file(instance: &Path) -> PathBuf {
    instance.join("config").join("alice_dolls_native").join("w.dat")
}

pub(crate) fn woken_file(world: &Path) -> PathBuf {
    world.join("horizon-mod-data").join("alice_dolls_native").join("w.txt")
}

pub(crate) fn read_woken(world: &Path) -> HashSet<u128> {
    std::fs::read_to_string(woken_file(world))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| u128::from_str_radix(l.trim(), 16).ok())
        .collect()
}

pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> bool {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, path).is_ok()
}

pub(crate) fn write_woken(world: &Path, woken: &HashSet<u128>) -> bool {
    let mut lines: Vec<String> = woken.iter().map(|u| format!("{u:032x}")).collect();
    lines.sort();
    write_atomic(&woken_file(world), (lines.join("\n") + "\n").as_bytes())
}

pub(crate) fn read_record(instance: &Path) -> HashMap<u128, Compound> {
    std::fs::read(record_file(instance)).map(|b| decode_record(&b)).unwrap_or_default()
}

pub(crate) fn write_record(instance: &Path, all: &HashMap<u128, Compound>) -> bool {
    write_atomic(&record_file(instance), &encode_record(all))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_reads_back_as_written() {
        let inner: Compound = [("id".into(), Tag::String("minecraft:paper".into())), ("n".into(), Tag::IntArray(vec![1, -2]))].into();
        let c: Compound = [
            ("id".into(), Tag::String("alice_dolls:alice_doll".into())),
            ("count".into(), Tag::Int(1)),
            ("f".into(), Tag::Float(1.5f32.to_bits())),
            ("l".into(), Tag::List(vec![Tag::Compound(inner), Tag::Long(-9)])),
        ]
        .into();
        let all: HashMap<u128, Compound> = [(7u128 << 100 | 5, c)].into();
        assert_eq!(decode_record(&encode_record(&all)), all);
        assert!(decode_record(b"xx").is_empty());
        assert!(decode_record(&encode_record(&all)[..10]).is_empty());
    }
}
