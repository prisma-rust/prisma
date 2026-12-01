//! Android APK asset staging and external storage unpacking.
//!
//! APK assets are only reachable through the NDK `AAssetManager`, whereas the
//! engine's runtime asset pipeline (`PackageReader::open`, `asset_paths`,
//! `settings.ini`, relative asset paths) uses OS-level `File` I/O.
//!
//! On startup we:
//! 1. Inspect the APK `game/` payload and estimate both raw and uncompressed
//!    `.pak` disk requirements.
//! 2. Check free disk space via `android.os.StatFs`: prefer the app-specific
//!    external writable directory (`external_data_path`), falling back to
//!    `internal_data_path` if external storage is unavailable or lacks space.
//! 3. Skip files whose size and `.pak` header checksum (or content hash) match
//!    the saved `.apk_staging_stamp.json`, avoiding repeated APK decompression.
//! 4. Unpack zstd-compressed `.pak` archives into uncompressed `.pak` files on
//!    disk when space permits so runtime reads use direct OS `File` `pread`
//!    without per-asset decompression.
//! 5. Point `PRISMA_ASSET_ROOT` and `cwd` at the chosen staging root while
//!    returning `internal_data_path` for launcher `launch_config.json`.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use prism_asset::core::{AssetId, AssetType};
use prism_asset::package::{PackageBuilder, PackageReader, FLAG_COMPRESSED};
use serde::{Deserialize, Serialize};

#[cfg(target_os = "android")]
use ndk::asset::AssetManager;
#[cfg(target_os = "android")]
use prism_asset::package::PackageHeader;
#[cfg(target_os = "android")]
use std::ffi::CString;
#[cfg(target_os = "android")]
use std::io::{self, Read};
#[cfg(target_os = "android")]
use winit::platform::android::activity::AndroidApp;

/// Safety headroom kept free on the target storage volume (16 MiB).
pub const SAFETY_MARGIN_BYTES: u64 = 16 * 1024 * 1024;

const STAGING_STAMP_FILE: &str = ".apk_staging_stamp.json";

/// Disk space requirements computed from the APK `game/` tree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SpaceRequirement {
    pub raw_bytes: u64,
    pub unpacked_bytes: u64,
}

/// Selected staging destination and whether compressed `.pak` entries should
/// be materialized uncompressed on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagingChoice {
    pub root: PathBuf,
    pub is_external: bool,
    pub available_bytes: Option<u64>,
    pub unpack_compressed_paks: bool,
}

/// Per-file staging record persisted in `.apk_staging_stamp.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedEntry {
    pub apk_length: u64,
    pub pak_checksum: Option<u64>,
    pub content_hash: Option<u64>,
    pub unpacked_uncompressed: bool,
}

/// Staging manifest recording every file materialized from the APK.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagingManifest {
    pub entries: BTreeMap<String, StagedEntry>,
}

impl StagingManifest {
    fn load(path: &Path) -> Self {
        let Ok(text) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&text).unwrap_or_default()
    }

    fn save(&self, path: &Path) -> Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        let tmp = temp_sibling_path(path);
        fs::write(&tmp, json).with_context(|| format!("write {}", tmp.display()))?;
        fs::rename(&tmp, path).with_context(|| format!("commit {}", path.display()))?;
        Ok(())
    }
}

