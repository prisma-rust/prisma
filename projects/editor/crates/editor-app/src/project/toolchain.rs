//! Per-project External Tools configuration (`rustc`, `slangc`, IDE) and probing.
//!
//! Configured tool paths are validated directly without falling back to `PATH`
//! and are applied exclusively to project compilation subprocesses so the
//! editor's own environment is never mutated.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const CONFIG_FILE_NAME: &str = ".prism-project.json";

/// Supported external IDE presets for opening code and shader assets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdeKind {
    #[default]
    Auto,
    VsCode,
    RustRover,
    Custom,
}

impl IdeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::VsCode => "vscode",
            Self::RustRover => "rustrover",
            Self::Custom => "custom",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Auto => "Auto Detect",
            Self::VsCode => "VS Code",
            Self::RustRover => "RustRover",
            Self::Custom => "Custom",
        }
    }

    pub fn from_str_lossy(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "vscode" | "code" => Self::VsCode,
            "rustrover" => Self::RustRover,
            "custom" => Self::Custom,
            _ => Self::Auto,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::VsCode,
            Self::VsCode => Self::RustRover,
            Self::RustRover => Self::Custom,
            Self::Custom => Self::Auto,
        }
    }
}

/// Whether a resolved tool came from an explicit project path or `PATH`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolSource {
    CustomPath,
    SystemPath,
}

/// Result of validating and querying the version of an external tool.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolProbe {
    pub executable: Option<PathBuf>,
    pub source: ToolSource,
    pub version: Option<String>,
    pub valid: bool,
    pub error: Option<String>,
}

impl ToolProbe {
    pub fn summary(&self) -> String {
        if self.valid {
            let tag = match self.source {
                ToolSource::CustomPath => "Custom",
                ToolSource::SystemPath => "PATH",
            };
            match &self.version {
                Some(v) => format!("OK [{tag}] {v}"),
                None => format!("OK [{tag}]"),
            }
        } else {
            self.error
                .clone()
                .unwrap_or_else(|| "Not found".to_string())
        }
    }
}

/// Persisted per-project toolchain, IDE, and hot-reload preferences.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalToolsConfig {
    pub project_root: PathBuf,
    pub rustc_path: String,
    pub slangc_path: String,
    pub ide_kind: IdeKind,
    pub ide_path: String,
    pub ide_args: String,
    pub hot_reload_code: bool,
    pub hot_reload_assets: bool,
    pub hot_reload_shaders: bool,
}

impl Default for ExternalToolsConfig {
    fn default() -> Self {
        Self {
            project_root: default_project_root(),
            rustc_path: String::new(),
            slangc_path: String::new(),
            ide_kind: IdeKind::Auto,
            ide_path: String::new(),
            ide_args: String::new(),
            hot_reload_code: true,
            hot_reload_assets: true,
            hot_reload_shaders: true,
        }
    }
}

