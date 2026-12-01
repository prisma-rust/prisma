//! Source-free Engine SDK discovery and isolated project compilation.
//!
//! When distributed as `editor + sdk + standalone project` (without engine
//! source code), [`SdkLayout`] locates precompiled `.rlib` artifacts in
//! `sdk/sdk-manifest.json` and passes them via child-process `RUSTFLAGS` /
//! `RUSTC` without mutating the editor process environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

use crate::project::toolchain::{ExternalToolsConfig, ToolProbe, ToolSource};

const SDK_MANIFEST_FILE: &str = "sdk-manifest.json";

/// Precompiled engine SDK descriptor shipped alongside the editor binary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdkManifest {
    pub rustc_version: String,
    pub target: String,
    pub deps_dir: String,
    pub externs: BTreeMap<String, String>,
}

impl SdkManifest {
    pub fn from_json_str(raw: &str) -> Result<Self, String> {
        let val: Value =
            serde_json::from_str(raw).map_err(|e| format!("Invalid {SDK_MANIFEST_FILE}: {e}"))?;
        let rustc_version = val
            .get("rustc_version")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let target = val
            .get("target")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let deps_dir = val
            .get("deps_dir")
            .and_then(Value::as_str)
            .unwrap_or("deps")
            .to_string();
        let mut externs = BTreeMap::new();
        if let Some(obj) = val.get("externs").and_then(Value::as_object) {
            for (k, v) in obj {
                if let Some(p) = v.as_str() {
                    externs.insert(k.clone(), p.to_string());
                }
            }
        }
        Ok(Self {
            rustc_version,
            target,
            deps_dir,
            externs,
        })
    }

    pub fn to_json_pretty(&self) -> Result<String, String> {
        let doc = json!({
            "rustc_version": self.rustc_version,
            "target": self.target,
            "deps_dir": self.deps_dir,
            "externs": self.externs,
        });
        serde_json::to_string_pretty(&doc).map_err(|e| e.to_string())
    }
}

/// Discovered engine SDK directory next to the editor binary or via `PRISMA_SDK_DIR`.
#[derive(Clone, Debug)]
pub struct SdkLayout {
    pub root: PathBuf,
    pub manifest: SdkManifest,
}

impl SdkLayout {
    /// Locate an Engine SDK bundle if present.
    pub fn discover() -> Option<Self> {
        if let Ok(explicit) = std::env::var("PRISMA_SDK_DIR") {
            let p = PathBuf::from(explicit);
            if let Some(layout) = Self::load_from_dir(&p) {
                return Some(layout);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                for candidate in [dir.join("sdk"), dir.join("../sdk")] {
                    if let Some(layout) = Self::load_from_dir(&candidate) {
                        return Some(layout);
                    }
                }
            }
        }
        None
    }

    /// Load an SDK bundle from an explicit directory.
    pub fn load_from_dir(dir: &Path) -> Option<Self> {
        let manifest_path = dir.join(SDK_MANIFEST_FILE);
        let raw = std::fs::read_to_string(manifest_path).ok()?;
        let manifest = SdkManifest::from_json_str(&raw).ok()?;
        Some(Self {
            root: dir.to_path_buf(),
            manifest,
        })
    }

    /// Build `CARGO_ENCODED_RUSTFLAGS` arguments pointing `rustc` at precompiled SDK `.rlib`s.
    pub fn encoded_rustflags(&self) -> String {
        let mut flags = Vec::new();
        let deps = self.root.join(&self.manifest.deps_dir);
        flags.push("-L".to_string());
        flags.push(format!("dependency={}", deps.display()));
        for (crate_name, rel_rlib) in &self.manifest.externs {
            let abs = self.root.join(rel_rlib);
            flags.push("--extern".to_string());
            flags.push(format!("{crate_name}={}", abs.display()));
        }
        flags.join("\x1f")
    }

    /// Write `<project_root>/.cargo/config.toml` so IDEs (`rust-analyzer` / RustRover)
    /// and `cargo build` resolve engine crates against the precompiled SDK without engine source.
    pub fn sync_project_cargo_config(
        &self,
        project_root: &Path,
        rustc_probe: &ToolProbe,
    ) -> std::io::Result<()> {
        let cargo_dir = project_root.join(".cargo");
        std::fs::create_dir_all(&cargo_dir)?;
        let mut lines = Vec::new();
        lines.push("[build]".to_string());
        if rustc_probe.valid && rustc_probe.source == ToolSource::CustomPath {
            if let Some(exe) = &rustc_probe.executable {
                let escaped = exe.to_string_lossy().replace('\\', "\\\\");
                lines.push(format!("rustc = \"{escaped}\""));
            }
        }
        let deps = self
            .root
            .join(&self.manifest.deps_dir)
            .to_string_lossy()
            .replace('\\', "\\\\");
        let mut rustflags = vec!["\"-L\"".to_string(), format!("\"dependency={deps}\"")];
        for (crate_name, rel_rlib) in &self.manifest.externs {
            let abs = self
                .root
                .join(rel_rlib)
                .to_string_lossy()
                .replace('\\', "\\\\");
            rustflags.push("\"--extern\"".to_string());
            rustflags.push(format!("\"{crate_name}={abs}\""));
        }
        lines.push(format!("rustflags = [{}]", rustflags.join(", ")));
        std::fs::write(cargo_dir.join("config.toml"), lines.join("\n"))
    }
}