/// Choose the staging root directory based on available disk space.
///
/// Prefers `external` (app-specific external writable storage) whenever it can
/// fit the unpacked `.pak` payloads plus [`SAFETY_MARGIN_BYTES`], or at minimum
/// the raw APK assets. Falls back to `internal` otherwise.
pub fn select_staging_root(
    external: Option<(PathBuf, Option<u64>)>,
    internal: Option<(PathBuf, Option<u64>)>,
    req: SpaceRequirement,
) -> Result<StagingChoice> {
    let need_unpacked = req.unpacked_bytes.saturating_add(SAFETY_MARGIN_BYTES);
    let need_raw = req.raw_bytes.saturating_add(SAFETY_MARGIN_BYTES);

    if let Some((path, Some(avail))) = &external {
        if *avail >= need_unpacked {
            return Ok(StagingChoice {
                root: path.clone(),
                is_external: true,
                available_bytes: Some(*avail),
                unpack_compressed_paks: true,
            });
        }
        if *avail >= need_raw {
            return Ok(StagingChoice {
                root: path.clone(),
                is_external: true,
                available_bytes: Some(*avail),
                unpack_compressed_paks: false,
            });
        }
    }

    if let Some((path, Some(avail))) = &internal {
        if *avail >= need_unpacked {
            return Ok(StagingChoice {
                root: path.clone(),
                is_external: false,
                available_bytes: Some(*avail),
                unpack_compressed_paks: true,
            });
        }
        if *avail >= need_raw {
            return Ok(StagingChoice {
                root: path.clone(),
                is_external: false,
                available_bytes: Some(*avail),
                unpack_compressed_paks: false,
            });
        }
        anyhow::bail!(
            "insufficient disk space to stage APK assets: need {} bytes (+{} margin), \
             external={:?}, internal={:?}",
            req.raw_bytes,
            SAFETY_MARGIN_BYTES,
            external.as_ref().and_then(|(_, a)| *a),
            Some(*avail),
        );
    }

    if let Some((path, avail)) = external {
        return Ok(StagingChoice {
            root: path,
            is_external: true,
            available_bytes: avail,
            unpack_compressed_paks: false,
        });
    }

    if let Some((path, avail)) = internal {
        return Ok(StagingChoice {
            root: path,
            is_external: false,
            available_bytes: avail,
            unpack_compressed_paks: false,
        });
    }

    anyhow::bail!("no Android internal or external writable storage path is available")
}

/// Write a `.pak` payload atomically to `dest_path`.
///
/// When `unpack_compressed` is `true` and any asset record carries
/// `FLAG_COMPRESSED`, the archive is rebuilt with `compression_level = 0` so
/// runtime `PackageReader::open` reads uncompressed byte ranges directly via OS
/// `File` I/O. Returns `(source_header_checksum, unpacked_uncompressed)`.
pub fn materialize_pak_to_file(
    pak_bytes: &[u8],
    dest_path: &Path,
    unpack_compressed: bool,
) -> Result<(u64, bool)> {
    let reader = PackageReader::from_bytes(pak_bytes)
        .with_context(|| format!("parse .pak for {}", dest_path.display()))?;
    let source_checksum = reader.header().checksum;
    let has_compressed = reader.records().iter().any(|r| r.is_compressed());

    if let Some(parent) = dest_path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
    }

    let tmp_path = temp_sibling_path(dest_path);
    if unpack_compressed && has_compressed {
        let mut builder = PackageBuilder::new();
        builder.set_compression(0);
        for record in reader.records() {
            let data = reader
                .read_asset_record_data(record)
                .with_context(|| format!("decompress asset {:#x}", record.id))?;
            let deps: Vec<AssetId> = reader
                .dependencies(record)
                .iter()
                .copied()
                .map(AssetId::from_raw)
                .collect();
            builder.add_asset_with_flags(
                AssetId::from_raw(record.id),
                AssetType::from_u32(record.type_id),
                data,
                &deps,
                record.flags & !FLAG_COMPRESSED,
            );
        }
        builder
            .build_to_file(&tmp_path)
            .with_context(|| format!("write unpacked .pak {}", tmp_path.display()))?;
        fs::rename(&tmp_path, dest_path)
            .with_context(|| format!("commit {}", dest_path.display()))?;
        return Ok((source_checksum, true));
    }

    let mut out =
        File::create(&tmp_path).with_context(|| format!("create {}", tmp_path.display()))?;
    out.write_all(pak_bytes)
        .with_context(|| format!("write {}", tmp_path.display()))?;
    out.sync_all()
        .with_context(|| format!("sync {}", tmp_path.display()))?;
    drop(out);
    fs::rename(&tmp_path, dest_path).with_context(|| format!("commit {}", dest_path.display()))?;
    Ok((source_checksum, !has_compressed))
}