impl ExternalToolsConfig {
    /// Load `.prism-project.json` from `project_root` if present, otherwise return defaults.
    pub fn load_or_default(project_root: impl Into<PathBuf>) -> Self {
        let root = project_root.into();
        let mut cfg = Self {
            project_root: root.clone(),
            ..Default::default()
        };
        let path = root.join(CONFIG_FILE_NAME);
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return cfg;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return cfg;
        };
        if let Some(s) = val.get("rustc_path").and_then(Value::as_str) {
            cfg.rustc_path = s.to_string();
        }
        if let Some(s) = val.get("slangc_path").and_then(Value::as_str) {
            cfg.slangc_path = s.to_string();
        }
        if let Some(s) = val.get("ide_kind").and_then(Value::as_str) {
            cfg.ide_kind = IdeKind::from_str_lossy(s);
        }
        if let Some(s) = val.get("ide_path").and_then(Value::as_str) {
            cfg.ide_path = s.to_string();
        }
        if let Some(s) = val.get("ide_args").and_then(Value::as_str) {
            cfg.ide_args = s.to_string();
        }
        if let Some(b) = val.get("hot_reload_code").and_then(Value::as_bool) {
            cfg.hot_reload_code = b;
        }
        if let Some(b) = val.get("hot_reload_assets").and_then(Value::as_bool) {
            cfg.hot_reload_assets = b;
        }
        if let Some(b) = val.get("hot_reload_shaders").and_then(Value::as_bool) {
            cfg.hot_reload_shaders = b;
        }
        cfg
    }

    /// Persist configuration into `<project_root>/.prism-project.json`.
    pub fn save(&self) -> std::io::Result<()> {
        let path = self.project_root.join(CONFIG_FILE_NAME);
        let doc = json!({
            "rustc_path": self.rustc_path,
            "slangc_path": self.slangc_path,
            "ide_kind": self.ide_kind.as_str(),
            "ide_path": self.ide_path,
            "ide_args": self.ide_args,
            "hot_reload_code": self.hot_reload_code,
            "hot_reload_assets": self.hot_reload_assets,
            "hot_reload_shaders": self.hot_reload_shaders,
        });
        let pretty = serde_json::to_string_pretty(&doc).map_err(std::io::Error::other)?;
        std::fs::write(path, pretty)
    }

    /// Validate `rustc` and detect its version.
    ///
    /// When `rustc_path` is non-empty, only that path is checked (`PATH` is bypassed).
    pub fn probe_rustc(&self) -> ToolProbe {
        probe_cli_tool(&self.rustc_path, "rustc", &["--version"])
    }

    /// Validate `slangc` and detect its version.
    ///
    /// When `slangc_path` is non-empty, only that path is checked (`PATH` is bypassed).
    pub fn probe_slangc(&self) -> ToolProbe {
        let probe = probe_cli_tool(&self.slangc_path, "slangc", &["-v"]);
        if probe.valid || !self.slangc_path.trim().is_empty() {
            return probe;
        }
        probe_cli_tool("", "slangc", &["--version"])
    }

    /// Validate the configured IDE executable without mutating `PATH`.
    pub fn probe_ide(&self) -> ToolProbe {
        let custom = self.ide_path.trim();
        if !custom.is_empty() {
            return validate_executable_only(Path::new(custom), ToolSource::CustomPath);
        }
        let candidates: &[&str] = match self.ide_kind {
            IdeKind::VsCode => &["code"],
            IdeKind::RustRover => &["rustrover", "rustrover.sh"],
            IdeKind::Custom => {
                return ToolProbe {
                    executable: None,
                    source: ToolSource::CustomPath,
                    version: None,
                    valid: false,
                    error: Some("Custom IDE path is empty".to_string()),
                };
            }
            IdeKind::Auto => &[
                "rustrover",
                "rustrover.sh",
                "code",
                "cursor",
                "zed",
                "clion",
            ],
        };
        for name in candidates {
            if let Some(found) = find_on_path(name) {
                return ToolProbe {
                    executable: Some(found),
                    source: ToolSource::SystemPath,
                    version: Some((*name).to_string()),
                    valid: true,
                    error: None,
                };
            }
        }
        ToolProbe {
            executable: None,
            source: ToolSource::SystemPath,
            version: None,
            valid: false,
            error: Some(format!(
                "{} not found on PATH",
                self.ide_kind.display_name()
            )),
        }
    }

    /// Environment variable overrides applied strictly to project build subprocesses.
    pub fn project_build_env(
        &self,
        rustc_probe: &ToolProbe,
        slangc_probe: &ToolProbe,
    ) -> Vec<(String, String)> {
        let mut env = Vec::new();
        if rustc_probe.valid && rustc_probe.source == ToolSource::CustomPath {
            if let Some(exe) = &rustc_probe.executable {
                env.push(("RUSTC".to_string(), exe.to_string_lossy().into_owned()));
            }
        }
        if slangc_probe.valid && slangc_probe.source == ToolSource::CustomPath {
            if let Some(exe) = &slangc_probe.executable {
                env.push(("SLANGC".to_string(), exe.to_string_lossy().into_owned()));
            }
        }
        env
    }

    /// Spawn the configured IDE pointing at `self.project_root` and `file_path`.
    pub fn launch_ide(&self, file_path: &Path, line: Option<u32>) -> Result<(), String> {
        let probe = self.probe_ide();
        let Some(exe) = probe.executable else {
            return Err(probe
                .error
                .unwrap_or_else(|| "No valid IDE executable configured".to_string()));
        };
        let resolved_file = if file_path.is_absolute() {
            file_path.to_path_buf()
        } else {
            self.project_root.join(file_path)
        };
        let args = build_ide_args(
            self.ide_kind,
            &exe,
            &self.ide_args,
            &self.project_root,
            &resolved_file,
            line,
        );
        Command::new(&exe)
            .args(&args)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("Failed to launch {}: {err}", exe.display()))
    }
}

