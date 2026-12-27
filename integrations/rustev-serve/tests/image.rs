//! Static checks of the image definition against spec 042 3.16, spec 077
//! 3.1 and the base image row of spec 010's rustev-serve binding record. The
//! built image itself is checked by `image/check.sh` (non-root, entrypoint,
//! no shell), which also runs `the_image_binary_is_static` on the binary it
//! copies out of the image.
use std::path::Path;

fn read(relative: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::read_to_string(root.join(relative)).unwrap_or_else(|e| panic!("{relative}: {e}"))
}

/// The Dockerfile's instructions, comments and continuations removed.
fn instructions() -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in read("integrations/rustev-serve/image/Dockerfile").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line.strip_suffix('\\') {
            Some(head) => {
                current.push_str(head.trim_end());
                current.push(' ');
            }
            None => {
                current.push_str(line);
                out.push(std::mem::take(&mut current));
            }
        }
    }
    assert!(current.is_empty(), "dangling continuation");
    out
}

fn stages() -> Vec<Vec<String>> {
    let mut stages: Vec<Vec<String>> = Vec::new();
    for instruction in instructions() {
        if instruction.starts_with("FROM ") {
            stages.push(Vec::new());
        }
        stages
            .last_mut()
            .expect("the first instruction is FROM")
            .push(instruction);
    }
    stages
}

fn image_of(from: &str) -> &str {
    from.split_whitespace().nth(1).expect("FROM names an image")
}