/// Package precompiled engine `.rlib`s from `target_profile_dir` into `sdk_out_dir`.
pub fn export_sdk_bundle(
    target_profile_dir: &Path,
    sdk_out_dir: &Path,
    target_triple: &str,
    rustc_version: &str,
) -> Result<SdkManifest, String> {
    let deps_src = target_profile_dir.join("deps");
    let deps_dst = sdk_out_dir.join("deps");
    std::fs::create_dir_all(&deps_dst).map_err(|e| format!("create sdk deps dir: {e}"))?;

    let mut externs = BTreeMap::new();
    let engine_crates = [
        "prism_app",
        "prism_engine",
        "prism_game_api",
        "prism_project_api",
        "prism_scene",
        "prism_ini",
        "prism_ecs",
        "prism_reflect",
    ];

    if deps_src.is_dir() {
        let entries = std::fs::read_dir(&deps_src).map_err(|e| format!("read deps dir: {e}"))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.ends_with(".rlib")
                || name.ends_with(".rmeta")
                || name.ends_with(".so")
                || name.ends_with(".a")
            {
                let dst = deps_dst.join(name);
                let _ = std::fs::copy(&path, &dst);
                if name.starts_with("lib") && name.ends_with(".rlib") {
                    for crate_name in engine_crates {
                        let prefix = format!("lib{crate_name}-");
                        if name.starts_with(&prefix) {
                            externs.insert(crate_name.to_string(), format!("deps/{name}"));
                        }
                    }
                }
            }
        }
    }

    let manifest = SdkManifest {
        rustc_version: rustc_version.to_string(),
        target: target_triple.to_string(),
        deps_dir: "deps".to_string(),
        externs,
    };
    let json = manifest.to_json_pretty()?;
    std::fs::write(sdk_out_dir.join(SDK_MANIFEST_FILE), json)
        .map_err(|e| format!("write {SDK_MANIFEST_FILE}: {e}"))?;
    Ok(manifest)
}

/// Build the standalone project binary in `toolchain.project_root`.
pub fn build_project_binary(
    toolchain: &ExternalToolsConfig,
    rustc_probe: &ToolProbe,
    slangc_probe: &ToolProbe,
    sdk: Option<&SdkLayout>,
) -> Result<String, String> {
    if !toolchain.rustc_path.trim().is_empty() && !rustc_probe.valid {
        return Err(rustc_probe
            .error
            .clone()
            .unwrap_or_else(|| "Configured rustc path is invalid".to_string()));
    }
    if !toolchain.project_root.join("Cargo.toml").is_file() {
        return Err(format!(
            "No Cargo.toml found in {}",
            toolchain.project_root.display()
        ));
    }

    let mut cmd = Command::new("cargo");
    cmd.current_dir(&toolchain.project_root)
        .args(["build", "--release"]);
    for (k, v) in toolchain.project_build_env(rustc_probe, slangc_probe) {
        cmd.env(k, v);
    }
    if let Some(layout) = sdk {
        cmd.env("CARGO_ENCODED_RUSTFLAGS", layout.encoded_rustflags());
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to launch cargo build: {e}"))?;
    if out.status.success() {
        Ok(format!(
            "Project binary built in {}",
            toolchain.project_root.display()
        ))
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail = stderr.lines().rev().take(6).collect::<Vec<_>>();
        Err(tail.into_iter().rev().collect::<Vec<_>>().join(" | "))
    }
}

/// Build the hot-reloadable `preview-module` cdylib for `toolchain.project_root`.
pub fn build_preview_module(
    toolchain: &ExternalToolsConfig,
    rustc_probe: &ToolProbe,
    slangc_probe: &ToolProbe,
    sdk: Option<&SdkLayout>,
) -> Result<PathBuf, String> {
    if !toolchain.rustc_path.trim().is_empty() && !rustc_probe.valid {
        return Err(rustc_probe
            .error
            .clone()
            .unwrap_or_else(|| "Configured rustc path is invalid".to_string()));
    }
    let mut cmd = Command::new("cargo");
    cmd.current_dir(&toolchain.project_root).args([
        "rustc",
        "--lib",
        "--no-default-features",
        "--features",
        "preview-module",
        "--",
        "--crate-type",
        "cdylib",
    ]);
    for (k, v) in toolchain.project_build_env(rustc_probe, slangc_probe) {
        cmd.env(k, v);
    }
    if let Some(layout) = sdk {
        cmd.env("CARGO_ENCODED_RUSTFLAGS", layout.encoded_rustflags());
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed to build preview module: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail = stderr.lines().rev().take(6).collect::<Vec<_>>();
        return Err(tail.into_iter().rev().collect::<Vec<_>>().join(" | "));
    }
    find_latest_cdylib(&toolchain.project_root.join("target/debug")).ok_or_else(|| {
        "Preview module compiled, but no cdylib (.so/.dll/.dylib) was found in target/debug"
            .to_string()
    })
}

/// Compile a `.slang` shader file to SPIR-V using the resolved `slangc` executable.
pub fn compile_slang_shader(
    slangc_probe: &ToolProbe,
    slang_file: &Path,
    spv_out: &Path,
) -> Result<Vec<u8>, String> {
    let Some(exe) = &slangc_probe.executable else {
        return Err(slangc_probe
            .error
            .clone()
            .unwrap_or_else(|| "No valid slangc executable configured".to_string()));
    };
    if let Some(parent) = spv_out.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let out = Command::new(exe)
        .arg(slang_file)
        .args([
            "-target",
            "spirv",
            "-profile",
            "spirv_1_4",
            "-emit-spirv-directly",
            "-o",
        ])
        .arg(spv_out)
        .output()
        .map_err(|e| format!("Failed to run {}: {e}", exe.display()))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(stderr.trim().to_string());
    }
    std::fs::read(spv_out).map_err(|e| format!("Failed to read compiled SPIR-V: {e}"))
}