/// Whether an already-staged file on disk matches the APK asset and can be
/// reused without re-extracting from the APK.
pub fn should_skip_entry(
    existing: Option<&StagedEntry>,
    dest_path: &Path,
    apk_length: u64,
    pak_checksum: Option<u64>,
    unpack_compressed_paks: bool,
) -> bool {
    let Some(entry) = existing else {
        return false;
    };
    if !dest_path.is_file() || entry.apk_length != apk_length {
        return false;
    }
    if pak_checksum.is_some() {
        if entry.pak_checksum != pak_checksum {
            return false;
        }
        if unpack_compressed_paks && !entry.unpacked_uncompressed {
            return false;
        }
        return true;
    }
    fs::metadata(dest_path)
        .map(|meta| meta.len() == apk_length)
        .unwrap_or(false)
}

fn temp_sibling_path(path: &Path) -> PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("asset");
    path.with_file_name(format!(".{name}.tmp"))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(any(target_os = "android", test))]
fn query_available_bytes_jni(vm_ptr: *mut std::ffi::c_void, path: &Path) -> Option<u64> {
    if vm_ptr.is_null() {
        return None;
    }
    let path_str = path.to_str()?;
    let vm = unsafe { jni::JavaVM::from_raw(vm_ptr as *mut _) };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        vm.attach_current_thread(|env| -> jni::errors::Result<u64> {
            let j_path = env.new_string(path_str)?;
            let stat_fs = env.new_object(
                jni::jni_str!("android/os/StatFs"),
                jni::jni_sig!("(Ljava/lang/String;)V"),
                &[jni::objects::JValue::Object(&j_path)],
            )?;
            let avail = env
                .call_method(
                    &stat_fs,
                    jni::jni_str!("getAvailableBytes"),
                    jni::jni_sig!("()J"),
                    &[],
                )?
                .j()?;
            Ok(avail.max(0) as u64)
        })
    }));
    match result {
        Ok(Ok(bytes)) => Some(bytes),
        Ok(Err(err)) => {
            log::warn!("StatFs.getAvailableBytes({}) failed: {err}", path.display());
            None
        }
        Err(_) => {
            log::warn!("StatFs.getAvailableBytes({}) panicked", path.display());
            None
        }
    }
}

/// Stage APK `game/` assets into the app's external writable directory (when
/// disk space is sufficient, unpacking compressed `.pak` archives for direct OS
/// `File` I/O) and configure `PRISMA_ASSET_ROOT` and process cwd.
///
/// Returns the app internal data directory so callers can still read
/// launcher-written files such as `launch_config.json`.
#[cfg(target_os = "android")]
pub fn init_android_assets(android_app: &AndroidApp) -> Result<PathBuf> {
    let internal_dir = android_app
        .internal_data_path()
        .ok_or_else(|| anyhow::anyhow!("Android internal data path is unavailable"))?;
    let external_dir = android_app.external_data_path();

    let manager = android_app.asset_manager();
    let game_assets = CString::new("game").expect("static asset path is valid");
    let has_game_dir = manager.open_dir(&game_assets).is_some();

    let mut apk_entries = Vec::new();
    let mut space_req = SpaceRequirement::default();
    if has_game_dir {
        inspect_apk_dir(&manager, "game", &mut apk_entries, &mut space_req)?;
    } else {
        log::warn!("APK game/ assets directory is missing; continuing without assets");
    }

    if let Some(ext) = &external_dir {
        let _ = fs::create_dir_all(ext);
    }
    let _ = fs::create_dir_all(&internal_dir);

    let vm_ptr = android_app.vm_as_ptr();
    let ext_candidate = external_dir
        .clone()
        .map(|p| (p.clone(), query_available_bytes_jni(vm_ptr, &p)));
    let int_candidate = Some((
        internal_dir.clone(),
        query_available_bytes_jni(vm_ptr, &internal_dir),
    ));

    let choice = select_staging_root(ext_candidate, int_candidate, space_req)?;
    let assets_dir = choice.root.join("assets");
    fs::create_dir_all(&assets_dir).with_context(|| format!("create {}", assets_dir.display()))?;

    log::info!(
        "Android asset root selected: {} (external={}, avail={:?} bytes, unpack_pak={})",
        choice.root.display(),
        choice.is_external,
        choice.available_bytes,
        choice.unpack_compressed_paks,
    );

    if has_game_dir {
        let stamp_path = assets_dir.join(STAGING_STAMP_FILE);
        let prev_manifest = StagingManifest::load(&stamp_path);
        let (stats, next_manifest) = stage_entries(
            &manager,
            &apk_entries,
            &assets_dir,
            &prev_manifest,
            choice.unpack_compressed_paks,
        )?;
        next_manifest.save(&stamp_path)?;
        log::info!(
            "Android assets staged in {}: {} unpacked/copied, {} cached/skipped",
            assets_dir.display(),
            stats.copied,
            stats.skipped,
        );
    }

    std::env::set_var(prism_engine::asset_paths::ASSET_ROOT_ENV, &choice.root);
    #[expect(
        clippy::disallowed_methods,
        reason = "Android startup sets cwd to extracted assets root"
    )]
    std::env::set_current_dir(&choice.root)
        .with_context(|| format!("set cwd to {}", choice.root.display()))?;

    Ok(internal_dir)
}