fn digest_of(image: &str) -> &str {
    let (_, digest) = image
        .split_once("@sha256:")
        .unwrap_or_else(|| panic!("{image} is not pinned by digest"));
    assert_eq!(digest.len(), 64, "{image}");
    assert!(
        digest
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    digest
}

#[test]
fn every_base_is_pinned_by_digest() {
    let stages = stages();
    assert_eq!(stages.len(), 2, "a builder stage and the runtime stage");
    for stage in &stages {
        digest_of(image_of(&stage[0]));
    }
}

#[test]
fn runtime_base_is_the_binding_records_distroless_index() {
    let stages = stages();
    let runtime = image_of(&stages[1][0]);
    // Spec 077 3.1.1: the static base, which holds no library at all.
    assert!(
        runtime.starts_with("gcr.io/distroless/static-debian13:nonroot@sha256:"),
        "{runtime}"
    );
    let digest = digest_of(runtime);
    let record = read("specs/010-integrations/spec.md");
    let row = record
        .lines()
        .find(|line| line.starts_with("| 042 2.2: base image |"))
        .expect("the binding record's base image row");
    assert!(
        row.contains(&format!("index `sha256:{digest}`")),
        "the runtime base is not the recorded index: {row}"
    );
}

#[test]
fn builder_is_the_release_tools_linux_gnu_toolchain() {
    let stages = stages();
    let builder = image_of(&stages[0][0]);
    let artifacts = read("tools/rustev-release/artifacts.sh");
    assert!(
        artifacts.contains(&format!("*-gnu) image='{builder}'")),
        "the builder is not artifacts.sh's linux gnu image: {builder}"
    );
}

#[test]
fn runtime_stage_holds_the_binary_only_as_non_root() {
    let stages = stages();
    let runtime = &stages[1][1..];
    assert_eq!(
        runtime,
        [
            "COPY --from=build --chown=0:0 /out/rustev-serve /usr/local/bin/rustev-serve",
            "USER 65532:65532",
            r#"ENTRYPOINT ["/usr/local/bin/rustev-serve", "--config", "/etc/rustev/serve.json"]"#,
        ],
        "the runtime stage copies the binary only, runs no command and sets the fixed entrypoint"
    );
}

#[test]
fn builder_builds_the_locked_binary() {
    let stages = stages();
    let build = stages[0]
        .iter()
        .find(|i| i.contains("cargo build -p rustev-serve "))
        .unwrap_or_else(|| panic!("no build of rustev-serve: {:?}", stages[0]));
    // Spec 077 3.1.1: the platform's musl target, linked statically.
    for part in [
        r#"target="$(uname -m)-unknown-linux-musl""#,
        r#"rustup target add "$target""#,
        r#"RUSTFLAGS='-C target-feature=+crt-static' cargo build -p rustev-serve --bin rustev-serve --locked --release --target "$target" "#,
        r#"install -D -m 0555 "target/$target/release/rustev-serve" /out/rustev-serve"#,
    ] {
        assert!(build.contains(part), "{part} is not in {build}");
    }
}

#[test]
fn builder_passes_the_source_date_to_the_build() {
    // 031 3.9.3: a build argument reaches a RUN only after its ARG, and
    // mimalloc's C source embeds __DATE__ and __TIME__, which GCC takes from
    // SOURCE_DATE_EPOCH; without it the two builds differ (spec 077).
    let stages = stages();
    let arg = stages[0]
        .iter()
        .position(|i| i == "ARG SOURCE_DATE_EPOCH")
        .unwrap_or_else(|| {
            panic!(
                "the build stage declares no SOURCE_DATE_EPOCH: {:?}",
                stages[0]
            )
        });
    let build = stages[0]
        .iter()
        .position(|i| i.contains("cargo build -p rustev-serve "))
        .expect("the build of rustev-serve");
    assert!(arg < build, "SOURCE_DATE_EPOCH is declared after the build");
}

#[test]
fn builder_pins_the_musl_packages_to_exact_versions() {
    let stages = stages();
    let install = stages[0]
        .iter()
        .find(|i| i.contains("apt-get install"))
        .unwrap_or_else(|| panic!("no package install: {:?}", stages[0]));
    let packages: Vec<&str> = install
        .split("apt-get install")
        .nth(1)
        .expect("arguments")
        .split("&&")
        .next()
        .expect("the install command")
        .split_whitespace()
        .filter(|word| !word.starts_with('-'))
        .collect();
    assert!(!packages.is_empty(), "{install}");
    for package in packages {
        let (name, version) = package
            .split_once('=')
            .unwrap_or_else(|| panic!("{package} is not pinned to a version"));
        assert!(!name.is_empty() && !version.is_empty(), "{package}");
    }
    for name in ["musl-tools=", "musl-dev=", "musl="] {
        assert!(install.contains(name), "{name} is not pinned: {install}");
    }
}

/// What a binary asks of the dynamic loader: its interpreter (`PT_INTERP`)
/// and its `DT_NEEDED` entries. Reads a 64-bit little-endian ELF file, the
/// format of both image platforms.
fn dynamic_needs(elf: &[u8]) -> Result<(Option<String>, Vec<String>), String> {
    fn int(elf: &[u8], at: u64, width: usize) -> Result<u64, String> {
        let at = usize::try_from(at).map_err(|_| "offset out of range".to_string())?;
        let bytes = elf
            .get(at..at.checked_add(width).ok_or("offset out of range")?)
            .ok_or_else(|| format!("truncated at {at}"))?;
        let mut v = 0u64;
        for (i, b) in bytes.iter().enumerate() {
            v |= u64::from(*b) << (8 * i);
        }
        Ok(v)
    }
    fn c_string(elf: &[u8], at: u64) -> Result<String, String> {
        let at = usize::try_from(at).map_err(|_| "offset out of range".to_string())?;
        let rest = elf.get(at..).ok_or_else(|| format!("truncated at {at}"))?;
        let end = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or("unterminated string")?;
        Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
    if elf.get(..6) != Some(b"\x7fELF\x02\x01".as_slice()) {
        return Err("not a 64-bit little-endian ELF file".into());
    }
    let (phoff, phentsize, phnum) = (int(elf, 0x20, 8)?, int(elf, 0x36, 2)?, int(elf, 0x38, 2)?);
    let mut interp = None;
    let mut dynamic = None;
    let mut loads = Vec::new();
    for i in 0..phnum {
        let ph = phoff + i * phentsize;
        let (kind, offset, vaddr, filesz) = (
            int(elf, ph, 4)?,
            int(elf, ph + 8, 8)?,
            int(elf, ph + 16, 8)?,
            int(elf, ph + 32, 8)?,
        );
        match kind {
            1 => loads.push((vaddr, offset, filesz)),
            2 => dynamic = Some((offset, filesz)),
            3 => interp = Some(c_string(elf, offset)?),
            _ => {}
        }
    }
    let mut needed = Vec::new();
    if let Some((offset, size)) = dynamic {
        let mut entries = Vec::new();
        for at in (offset..offset + size).step_by(16) {
            let (tag, value) = (int(elf, at, 8)?, int(elf, at + 8, 8)?);
            if tag == 0 {
                break;
            }
            entries.push((tag, value));
        }
        let strtab = entries.iter().find(|(tag, _)| *tag == 5).map(|(_, v)| *v);
        for (_, name) in entries.iter().filter(|(tag, _)| *tag == 1) {
            // DT_STRTAB is an address; the PT_LOAD that maps it gives its
            // file offset. Without one the entry is still reported.
            let file = strtab.and_then(|addr| {
                loads
                    .iter()
                    .find(|(v, _, n)| (*v..v + n).contains(&addr))
                    .map(|(v, o, _)| addr - v + o + name)
            });
            needed.push(match file {
                Some(at) => c_string(elf, at)?,
                None => format!("(string {name})"),
            });
        }
    }
    Ok((interp, needed))
}

/// Spec 077 3.1.2: the image's binary has no interpreter and no `DT_NEEDED`
/// entry. `image/check.sh` copies the binary out of each built image and
/// runs this test on it through `RUSTEV_SERVE_IMAGE_BINARY`; without the
/// variable (an ordinary `cargo test`) there is no image binary to read.
#[test]
fn the_image_binary_is_static() {
    let Some(path) = std::env::var_os("RUSTEV_SERVE_IMAGE_BINARY") else {
        eprintln!("RUSTEV_SERVE_IMAGE_BINARY is unset; image/check.sh runs this test");
        return;
    };
    let elf = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let (interp, needed) = dynamic_needs(&elf).unwrap();
    assert_eq!(interp, None, "the image binary has an interpreter");
    assert!(needed.is_empty(), "the image binary needs {needed:?}");
}

/// A minimal 64-bit ELF file: the program headers given, then the bytes.
fn synthetic_elf(headers: &[(u32, u64, u64, u64)], tail: &[u8]) -> Vec<u8> {
    let mut elf = vec![0u8; 64];
    elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
    elf[0x20..0x28].copy_from_slice(&64u64.to_le_bytes());
    elf[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
    elf[0x38..0x3a].copy_from_slice(&(headers.len() as u16).to_le_bytes());
    for (kind, offset, vaddr, size) in headers {
        let mut ph = [0u8; 56];
        ph[..4].copy_from_slice(&kind.to_le_bytes());
        ph[8..16].copy_from_slice(&offset.to_le_bytes());
        ph[16..24].copy_from_slice(&vaddr.to_le_bytes());
        ph[32..40].copy_from_slice(&size.to_le_bytes());
        elf.extend_from_slice(&ph);
    }
    elf.extend_from_slice(tail);
    elf
}

#[test]
fn dynamic_needs_reports_an_interpreter_and_needed_libraries() {
    // Three headers (64 + 3 * 56 = 232): the interpreter string at 232, the
    // string table at 260 (mapped at 0x1000 + 260), the dynamic section at 280.
    let interp = b"/lib/ld-musl-x86_64.so.1\0\0\0\0";
    let strtab = b"\0libc.so\0libgcc_s.so.1\0\0";
    assert_eq!(interp.len(), 28);
    assert_eq!(strtab.len(), 24);
    let mut tail = Vec::new();
    tail.extend_from_slice(interp);
    tail.extend_from_slice(strtab);
    for (tag, value) in [(5u64, 0x1000u64 + 260), (1, 1), (1, 9), (0, 0)] {
        tail.extend_from_slice(&tag.to_le_bytes());
        tail.extend_from_slice(&value.to_le_bytes());
    }
    let elf = synthetic_elf(
        &[(3, 232, 0, 28), (1, 0, 0x1000, 348), (2, 284, 0, 64)],
        &tail,
    );
    let (interp, needed) = dynamic_needs(&elf).unwrap();
    assert_eq!(interp.as_deref(), Some("/lib/ld-musl-x86_64.so.1"));
    assert_eq!(needed, ["libc.so", "libgcc_s.so.1"]);
}

#[test]
fn dynamic_needs_accepts_a_static_file_and_refuses_other_formats() {
    let elf = synthetic_elf(&[(1, 0, 0x1000, 120)], &[]);
    assert_eq!(dynamic_needs(&elf).unwrap(), (None, Vec::new()));
    assert!(dynamic_needs(b"#!/bin/sh\n").is_err());
}

/// Spec 077, 3.1.4: the static musl build allocates with mimalloc and no
/// other build does.
#[test]
fn only_the_musl_build_takes_mimalloc_as_its_allocator() {
    let lines = |file: &str| -> Vec<String> {
        let text = read(&format!("integrations/rustev-serve/{file}"));
        text.lines().map(str::to_owned).collect()
    };
    let main = lines("src/main.rs");
    let at: Vec<usize> = (0..main.len())
        .filter(|i| main[*i].contains("global_allocator"))
        .collect();
    let [at] = at[..] else {
        panic!("one global allocator, not {at:?}");
    };
    assert_eq!(main[at - 1], r#"#[cfg(target_env = "musl")]"#);
    assert_eq!(
        main[at + 1],
        "static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;"
    );
    let manifest = lines("Cargo.toml");
    let dependency = manifest
        .iter()
        .position(|l| l.starts_with("mimalloc = "))
        .unwrap();
    assert_eq!(
        manifest[..dependency].iter().rfind(|l| l.starts_with('[')),
        Some(&r#"[target.'cfg(target_env = "musl")'.dependencies]"#.to_owned())
    );
}
