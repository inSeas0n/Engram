// Shared zero-dependency compile-time source-hash helper for Engram crates.
// Included via `include!` from `build.rs` so all targets share byte-for-byte
// Go `internal/buildinfo` parity (`rel\0raw_bytes\0` SHA-256) with zero extra deps.

use std::fs;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
struct DirWalkSpec<'a> {
    rel_dir: &'a str,
    exts: &'a [&'a str],
    skip_dirs: &'a [&'a str],
}

fn emit_target_source_hash(
    repo_root: &Path,
    env_var_name: &str,
    explicit_files: &[&str],
    dir_specs: &[DirWalkSpec<'_>],
) -> String {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let mut rel_files: Vec<String> = Vec::new();
    for rel in explicit_files {
        let abs = repo_root.join(rel);
        if abs.is_file() {
            rel_files.push(rel.replace('\\', "/"));
        }
    }

    for spec in dir_specs {
        let dir = repo_root.join(spec.rel_dir);
        if dir.is_dir() {
            println!("cargo:rerun-if-changed={}", dir.display());
            collect_matching_files(repo_root, &dir, spec.exts, spec.skip_dirs, &mut rel_files);
        }
    }

    rel_files.sort();
    rel_files.dedup();
    assert!(
        !rel_files.is_empty(),
        "No source files found for {env_var_name} under {}",
        repo_root.display()
    );

    let mut hasher = Sha256::new();
    for rel in &rel_files {
        let abs = repo_root.join(rel);
        println!("cargo:rerun-if-changed={}", abs.display());
        let raw = fs::read(&abs)
            .unwrap_or_else(|e| panic!("Failed reading {} for {env_var_name}: {e}", abs.display()));
        hasher.update(rel.as_bytes());
        hasher.update(&[0u8]);
        hasher.update(&raw);
        hasher.update(&[0u8]);
    }
    let digest = hasher.finalize_hex();
    println!("cargo:rustc-env={env_var_name}={digest}");
    digest
}

fn collect_matching_files(
    repo_root: &Path,
    dir: &Path,
    exts: &[&str],
    skip_dirs: &[&str],
    out: &mut Vec<String>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    paths.sort();
    for path in paths {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if path.is_dir() {
            if matches!(
                name,
                ".git" | "target" | "node_modules" | ".venv" | "__pycache__" | "dist"
            ) || skip_dirs.iter().any(|s| s.eq_ignore_ascii_case(name))
            {
                continue;
            }
            println!("cargo:rerun-if-changed={}", path.display());
            collect_matching_files(repo_root, &path, exts, skip_dirs, out);
        } else if path.is_file() {
            let low = name.to_ascii_lowercase();
            if exts.iter().any(|ext| low.ends_with(ext)) {
                if let Ok(rel) = path.strip_prefix(repo_root) {
                    out.push(rel.to_string_lossy().replace('\\', "/"));
                }
            }
        }
    }
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    h.finalize_hex()
}

struct Sha256 {
    state: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_bytes: u64,
}

impl Sha256 {
    const H0: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
        0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: Self::H0,
            buf: [0u8; 64],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    fn update(&mut self, mut input: &[u8]) {
        self.total_bytes = self.total_bytes.wrapping_add(input.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(input.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&input[..take]);
            self.buf_len += take;
            input = &input[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while input.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&input[..64]);
            self.compress(&block);
            input = &input[64..];
        }
        if !input.is_empty() {
            self.buf[..input.len()].copy_from_slice(input);
            self.buf_len = input.len();
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, slot) in w.iter_mut().enumerate().take(16) {
            let j = i * 4;
            *slot = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k_i, &w_i) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k_i)
                .wrapping_add(w_i);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let vals = [a, b, c, d, e, f, g, h];
        for (dst, v) in self.state.iter_mut().zip(vals) {
            *dst = dst.wrapping_add(v);
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_bytes.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = [0u8; 64];
            let rem = 64 - self.buf_len;
            self.update(&pad[..rem]);
        }
        let pad_len = 56 - self.buf_len;
        if pad_len > 0 {
            let pad = [0u8; 56];
            self.update(&pad[..pad_len]);
        }
        self.update(&bit_len.to_be_bytes());
        debug_assert_eq!(self.buf_len, 0);

        let mut out = String::with_capacity(64);
        for word in self.state {
            for b in word.to_be_bytes() {
                use std::fmt::Write;
                let _ = write!(&mut out, "{b:02x}");
            }
        }
        out
    }
}