#[cfg(target_os = "android")]
#[derive(Default)]
struct CopyStats {
    copied: usize,
    skipped: usize,
}

#[cfg(target_os = "android")]
struct ApkAssetEntry {
    apk_rel: String,
    asset_rel: String,
    apk_length: u64,
    pak_checksum: Option<u64>,
}

#[cfg(target_os = "android")]
fn inspect_apk_dir(
    manager: &AssetManager,
    rel: &str,
    out: &mut Vec<ApkAssetEntry>,
    req: &mut SpaceRequirement,
) -> Result<()> {
    let dir_path = cstring(rel)?;
    let mut dir = manager
        .open_dir(&dir_path)
        .ok_or_else(|| anyhow::anyhow!("open APK asset directory {rel:?}"))?;

    for name in dir.by_ref() {
        let name = name.to_string_lossy();
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            continue;
        }
        let child_rel = format!("{rel}/{name}");
        let asset_rel = child_rel
            .strip_prefix("game/")
            .unwrap_or(&child_rel)
            .to_string();
        let child_path = cstring(&child_rel)?;

        if let Some(mut asset) = manager.open(&child_path) {
            let apk_length = asset.length() as u64;
            req.raw_bytes = req.raw_bytes.saturating_add(apk_length);

            let mut pak_checksum = None;
            let mut unpacked_len = apk_length;
            if asset_rel.ends_with(".pak") && apk_length >= PackageHeader::SERIALIZED_SIZE {
                let mut hdr_buf = [0u8; PackageHeader::SERIALIZED_SIZE as usize];
                if asset.read_exact(&mut hdr_buf).is_ok() {
                    if let Ok(hdr) = PackageHeader::from_bytes(&hdr_buf) {
                        pak_checksum = Some(hdr.checksum);
                        unpacked_len =
                            apk_length.max(hdr.data_offset.saturating_add(hdr.data_size));
                    }
                }
            }
            req.unpacked_bytes = req.unpacked_bytes.saturating_add(unpacked_len);
            out.push(ApkAssetEntry {
                apk_rel: child_rel,
                asset_rel,
                apk_length,
                pak_checksum,
            });
        } else {
            inspect_apk_dir(manager, &child_rel, out, req)?;
        }
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn stage_entries(
    manager: &AssetManager,
    entries: &[ApkAssetEntry],
    assets_dir: &Path,
    prev_manifest: &StagingManifest,
    unpack_compressed_paks: bool,
) -> Result<(CopyStats, StagingManifest)> {
    let mut stats = CopyStats::default();
    let mut next_manifest = StagingManifest::default();

    for entry in entries {
        let dest = assets_dir.join(&entry.asset_rel);
        let prev = prev_manifest.entries.get(&entry.asset_rel);
        let is_small_config =
            is_settings_file(&entry.asset_rel) || entry.asset_rel.ends_with(".pak.meta.json");

        if !is_small_config
            && should_skip_entry(
                prev,
                &dest,
                entry.apk_length,
                entry.pak_checksum,
                unpack_compressed_paks,
            )
        {
            stats.skipped += 1;
            if let Some(prev_entry) = prev {
                next_manifest
                    .entries
                    .insert(entry.asset_rel.clone(), prev_entry.clone());
            }
            continue;
        }

        let child_path = cstring(&entry.apk_rel)?;
        let mut asset = manager
            .open(&child_path)
            .ok_or_else(|| anyhow::anyhow!("open APK asset {}", entry.apk_rel))?;

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        }

        if entry.asset_rel.ends_with(".pak") {
            let mut bytes = Vec::with_capacity(entry.apk_length as usize);
            asset
                .read_to_end(&mut bytes)
                .with_context(|| format!("read APK pak {}", entry.apk_rel))?;
            let (checksum, unpacked_uncompressed) =
                materialize_pak_to_file(&bytes, &dest, unpack_compressed_paks)?;
            next_manifest.entries.insert(
                entry.asset_rel.clone(),
                StagedEntry {
                    apk_length: entry.apk_length,
                    pak_checksum: Some(checksum),
                    content_hash: None,
                    unpacked_uncompressed,
                },
            );
            stats.copied += 1;
            continue;
        }

        if is_small_config {
            let mut bytes = Vec::with_capacity(entry.apk_length as usize);
            asset
                .read_to_end(&mut bytes)
                .with_context(|| format!("read APK config {}", entry.apk_rel))?;
            let hash = fnv1a_64(&bytes);
            if prev
                .is_some_and(|p| p.content_hash == Some(hash) && p.apk_length == entry.apk_length)
                && dest.is_file()
            {
                stats.skipped += 1;
                next_manifest
                    .entries
                    .insert(entry.asset_rel.clone(), prev.unwrap().clone());
                continue;
            }
            let tmp = temp_sibling_path(&dest);
            fs::write(&tmp, &bytes).with_context(|| format!("write {}", tmp.display()))?;
            fs::rename(&tmp, &dest).with_context(|| format!("commit {}", dest.display()))?;
            next_manifest.entries.insert(
                entry.asset_rel.clone(),
                StagedEntry {
                    apk_length: entry.apk_length,
                    pak_checksum: None,
                    content_hash: Some(hash),
                    unpacked_uncompressed: false,
                },
            );
            stats.copied += 1;
            continue;
        }

        let tmp = temp_sibling_path(&dest);
        let mut output = File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        io::copy(&mut asset, &mut output)
            .with_context(|| format!("copy APK asset {} to {}", entry.apk_rel, dest.display()))?;
        output
            .sync_all()
            .with_context(|| format!("sync {}", tmp.display()))?;
        drop(output);
        fs::rename(&tmp, &dest).with_context(|| format!("commit {}", dest.display()))?;
        next_manifest.entries.insert(
            entry.asset_rel.clone(),
            StagedEntry {
                apk_length: entry.apk_length,
                pak_checksum: None,
                content_hash: None,
                unpacked_uncompressed: false,
            },
        );
        stats.copied += 1;
    }

    Ok((stats, next_manifest))
}

