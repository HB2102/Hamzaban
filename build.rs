//! Build script: passes the app's display name/repo URL to the code and embeds the Windows
//! resources (icons, application manifest, version info).
//!
//! The resources are written by this script itself, so building needs no resource compiler
//! (`rc.exe` / `windres`) and no extra crate:
//! - MSVC toolchain: a `.res` file, which `link.exe` accepts directly.
//! - GNU toolchain: a COFF object with a `.rsrc` section, which `ld` merges into the exe.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;
const LANG_EN_US: u16 = 0x0409;

/// Icon groups: (resource id, file). The ids are used by `src/tray.rs`; id 1 is the app icon
/// that Explorer shows for the exe.
const ICONS: &[(u16, &str)] = &[
    (1, "assets/hamzaban.ico"),
    (2, "assets/tray-dark.ico"),
    (3, "assets/tray-dark-paused.ico"),
    (4, "assets/tray-light.ico"),
    (5, "assets/tray-light-paused.ico"),
];

struct Resource {
    kind: u16,
    id: u16,
    data: Vec<u8>,
}

fn main() {
    let manifest = fs::read_to_string("Cargo.toml").expect("read Cargo.toml");
    let meta = |key: &str| {
        manifest
            .lines()
            .find_map(|l| {
                l.trim().strip_prefix(key)?.trim().strip_prefix('=')?.trim().strip_prefix('"')?.strip_suffix('"').map(str::to_owned)
            })
            .unwrap_or_else(|| panic!("{key} missing in [package.metadata.app]"))
    };
    let name = meta("display_name");
    println!("cargo:rustc-env=APP_DISPLAY_NAME={name}");
    println!("cargo:rustc-env=APP_REPO_URL={}", meta("repo_url"));
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let mut resources = Vec::new();
    let mut next_image_id = 1u16;
    for &(group_id, file) in ICONS {
        println!("cargo:rerun-if-changed={file}");
        let bytes = fs::read(file).unwrap_or_else(|e| panic!("read {file}: {e}"));
        add_icon_group(&mut resources, group_id, &bytes, &mut next_image_id, file);
    }
    resources.push(Resource { kind: RT_MANIFEST, id: 1, data: app_manifest(&name).into_bytes() });
    resources.push(Resource { kind: RT_VERSION, id: 1, data: version_info(&name) });

    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let msvc = env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    let path = if msvc {
        let path = out.join("resources.res");
        fs::write(&path, res_file(&resources)).unwrap();
        // The manifest is embedded above; stop link.exe from generating its own.
        println!("cargo:rustc-link-arg-bins=/MANIFEST:NO");
        path
    } else {
        let path = out.join("resources.o");
        let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap();
        fs::write(&path, coff_object(&resources, &arch)).unwrap();
        path
    };
    println!("cargo:rustc-link-arg-bins={}", path_arg(&path));
}

fn path_arg(path: &Path) -> String {
    path.to_str().expect("OUT_DIR is not valid UTF-8").to_owned()
}

// ---------------------------------------------------------------------------------------------
// Icons
// ---------------------------------------------------------------------------------------------

/// Splits an .ico file into one RT_ICON per image plus the RT_GROUP_ICON directory.
fn add_icon_group(resources: &mut Vec<Resource>, group_id: u16, ico: &[u8], next_id: &mut u16, file: &str) {
    let u16_at = |o: usize| u16::from_le_bytes([ico[o], ico[o + 1]]);
    let u32_at = |o: usize| u32::from_le_bytes([ico[o], ico[o + 1], ico[o + 2], ico[o + 3]]);
    assert!(ico.len() >= 6 && u16_at(0) == 0 && u16_at(2) == 1, "{file}: not an .ico file");
    let count = u16_at(4) as usize;

    let mut group = Vec::new();
    group.extend_from_slice(&0u16.to_le_bytes());
    group.extend_from_slice(&1u16.to_le_bytes());
    group.extend_from_slice(&(count as u16).to_le_bytes());
    for i in 0..count {
        let e = 6 + i * 16;
        assert!(ico.len() >= e + 16, "{file}: truncated directory");
        let size = u32_at(e + 8) as usize;
        let offset = u32_at(e + 12) as usize;
        assert!(ico.len() >= offset + size, "{file}: truncated image");
        let id = *next_id;
        *next_id += 1;
        // GRPICONDIRENTRY: the ICONDIRENTRY's first 12 bytes, then a 16-bit resource id.
        group.extend_from_slice(&ico[e..e + 12]);
        group.extend_from_slice(&id.to_le_bytes());
        resources.push(Resource { kind: RT_ICON, id, data: ico[offset..offset + size].to_vec() });
    }
    resources.push(Resource { kind: RT_GROUP_ICON, id: group_id, data: group });
}

// ---------------------------------------------------------------------------------------------
// Manifest and version info
// ---------------------------------------------------------------------------------------------

fn app_manifest(name: &str) -> String {
    let identity: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '.').collect();
    let version = format!("{}.0", env::var("CARGO_PKG_VERSION").unwrap().split('-').next().unwrap());
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="{identity}" version="{version}" processorArchitecture="*"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
        processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#
    )
}

fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
}

fn pad4(v: &mut Vec<u8>) {
    while v.len() % 4 != 0 {
        v.push(0);
    }
}

/// One node of the VS_VERSIONINFO tree: header, key, value, children (all 32-bit aligned).
fn version_node(key: &str, value: &[u8], text: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut v = vec![0u8; 6];
    v.extend(utf16z(key));
    pad4(&mut v);
    v.extend_from_slice(value);
    for child in children {
        pad4(&mut v);
        v.extend_from_slice(child);
    }
    let len = v.len() as u16;
    let value_len = if text { (value.len() / 2) as u16 } else { value.len() as u16 };
    v[0..2].copy_from_slice(&len.to_le_bytes());
    v[2..4].copy_from_slice(&value_len.to_le_bytes());
    v[4..6].copy_from_slice(&(text as u16).to_le_bytes());
    v
}

fn version_info(name: &str) -> Vec<u8> {
    let part = |k: &str| env::var(k).unwrap().parse::<u32>().unwrap_or(0);
    let (major, minor, patch) = (part("CARGO_PKG_VERSION_MAJOR"), part("CARGO_PKG_VERSION_MINOR"), part("CARGO_PKG_VERSION_PATCH"));
    let ms = (major << 16) | minor;
    let ls = patch << 16;

    let mut fixed = Vec::new();
    for x in [
        0xFEEF04BDu32, // signature
        0x0001_0000,   // structure version
        ms,
        ls, // file version
        ms,
        ls,         // product version
        0x3F,       // flags mask
        0,          // flags
        0x0004_0004, // VOS_NT_WINDOWS32
        1,          // VFT_APP
        0,
        0,
        0, // subtype, date
    ] {
        fixed.extend_from_slice(&x.to_le_bytes());
    }

    let version = env::var("CARGO_PKG_VERSION").unwrap();
    let pkg = env::var("CARGO_PKG_NAME").unwrap();
    let exe = format!("{pkg}.exe");
    let description = env::var("CARGO_PKG_DESCRIPTION").unwrap_or_default();
    let strings: Vec<Vec<u8>> = [
        ("CompanyName", name),
        ("FileDescription", if description.is_empty() { name } else { description.as_str() }),
        ("FileVersion", version.as_str()),
        ("InternalName", pkg.as_str()),
        ("LegalCopyright", "MIT License"),
        ("OriginalFilename", exe.as_str()),
        ("ProductName", name),
        ("ProductVersion", version.as_str()),
    ]
    .iter()
    .map(|(k, v)| version_node(k, &utf16z(v), true, &[]))
    .collect();

    let table = version_node("040904B0", &[], true, &strings);
    let string_info = version_node("StringFileInfo", &[], true, &[table]);
    let mut translation = Vec::new();
    translation.extend_from_slice(&LANG_EN_US.to_le_bytes());
    translation.extend_from_slice(&1200u16.to_le_bytes()); // Unicode
    let var = version_node("Translation", &translation, false, &[]);
    let var_info = version_node("VarFileInfo", &[], true, &[var]);
    version_node("VS_VERSION_INFO", &fixed, false, &[string_info, var_info])
}

// ---------------------------------------------------------------------------------------------
// Output formats
// ---------------------------------------------------------------------------------------------

/// A `.res` file (what `rc.exe` produces): a list of resources, each with a 32-byte header.
fn res_file(resources: &[Resource]) -> Vec<u8> {
    let mut out = Vec::new();
    let entry = |out: &mut Vec<u8>, kind: u16, id: u16, lang: u16, flags: u16, data: &[u8]| {
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&32u32.to_le_bytes()); // header size
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&0xFFFFu16.to_le_bytes());
        out.extend_from_slice(&id.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // data version
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&lang.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // version
        out.extend_from_slice(&0u32.to_le_bytes()); // characteristics
        out.extend_from_slice(data);
        pad4(out);
    };
    entry(&mut out, 0, 0, 0, 0, &[]); // the empty first entry that marks a 32-bit .res file
    for r in resources {
        entry(&mut out, r.kind, r.id, LANG_EN_US, 0x1030, &r.data);
    }
    out
}

