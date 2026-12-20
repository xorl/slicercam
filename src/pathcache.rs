//! Toolpaths kept between sessions: opening a job again shows the toolpaths it was last
//! calculated with, without calculating them again, so long as nothing they came from has
//! changed. Each is filed under a hash of its key (see `job_key` in main.rs), with the key
//! itself inside to check against, in the app's data folder; only the newest few are kept.
//!
//! The file: a line naming the format, then length-prefixed pieces: the key, a JSON head (the
//! passes and the rest that is small), each program's G-code, and the moves packed 21 bytes
//! each.

use crate::Sliced;
use crate::cam::{Move, Pass, Tri};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"SlicerCam toolpaths 1\n";
/// How many jobs' toolpaths are kept.
const KEEP: usize = 12;

#[derive(serde::Serialize, serde::Deserialize)]
struct Head {
    passes: Vec<Pass>,
    layers: u32,
    names: Vec<String>,
    warnings: Vec<String>,
    flip_at: Option<usize>,
    side_b: Option<usize>,
    tabs: Vec<Tri>,
}

pub fn dir() -> PathBuf {
    crate::tools::dir().with_file_name("toolpaths")
}

fn file_for(dir: &Path, key: &str) -> PathBuf {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    dir.join(format!("{:016x}.paths", h.finish()))
}

/// Keep `s` under `key`, then drop all but the newest [`KEEP`].
pub fn save(key: &str, s: &Sliced) -> Result<(), String> {
    save_in(&dir(), key, s)
}

/// The toolpaths kept under `key`, if there are any and they read back whole.
pub fn load(key: &str) -> Option<Sliced> {
    load_in(&dir(), key)
}

fn save_in(dir: &Path, key: &str, s: &Sliced) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = file_for(dir, key);
    let tmp = path.with_extension("part");
    write(&tmp, key, s).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    prune(dir);
    Ok(())
}

fn load_in(dir: &Path, key: &str) -> Option<Sliced> {
    let mut f = std::io::BufReader::new(std::fs::File::open(file_for(dir, key)).ok()?);
    let mut magic = vec![0; MAGIC.len()];
    f.read_exact(&mut magic).ok()?;
    if magic != MAGIC || bytes(&mut f)? != key.as_bytes() {
        return None;
    }
    let head: Head = serde_json::from_slice(&bytes(&mut f)?).ok()?;
    let mut split = Vec::with_capacity(head.names.len());
    for name in head.names {
        split.push((name, String::from_utf8(bytes(&mut f)?).ok()?));
    }
    let m6 = String::from_utf8(bytes(&mut f)?).ok()?;
    let n = u64(&mut f)? as usize;
    let mut moves = Vec::with_capacity(n);
    let mut b = [0u8; 21];
    for _ in 0..n {
        f.read_exact(&mut b).ok()?;
        let g = |k: usize| f32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
        let u = |k: usize| u32::from_le_bytes([b[k], b[k + 1], b[k + 2], b[k + 3]]);
        moves.push(Move { rapid: b[0] != 0, p: [g(1) as f64, g(5) as f64, g(9) as f64], layer: u(13), pass: u(17) as usize, feed: 1.0 });
    }
    // each move's share of the feed, in whole percents
    let feeds = bytes(&mut f)?;
    if feeds.len() != moves.len() {
        return None;
    }
    for (m, k) in moves.iter_mut().zip(feeds) {
        m.feed = k as f64 / 100.0;
    }
    if moves.iter().any(|m| m.pass >= head.passes.len()) {
        return None;
    }
    Some(Sliced { moves, passes: head.passes, layers: head.layers, split, m6, warnings: head.warnings, flip_at: head.flip_at, side_b: head.side_b, tabs: head.tabs })
}