#[cfg(target_os = "android")]
fn is_settings_file(path: &str) -> bool {
    ["settings.ini", "settings.toml"].iter().any(|name| {
        path == *name || path.ends_with(&format!("/{name}")) || path.ends_with(&format!("\\{name}"))
    })
}

#[cfg(target_os = "android")]
fn cstring(path: &str) -> Result<CString> {
    CString::new(path).with_context(|| format!("asset path contains NUL: {path:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "prism_android_assets_{name}_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn select_staging_root_prefers_external_when_space_is_sufficient() {
        let req = SpaceRequirement {
            raw_bytes: 50 * 1024 * 1024,
            unpacked_bytes: 120 * 1024 * 1024,
        };
        let choice = select_staging_root(
            Some((PathBuf::from("/ext/files"), Some(512 * 1024 * 1024))),
            Some((PathBuf::from("/int/files"), Some(256 * 1024 * 1024))),
            req,
        )
        .unwrap();
        assert!(choice.is_external);
        assert!(choice.unpack_compressed_paks);
        assert_eq!(choice.root, PathBuf::from("/ext/files"));

        let tight_ext = select_staging_root(
            Some((PathBuf::from("/ext/files"), Some(80 * 1024 * 1024))),
            Some((PathBuf::from("/int/files"), Some(256 * 1024 * 1024))),
            req,
        )
        .unwrap();
        assert!(tight_ext.is_external);
        assert!(!tight_ext.unpack_compressed_paks);

        let fallback_int = select_staging_root(
            Some((PathBuf::from("/ext/files"), Some(10 * 1024 * 1024))),
            Some((PathBuf::from("/int/files"), Some(256 * 1024 * 1024))),
            req,
        )
        .unwrap();
        assert!(!fallback_int.is_external);
        assert!(fallback_int.unpack_compressed_paks);
    }

    #[test]
    fn select_staging_root_errors_when_both_storages_lack_space() {
        let req = SpaceRequirement {
            raw_bytes: 100 * 1024 * 1024,
            unpacked_bytes: 200 * 1024 * 1024,
        };
        let err = select_staging_root(
            Some((PathBuf::from("/ext/files"), Some(10 * 1024 * 1024))),
            Some((PathBuf::from("/int/files"), Some(20 * 1024 * 1024))),
            req,
        )
        .unwrap_err();
        assert!(err.to_string().contains("insufficient disk space"));
    }

    #[test]
    fn materialize_pak_unpacks_compressed_entries_for_direct_file_io() {
        let dir = temp_dir("unpack_pak");
        let dest_pak = dir.join("assets").join("scenes.pak");

        let mut builder = PackageBuilder::new();
        builder.set_compression(3);
        let id = AssetId::from_path("scenes/main.scene.json");
        let dep = AssetId::from_path("textures/albedo.rtex");
        let payload = b"hello world ".repeat(128);
        builder.add_asset(id, AssetType::Scene, payload.clone(), &[dep]);
        let compressed_bytes = builder.build().unwrap();

        let (checksum, unpacked) =
            materialize_pak_to_file(&compressed_bytes, &dest_pak, true).unwrap();
        assert!(unpacked);

        let reader = PackageReader::open(&dest_pak).unwrap();
        assert_eq!(reader.records().len(), 1);
        assert!(!reader.records()[0].is_compressed());
        assert_eq!(
            reader.read_asset_data(id).unwrap().as_deref(),
            Some(payload.as_slice())
        );
        assert_eq!(reader.dependencies(&reader.records()[0]), &[dep.0]);

        let entry = StagedEntry {
            apk_length: compressed_bytes.len() as u64,
            pak_checksum: Some(checksum),
            content_hash: None,
            unpacked_uncompressed: true,
        };
        assert!(should_skip_entry(
            Some(&entry),
            &dest_pak,
            compressed_bytes.len() as u64,
            Some(checksum),
            true,
        ));
        assert!(!should_skip_entry(
            Some(&entry),
            &dest_pak,
            compressed_bytes.len() as u64,
            Some(checksum ^ 1),
            true,
        ));

        let mut manifest = StagingManifest::default();
        manifest.entries.insert("scenes.pak".into(), entry);
        let stamp_path = dir.join("assets").join(STAGING_STAMP_FILE);
        manifest.save(&stamp_path).unwrap();
        let reloaded = StagingManifest::load(&stamp_path);
        assert_eq!(reloaded, manifest);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn jni_statfs_helper_handles_null_vm_gracefully() {
        assert_eq!(
            query_available_bytes_jni(std::ptr::null_mut(), Path::new("/tmp")),
            None
        );
        let _ = fnv1a_64(b"settings.ini");
    }
}
