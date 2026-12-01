//! Project-scoped hot reload coordinator for code, assets, and shaders.
//!
//! Polls source, asset, and `.slang` shader directories under `project_root`
//! and dispatches rebuilds using the project's [`ExternalToolsConfig`] without
//! mutating the editor's own environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::project::project_build::{build_preview_module, compile_slang_shader, SdkLayout};
use crate::project::toolchain::{ExternalToolsConfig, ToolProbe};

/// File changes detected during a single poll tick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HotReloadBatch {
    pub code_changed: Vec<PathBuf>,
    pub assets_changed: Vec<PathBuf>,
    pub shaders_changed: Vec<PathBuf>,
}

impl HotReloadBatch {
    pub fn is_empty(&self) -> bool {
        self.code_changed.is_empty()
            && self.assets_changed.is_empty()
            && self.shaders_changed.is_empty()
    }
}

/// Tracks modification times of project code, asset, and shader files.
#[derive(Clone, Debug, Default)]
pub struct ProjectHotReloader {
    code_mtimes: BTreeMap<PathBuf, SystemTime>,
    asset_mtimes: BTreeMap<PathBuf, SystemTime>,
    shader_mtimes: BTreeMap<PathBuf, SystemTime>,
    initialized: bool,
}

impl ProjectHotReloader {
    /// Scan `project_root` and return files whose modification time advanced.
    ///
    /// The first call seeds baseline timestamps without reporting spurious changes.
    pub fn poll_changes(&mut self, config: &ExternalToolsConfig) -> HotReloadBatch {
        let mut next_code = BTreeMap::new();
        let mut next_assets = BTreeMap::new();
        let mut next_shaders = BTreeMap::new();

        collect_code_files(&config.project_root, &mut next_code);
        collect_shader_files(&config.project_root, &mut next_shaders);
        collect_asset_files(&config.project_root, &mut next_assets);

        if !self.initialized {
            self.code_mtimes = next_code;
            self.asset_mtimes = next_assets;
            self.shader_mtimes = next_shaders;
            self.initialized = true;
            return HotReloadBatch::default();
        }

        let mut batch = HotReloadBatch::default();
        if config.hot_reload_code {
            batch.code_changed = diff_mtimes(&self.code_mtimes, &next_code);
        }
        if config.hot_reload_assets {
            batch.assets_changed = diff_mtimes(&self.asset_mtimes, &next_assets);
        }
        if config.hot_reload_shaders {
            batch.shaders_changed = diff_mtimes(&self.shader_mtimes, &next_shaders);
        }

        self.code_mtimes = next_code;
        self.asset_mtimes = next_assets;
        self.shader_mtimes = next_shaders;
        batch
    }

    /// Enumerate all project files (assets, `.rs`, `.slang`) for the Assets browser.
    pub fn scan_project_assets(project_root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut map = BTreeMap::new();
        collect_code_files(project_root, &mut map);
        collect_shader_files(project_root, &mut map);
        collect_asset_files(project_root, &mut map);
        for abs in map.keys() {
            if let Ok(rel) = abs.strip_prefix(project_root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        out
    }

    /// Recompile changed `.slang` shaders with `slangc_probe` into `assets/shaders/*.spv`.
    pub fn reload_shaders(
        slangc_probe: &ToolProbe,
        project_root: &Path,
        changed: &[PathBuf],
    ) -> Result<Vec<(PathBuf, Vec<u8>)>, String> {
        let mut targets = changed.to_vec();
        if targets.is_empty() {
            let mut all = BTreeMap::new();
            collect_shader_files(project_root, &mut all);
            targets.extend(all.into_keys());
        }
        if targets.is_empty() {
            return Ok(Vec::new());
        }
        let spv_dir = project_root.join("assets/shaders");
        let mut compiled = Vec::new();
        for slang_path in targets {
            let Some(stem) = slang_path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let spv_out = spv_dir.join(format!("{stem}.spv"));
            let bytes = compile_slang_shader(slangc_probe, &slang_path, &spv_out)?;
            compiled.push((spv_out, bytes));
        }
        Ok(compiled)
    }

    /// Rebuild the hot-reloadable project `cdylib` using the configured toolchain.
    pub fn reload_code(
        toolchain: &ExternalToolsConfig,
        rustc_probe: &ToolProbe,
        slangc_probe: &ToolProbe,
        sdk: Option<&SdkLayout>,
    ) -> Result<PathBuf, String> {
        build_preview_module(toolchain, rustc_probe, slangc_probe, sdk)
    }
}

fn diff_mtimes(
    prev: &BTreeMap<PathBuf, SystemTime>,
    next: &BTreeMap<PathBuf, SystemTime>,
) -> Vec<PathBuf> {
    let mut changed = Vec::new();
    for (path, mtime) in next {
        if prev.get(path).is_none_or(|old| mtime > old) {
            changed.push(path.clone());
        }
    }
    changed
}

fn collect_code_files(root: &Path, out: &mut BTreeMap<PathBuf, SystemTime>) {
    let cargo_toml = root.join("Cargo.toml");
    if let Ok(meta) = cargo_toml.metadata() {
        if let Ok(mtime) = meta.modified() {
            out.insert(cargo_toml, mtime);
        }
    }
    collect_recursive(&root.join("src"), &["rs"], out);
}

fn collect_shader_files(root: &Path, out: &mut BTreeMap<PathBuf, SystemTime>) {
    collect_recursive(&root.join("assets/shaders"), &["slang"], out);
}

fn collect_asset_files(root: &Path, out: &mut BTreeMap<PathBuf, SystemTime>) {
    collect_recursive(
        &root.join("assets"),
        &[
            "scene.json",
            "json",
            "ini",
            "png",
            "jpg",
            "hdr",
            "glb",
            "gltf",
        ],
        out,
    );
}

fn collect_recursive(dir: &Path, exts: &[&str], out: &mut BTreeMap<PathBuf, SystemTime>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_recursive(&path, exts, out);
            continue;
        }
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if exts.iter().any(|ext| name.ends_with(&format!(".{ext}"))) {
            if let Ok(meta) = entry.metadata() {
                if let Ok(mtime) = meta.modified() {
                    out.insert(path, mtime);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_detects_modified_code_asset_and_shader_files() {
        let dir = std::env::temp_dir().join(format!("prisma_hr_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("src"));
        let _ = std::fs::create_dir_all(dir.join("assets/shaders/slang"));
        let rs_file = dir.join("src/lib.rs");
        let slang_file = dir.join("assets/shaders/slang/test.slang");
        let scene_file = dir.join("assets/main.scene.json");
        std::fs::write(&rs_file, "pub fn tick() {}").unwrap();
        std::fs::write(&slang_file, "float4 main() : SV_Target { return 1; }").unwrap();
        std::fs::write(&scene_file, "{}").unwrap();

        let cfg = ExternalToolsConfig {
            project_root: dir.clone(),
            ..Default::default()
        };
        let mut reloader = ProjectHotReloader::default();
        let initial = reloader.poll_changes(&cfg);
        assert!(initial.is_empty());

        let new_file = dir.join("src/gameplay.rs");
        std::fs::write(&new_file, "pub fn update() {}").unwrap();
        let batch = reloader.poll_changes(&cfg);
        assert_eq!(batch.code_changed, vec![new_file]);

        let scanned = ProjectHotReloader::scan_project_assets(&dir);
        assert!(scanned.iter().any(|p| p == "src/lib.rs"));
        assert!(scanned
            .iter()
            .any(|p| p == "assets/shaders/slang/test.slang"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