/// Build CLI arguments for opening `file` inside `project_root` in `ide_kind`.
pub fn build_ide_args(
    ide_kind: IdeKind,
    exe: &Path,
    custom_template: &str,
    project_root: &Path,
    file: &Path,
    line: Option<u32>,
) -> Vec<String> {
    let project_s = project_root.to_string_lossy().into_owned();
    let file_s = file.to_string_lossy().into_owned();
    let line_s = line.unwrap_or(1).to_string();

    if !custom_template.trim().is_empty() {
        return custom_template
            .split_whitespace()
            .map(|tok| {
                tok.replace("{project}", &project_s)
                    .replace("{file}", &file_s)
                    .replace("{line}", &line_s)
            })
            .collect();
    }

    let exe_name = exe
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let effective_vscode = ide_kind == IdeKind::VsCode
        || (ide_kind == IdeKind::Auto
            && (exe_name.contains("code") || exe_name.contains("cursor")));
    let effective_jetbrains = ide_kind == IdeKind::RustRover
        || (ide_kind == IdeKind::Auto
            && (exe_name.contains("rustrover") || exe_name.contains("clion")));

    if effective_vscode {
        let target = match line {
            Some(l) => format!("{file_s}:{l}"),
            None => file_s,
        };
        vec![project_s, "-g".to_string(), target]
    } else if effective_jetbrains {
        let mut args = vec![project_s];
        if let Some(l) = line {
            args.push("--line".to_string());
            args.push(l.to_string());
        }
        args.push(file_s);
        args
    } else {
        vec![project_s, file_s]
    }
}

fn probe_cli_tool(custom_path: &str, default_name: &str, version_args: &[&str]) -> ToolProbe {
    let trimmed = custom_path.trim();
    if !trimmed.is_empty() {
        let path = PathBuf::from(trimmed);
        if !path.is_file() {
            return ToolProbe {
                executable: None,
                source: ToolSource::CustomPath,
                version: None,
                valid: false,
                error: Some(format!("Path does not exist: {trimmed}")),
            };
        }
        return run_version_command(&path, ToolSource::CustomPath, version_args);
    }

    let Some(found) = find_on_path(default_name) else {
        return ToolProbe {
            executable: None,
            source: ToolSource::SystemPath,
            version: None,
            valid: false,
            error: Some(format!("{default_name} not found on PATH")),
        };
    };
    run_version_command(&found, ToolSource::SystemPath, version_args)
}

fn validate_executable_only(path: &Path, source: ToolSource) -> ToolProbe {
    if !path.is_file() {
        return ToolProbe {
            executable: None,
            source,
            version: None,
            valid: false,
            error: Some(format!("Path does not exist: {}", path.display())),
        };
    }
    ToolProbe {
        executable: Some(path.to_path_buf()),
        source,
        version: path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string),
        valid: true,
        error: None,
    }
}