fn find_latest_cdylib(dir: &Path) -> Option<PathBuf> {
    let ext = if cfg!(target_os = "windows") {
        "dll"
    } else if cfg!(target_os = "macos") {
        "dylib"
    } else {
        "so"
    };
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) == Some(ext) {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    if best.as_ref().is_none_or(|(t, _)| mtime > *t) {
                        best = Some((mtime, p));
                    }
                }
            }
        }
    }
    best.map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdk_manifest_roundtrip_and_rustflags() {
        let mut externs = BTreeMap::new();
        externs.insert(
            "prism_app".to_string(),
            "deps/libprism_app-123.rlib".to_string(),
        );
        externs.insert(
            "prism_engine".to_string(),
            "deps/libprism_engine-456.rlib".to_string(),
        );
        let manifest = SdkManifest {
            rustc_version: "rustc 1.100.0".to_string(),
            target: "x86_64-unknown-linux-gnu".to_string(),
            deps_dir: "deps".to_string(),
            externs,
        };
        let raw = manifest.to_json_pretty().unwrap();
        let parsed = SdkManifest::from_json_str(&raw).unwrap();
        assert_eq!(parsed, manifest);

        let dir = std::env::temp_dir().join(format!("prisma_sdk_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("deps"));
        std::fs::write(dir.join(SDK_MANIFEST_FILE), raw).unwrap();
        let layout = SdkLayout::load_from_dir(&dir).expect("sdk layout loads");
        let flags = layout.encoded_rustflags();
        assert!(flags.contains("--extern\x1fprism_app="));
        assert!(flags.contains("-L\x1fdependency="));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sync_project_cargo_config_writes_custom_rustc_and_sdk_externs() {
        let dir =
            std::env::temp_dir().join(format!("prisma_cargo_cfg_test_{}", std::process::id()));
        let sdk_dir = dir.join("sdk");
        let proj_dir = dir.join("proj");
        let _ = std::fs::create_dir_all(sdk_dir.join("deps"));
        let _ = std::fs::create_dir_all(&proj_dir);
        let mut externs = BTreeMap::new();
        externs.insert(
            "prism_app".to_string(),
            "deps/libprism_app.rlib".to_string(),
        );
        let layout = SdkLayout {
            root: sdk_dir,
            manifest: SdkManifest {
                rustc_version: "1.100.0".to_string(),
                target: "aarch64-unknown-linux-gnu".to_string(),
                deps_dir: "deps".to_string(),
                externs,
            },
        };
        let rustc_probe = ToolProbe {
            executable: Some(PathBuf::from("/opt/custom/bin/rustc")),
            source: ToolSource::CustomPath,
            version: Some("rustc 1.100.0".to_string()),
            valid: true,
            error: None,
        };
        layout
            .sync_project_cargo_config(&proj_dir, &rustc_probe)
            .unwrap();
        let written = std::fs::read_to_string(proj_dir.join(".cargo/config.toml")).unwrap();
        assert!(written.contains("rustc = \"/opt/custom/bin/rustc\""));
        assert!(written.contains("prism_app="));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