/// A COFF object holding a single `.rsrc` section laid out like the final PE resource section
/// (directory tree, data entries, data). Data entries hold RVAs, so each gets a relocation.
fn coff_object(resources: &[Resource], arch: &str) -> Vec<u8> {
    let (machine, reloc_type): (u16, u16) = match arch {
        "x86_64" => (0x8664, 3),  // IMAGE_REL_AMD64_ADDR32NB
        "x86" => (0x014C, 7),     // IMAGE_REL_I386_DIR32NB
        "aarch64" => (0xAA64, 2), // IMAGE_REL_ARM64_ADDR32NB
        other => panic!("unsupported target architecture for resources: {other}"),
    };

    // Group by type, then id (both sorted ascending, as the loader's binary search expects).
    let mut sorted: Vec<&Resource> = resources.iter().collect();
    sorted.sort_by_key(|r| (r.kind, r.id));
    let mut types: Vec<(u16, Vec<&Resource>)> = Vec::new();
    for r in sorted {
        match types.last_mut() {
            Some((k, list)) if *k == r.kind => list.push(r),
            _ => types.push((r.kind, vec![r])),
        }
    }

    // Layout: root dir, type dirs, name dirs (one language each), data entries, data.
    const DIR: usize = 16;
    const ENTRY: usize = 8;
    let root_size = DIR + ENTRY * types.len();
    let type_dirs_size: usize = types.iter().map(|(_, l)| DIR + ENTRY * l.len()).sum();
    let name_dirs_size = resources.len() * (DIR + ENTRY);
    let data_entries_at = root_size + type_dirs_size + name_dirs_size;
    let data_at = data_entries_at + 16 * resources.len();

    let mut sec = Vec::new();
    let mut relocs = Vec::new();
    let dir_header = |sec: &mut Vec<u8>, ids: usize| {
        sec.extend_from_slice(&[0u8; 12]); // characteristics, timestamp, version
        sec.extend_from_slice(&0u16.to_le_bytes()); // named entries
        sec.extend_from_slice(&(ids as u16).to_le_bytes());
    };
    let dir_entry = |sec: &mut Vec<u8>, id: u32, offset: usize, subdir: bool| {
        sec.extend_from_slice(&id.to_le_bytes());
        let off = offset as u32 | if subdir { 0x8000_0000 } else { 0 };
        sec.extend_from_slice(&off.to_le_bytes());
    };

    // Root directory.
    dir_header(&mut sec, types.len());
    let mut type_dir_at = root_size;
    for (kind, list) in &types {
        dir_entry(&mut sec, *kind as u32, type_dir_at, true);
        type_dir_at += DIR + ENTRY * list.len();
    }
    // Type directories.
    let mut name_dir_at = root_size + type_dirs_size;
    for (_, list) in &types {
        dir_header(&mut sec, list.len());
        for r in list {
            dir_entry(&mut sec, r.id as u32, name_dir_at, true);
            name_dir_at += DIR + ENTRY;
        }
    }
    // Name directories, each with one language entry pointing at a data entry.
    let ordered: Vec<&Resource> = types.iter().flat_map(|(_, l)| l.iter().copied()).collect();
    for (i, _) in ordered.iter().enumerate() {
        dir_header(&mut sec, 1);
        dir_entry(&mut sec, LANG_EN_US as u32, data_entries_at + 16 * i, false);
    }
    // Data entries; data is 8-byte aligned.
    let mut at = data_at;
    let mut offsets = Vec::new();
    for r in &ordered {
        offsets.push(at);
        relocs.push(sec.len() as u32);
        sec.extend_from_slice(&(at as u32).to_le_bytes()); // RVA, fixed up by the linker
        sec.extend_from_slice(&(r.data.len() as u32).to_le_bytes());
        sec.extend_from_slice(&0u32.to_le_bytes()); // code page
        sec.extend_from_slice(&0u32.to_le_bytes()); // reserved
        at = (at + r.data.len() + 7) & !7;
    }
    for (r, off) in ordered.iter().zip(offsets) {
        sec.resize(off, 0);
        sec.extend_from_slice(&r.data);
    }
    pad4(&mut sec);

    // File: header, section header, section data, relocations, symbol table, string table.
    let raw_at = 20 + 40;
    let relocs_at = raw_at + sec.len();
    let symbols_at = relocs_at + 10 * relocs.len();
    let mut out = Vec::new();
    out.extend_from_slice(&machine.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // sections
    out.extend_from_slice(&0u32.to_le_bytes()); // timestamp
    out.extend_from_slice(&(symbols_at as u32).to_le_bytes());
    out.extend_from_slice(&1u32.to_le_bytes()); // symbols
    out.extend_from_slice(&0u16.to_le_bytes()); // optional header size
    out.extend_from_slice(&0u16.to_le_bytes()); // characteristics

    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes()); // virtual size
    out.extend_from_slice(&0u32.to_le_bytes()); // virtual address
    out.extend_from_slice(&(sec.len() as u32).to_le_bytes());
    out.extend_from_slice(&(raw_at as u32).to_le_bytes());
    out.extend_from_slice(&(relocs_at as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes()); // line numbers
    out.extend_from_slice(&(relocs.len() as u16).to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    // IMAGE_SCN_CNT_INITIALIZED_DATA | IMAGE_SCN_ALIGN_8BYTES | IMAGE_SCN_MEM_READ
    out.extend_from_slice(&0x4040_0040u32.to_le_bytes());

    out.extend_from_slice(&sec);
    for r in &relocs {
        out.extend_from_slice(&r.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // symbol 0: the section itself
        out.extend_from_slice(&reloc_type.to_le_bytes());
    }
    out.extend_from_slice(b".rsrc\0\0\0");
    out.extend_from_slice(&0u32.to_le_bytes()); // value
    out.extend_from_slice(&1u16.to_le_bytes()); // section number
    out.extend_from_slice(&0u16.to_le_bytes()); // type
    out.push(3); // IMAGE_SYM_CLASS_STATIC
    out.push(0); // aux symbols
    out.extend_from_slice(&4u32.to_le_bytes()); // empty string table
    out
}