fn run_version_command(exe: &Path, source: ToolSource, args: &[&str]) -> ToolProbe {
    match Command::new(exe).args(args).output() {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let line = stdout
                .lines()
                .chain(stderr.lines())
                .map(str::trim)
                .find(|l| !l.is_empty())
                .map(str::to_string);
            if out.status.success() {
                ToolProbe {
                    executable: Some(exe.to_path_buf()),
                    source,
                    version: line,
                    valid: true,
                    error: None,
                }
            } else {
                ToolProbe {
                    executable: None,
                    source,
                    version: None,
                    valid: false,
                    error: line.or_else(|| Some(format!("Exited with {}", out.status))),
                }
            }
        }
        Err(err) => ToolProbe {
            executable: None,
            source,
            version: None,
            valid: false,
            error: Some(format!("Failed to execute {}: {err}", exe.display())),
        },
    }
}

fn find_on_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe_candidate = dir.join(format!("{binary}.exe"));
            if exe_candidate.is_file() {
                return Some(exe_candidate);
            }
        }
    }
    None
}

fn default_project_root() -> PathBuf {
    if let Ok(explicit) = std::env::var("PRISMA_PROJECT_DIR") {
        let p = PathBuf::from(explicit);
        if p.is_dir() {
            return p;
        }
    }
    #[expect(
        clippy::disallowed_methods,
        reason = "editor discovers project root from cwd"
    )]
    let cwd = std::env::current_dir();
    cwd.unwrap_or_else(|_| PathBuf::from("."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_custom_rustc_path_does_not_fall_back_to_path() {
        let cfg = ExternalToolsConfig {
            rustc_path: "/nonexistent/custom/rustc_bin".to_string(),
            ..Default::default()
        };
        let probe = cfg.probe_rustc();
        assert!(!probe.valid);
        assert_eq!(probe.source, ToolSource::CustomPath);
        assert!(probe.executable.is_none());
    }

    #[test]
    fn custom_rustc_env_only_applies_to_valid_custom_path() {
        let cfg = ExternalToolsConfig::default();
        let valid_custom = ToolProbe {
            executable: Some(PathBuf::from("/opt/rust/bin/rustc")),
            source: ToolSource::CustomPath,
            version: Some("rustc 1.100.0".to_string()),
            valid: true,
            error: None,
        };
        let system_slangc = ToolProbe {
            executable: Some(PathBuf::from("/usr/bin/slangc")),
            source: ToolSource::SystemPath,
            version: Some("2026.21".to_string()),
            valid: true,
            error: None,
        };
        let env = cfg.project_build_env(&valid_custom, &system_slangc);
        assert_eq!(
            env,
            vec![("RUSTC".to_string(), "/opt/rust/bin/rustc".to_string())]
        );
    }

    #[test]
    fn ide_args_format_for_vscode_and_rustrover() {
        let root = Path::new("/workspace/my_game");
        let file = Path::new("/workspace/my_game/src/lib.rs");

        let vscode_args = build_ide_args(
            IdeKind::VsCode,
            Path::new("/usr/bin/code"),
            "",
            root,
            file,
            Some(42),
        );
        assert_eq!(
            vscode_args,
            vec![
                "/workspace/my_game",
                "-g",
                "/workspace/my_game/src/lib.rs:42"
            ]
        );

        let rr_args = build_ide_args(
            IdeKind::RustRover,
            Path::new("/opt/rustrover/bin/rustrover"),
            "",
            root,
            file,
            Some(42),
        );
        assert_eq!(
            rr_args,
            vec![
                "/workspace/my_game",
                "--line",
                "42",
                "/workspace/my_game/src/lib.rs"
            ]
        );
    }

    #[test]
    fn config_roundtrips_via_json_file() {
        let dir =
            std::env::temp_dir().join(format!("prisma_toolchain_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let cfg = ExternalToolsConfig {
            project_root: dir.clone(),
            rustc_path: "/custom/rustc".to_string(),
            slangc_path: "/custom/slangc".to_string(),
            ide_kind: IdeKind::RustRover,
            ide_path: "/custom/rustrover".to_string(),
            ide_args: "{project} {file}".to_string(),
            hot_reload_code: false,
            hot_reload_assets: true,
            hot_reload_shaders: false,
        };
        cfg.save().expect("save config");
        let loaded = ExternalToolsConfig::load_or_default(&dir);
        assert_eq!(loaded, cfg);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