fn write(path: &Path, key: &str, s: &Sliced) -> std::io::Result<()> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    f.write_all(MAGIC)?;
    put(&mut f, key.as_bytes())?;
    let head = Head { passes: s.passes.clone(), layers: s.layers, names: s.split.iter().map(|p| p.0.clone()).collect(), warnings: s.warnings.clone(), flip_at: s.flip_at, side_b: s.side_b, tabs: s.tabs.clone() };
    put(&mut f, &serde_json::to_vec(&head).map_err(std::io::Error::other)?)?;
    for (_, g) in &s.split {
        put(&mut f, g.as_bytes())?;
    }
    put(&mut f, s.m6.as_bytes())?;
    f.write_all(&(s.moves.len() as u64).to_le_bytes())?;
    for m in &s.moves {
        let mut b = [0u8; 21];
        b[0] = m.rapid as u8;
        for k in 0..3 {
            b[1 + 4 * k..5 + 4 * k].copy_from_slice(&(m.p[k] as f32).to_le_bytes());
        }
        b[13..17].copy_from_slice(&m.layer.to_le_bytes());
        b[17..21].copy_from_slice(&(m.pass as u32).to_le_bytes());
        f.write_all(&b)?;
    }
    // feed shares are whole percents (cam's steps of 5%)
    put(&mut f, &s.moves.iter().map(|m| (m.feed * 100.0).round().clamp(0.0, 255.0) as u8).collect::<Vec<_>>())?;
    f.flush()?;
    f.get_ref().sync_all()
}

fn put(f: &mut impl Write, b: &[u8]) -> std::io::Result<()> {
    f.write_all(&(b.len() as u64).to_le_bytes())?;
    f.write_all(b)
}

fn u64(f: &mut impl Read) -> Option<u64> {
    let mut b = [0u8; 8];
    f.read_exact(&mut b).ok()?;
    Some(u64::from_le_bytes(b))
}

fn bytes(f: &mut impl Read) -> Option<Vec<u8>> {
    let n = u64(f)? as usize;
    // a damaged length should not ask for more memory than any job needs
    if n > 1 << 31 {
        return None;
    }
    let mut v = vec![0; n];
    f.read_exact(&mut v).ok()?;
    Some(v)
}

/// All but the newest [`KEEP`] kept toolpaths removed.
fn prune(dir: &Path) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "paths")).filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in files.into_iter().skip(KEEP) {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cam::{OpKind, tests::pass};

    fn sample() -> Sliced {
        let mv = |rapid, p: [f64; 3], pass, feed| Move { rapid, p, layer: 3, pass, feed };
        Sliced {
            moves: vec![mv(true, [0.0, 0.0, 5.0], 0, 1.0), mv(false, [10.25, -3.5, -1.0], 1, 0.65)],
            passes: vec![pass(OpKind::Rough, 6.0, 2.0, 0.3), pass(OpKind::Finish, 3.0, 1.0, 0.0)],
            layers: 7,
            split: vec![("T1".into(), "G1X1\n".into()), ("T2".into(), "G1X2\n".into())],
            m6: "T1 M6\nG1X1\nT2 M6\nG1X2\n".into(),
            warnings: vec!["a warning".into()],
            flip_at: Some(1),
            side_b: Some(1),
            tabs: vec![[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]],
        }
    }

    /// Kept toolpaths read back as they were, only under their own key, and only the newest few
    /// are kept.
    #[test]
    fn keeps_toolpaths_between_sessions() {
        let dir = std::env::temp_dir().join(format!("slicercam-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = sample();
        save_in(&dir, "job one", &s).unwrap();
        let back = load_in(&dir, "job one").expect("not read back");
        assert_eq!(back.moves, s.moves);
        assert_eq!(back.passes, s.passes);
        assert_eq!((back.layers, back.flip_at, back.side_b), (7, Some(1), Some(1)));
        assert_eq!((back.split, back.m6, back.warnings, back.tabs), (s.split.clone(), s.m6.clone(), s.warnings.clone(), s.tabs.clone()));
        assert!(load_in(&dir, "job two").is_none(), "another job's key found toolpaths");
        for k in 0..KEEP + 3 {
            save_in(&dir, &format!("job {k}"), &s).unwrap();
        }
        let n = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(n, KEEP, "{n} kept");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
