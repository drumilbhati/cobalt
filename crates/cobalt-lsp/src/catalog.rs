//! Language identification, file-extension mapping, and local LSP server
//! binary discovery (`PATH`, env overrides, and `~/.cobalt/lsp.json`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageSpec {
    /// Canonical LSP `languageId` (e.g., `"rust"`, `"cpp"`, `"typescript"`).
    pub language_id: &'static str,
    /// Shared server family key so e.g. `c`/`cpp` share `clangd` and
    /// `typescript`/`javascript`/`tsx` share one TS server per workspace.
    pub server_family: &'static str,
    /// Ordered candidate `(program, args)` specs searched on `PATH`.
    pub candidates: &'static [(&'static str, &'static [&'static str])],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedLspCommand {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub display_name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
struct LspOverridesFile {
    #[serde(default)]
    servers: HashMap<String, Vec<String>>,
}

/// Maps a file path (relative or absolute) to its [`LanguageSpec`].
pub fn language_spec_for_path(path: &Path) -> Option<LanguageSpec> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    match ext.as_str() {
        "rs" => Some(LanguageSpec {
            language_id: "rust",
            server_family: "rust",
            candidates: &[("rust-analyzer", &[])],
        }),
        "py" | "pyi" => Some(LanguageSpec {
            language_id: "python",
            server_family: "python",
            candidates: &[
                ("basedpyright-langserver", &["--stdio"]),
                ("pyright-langserver", &["--stdio"]),
                ("pylsp", &[]),
            ],
        }),
        "go" => Some(LanguageSpec {
            language_id: "go",
            server_family: "go",
            candidates: &[("gopls", &[])],
        }),
        "ts" => Some(LanguageSpec {
            language_id: "typescript",
            server_family: "typescript",
            candidates: &[
                ("vtsls", &["--stdio"]),
                ("typescript-language-server", &["--stdio"]),
            ],
        }),
        "tsx" => Some(LanguageSpec {
            language_id: "typescriptreact",
            server_family: "typescript",
            candidates: &[
                ("vtsls", &["--stdio"]),
                ("typescript-language-server", &["--stdio"]),
            ],
        }),
        "js" | "mjs" | "cjs" => Some(LanguageSpec {
            language_id: "javascript",
            server_family: "typescript",
            candidates: &[
                ("vtsls", &["--stdio"]),
                ("typescript-language-server", &["--stdio"]),
            ],
        }),
        "jsx" => Some(LanguageSpec {
            language_id: "javascriptreact",
            server_family: "typescript",
            candidates: &[
                ("vtsls", &["--stdio"]),
                ("typescript-language-server", &["--stdio"]),
            ],
        }),
        "c" | "h" => Some(LanguageSpec {
            language_id: "c",
            server_family: "cpp",
            candidates: &[("clangd", &[])],
        }),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => Some(LanguageSpec {
            language_id: "cpp",
            server_family: "cpp",
            candidates: &[("clangd", &[])],
        }),
        "java" => Some(LanguageSpec {
            language_id: "java",
            server_family: "java",
            candidates: &[("jdtls", &[])],
        }),
        "cs" => Some(LanguageSpec {
            language_id: "csharp",
            server_family: "csharp",
            candidates: &[("csharp-ls", &[]), ("OmniSharp", &["-lsp"])],
        }),
        "kt" | "kts" => Some(LanguageSpec {
            language_id: "kotlin",
            server_family: "kotlin",
            candidates: &[("kotlin-language-server", &[])],
        }),
        "swift" => Some(LanguageSpec {
            language_id: "swift",
            server_family: "swift",
            candidates: &[("sourcekit-lsp", &[])],
        }),
        "rb" => Some(LanguageSpec {
            language_id: "ruby",
            server_family: "ruby",
            candidates: &[("ruby-lsp", &[]), ("solargraph", &["stdio"])],
        }),
        "php" => Some(LanguageSpec {
            language_id: "php",
            server_family: "php",
            candidates: &[("intelephense", &["--stdio"])],
        }),
        "yaml" | "yml" => Some(LanguageSpec {
            language_id: "yaml",
            server_family: "yaml",
            candidates: &[("yaml-language-server", &["--stdio"])],
        }),
        "sh" | "bash" => Some(LanguageSpec {
            language_id: "shellscript",
            server_family: "bash",
            candidates: &[("bash-language-server", &["start"])],
        }),
        "zig" => Some(LanguageSpec {
            language_id: "zig",
            server_family: "zig",
            candidates: &[("zls", &[])],
        }),
        _ => None,
    }
}

/// Resolves the language server command for `spec` from:
/// 1. `COBALT_LSP_<FAMILY>` env var (e.g. `COBALT_LSP_PYTHON="pylsp"`)
/// 2. `~/.cobalt/lsp.json` (`{ "servers": { "python": ["pylsp"] } }`)
/// 3. Candidate binaries on `PATH` (including `~/.cargo/bin`).
pub fn resolve_server_command(spec: &LanguageSpec) -> Option<ResolvedLspCommand> {
    let env_key = format!("COBALT_LSP_{}", spec.server_family.to_ascii_uppercase());
    if let Ok(raw) = std::env::var(&env_key) {
        let tokens: Vec<String> = raw.split_whitespace().map(ToString::to_string).collect();
        if let Some((prog, rest)) = tokens.split_first() {
            if let Some(resolved) = find_executable(prog) {
                return Some(ResolvedLspCommand {
                    display_name: prog.clone(),
                    program: resolved,
                    args: rest.to_vec(),
                });
            }
        }
    }

    if let Some(overrides) = load_user_overrides() {
        if let Some(tokens) = overrides.servers.get(spec.server_family) {
            if let Some((prog, rest)) = tokens.split_first() {
                if let Some(resolved) = find_executable(prog) {
                    return Some(ResolvedLspCommand {
                        display_name: prog.clone(),
                        program: resolved,
                        args: rest.to_vec(),
                    });
                }
            }
        }
    }

    for (prog, args) in spec.candidates {
        if let Some(resolved) = find_executable(prog) {
            return Some(ResolvedLspCommand {
                display_name: (*prog).to_string(),
                program: resolved,
                args: args.iter().map(|s| (*s).to_string()).collect(),
            });
        }
    }

    None
}

/// Helpful install hint when no local binary is found for a server family.
pub fn missing_server_hint(server_family: &str) -> &'static str {
    match server_family {
        "rust" => "rustup component add rust-analyzer",
        "python" => "uv tool install basedpyright (or pip install basedpyright)",
        "go" => "go install golang.org/x/tools/gopls@latest",
        "typescript" => "npm i -g typescript-language-server typescript",
        "cpp" => "install clangd (LLVM / Xcode Command Line Tools)",
        "java" => "brew install jdtls",
        "csharp" => "dotnet tool install -g csharp-ls",
        "kotlin" => "brew install kotlin-language-server",
        "swift" => "included with Xcode / Swift toolchain (sourcekit-lsp)",
        "ruby" => "gem install ruby-lsp",
        "php" => "npm i -g intelephense",
        _ => "install a compatible LSP server on PATH",
    }
}

fn load_user_overrides() -> Option<LspOverridesFile> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    let path = PathBuf::from(home).join(".cobalt").join("lsp.json");
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn find_executable(program: &str) -> Option<PathBuf> {
    let direct = Path::new(program);
    if direct.components().count() > 1 && is_executable_file(direct) {
        return Some(direct.to_path_buf());
    }

    let mut search_dirs: Vec<PathBuf> = Vec::new();
    if let Some(path_var) = std::env::var_os("PATH") {
        search_dirs.extend(std::env::split_paths(&path_var));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        search_dirs.push(home.join(".local").join("bin"));
        search_dirs.push(home.join(".cargo").join("bin"));
        search_dirs.push(home.join("go").join("bin"));
    }
    #[cfg(target_os = "macos")]
    {
        search_dirs.push(PathBuf::from("/opt/homebrew/bin"));
        search_dirs.push(PathBuf::from("/usr/local/bin"));
    }

    for dir in search_dirs {
        let candidate = dir.join(program);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
        #[cfg(windows)]
        {
            let exe = dir.join(format!("{program}.exe"));
            if is_executable_file(&exe) {
                return Some(exe);
            }
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_popular_languages_to_expected_families() {
        assert_eq!(
            language_spec_for_path(Path::new("main.cpp"))
                .unwrap()
                .language_id,
            "cpp"
        );
        assert_eq!(
            language_spec_for_path(Path::new("Main.java"))
                .unwrap()
                .language_id,
            "java"
        );
        assert_eq!(
            language_spec_for_path(Path::new("app.ts"))
                .unwrap()
                .server_family,
            "typescript"
        );
        assert_eq!(
            language_spec_for_path(Path::new("app.js"))
                .unwrap()
                .server_family,
            "typescript"
        );
        assert_eq!(
            language_spec_for_path(Path::new("worker.py"))
                .unwrap()
                .server_family,
            "python"
        );
        assert_eq!(
            language_spec_for_path(Path::new("lib.rs"))
                .unwrap()
                .server_family,
            "rust"
        );
        assert_eq!(
            language_spec_for_path(Path::new("main.go"))
                .unwrap()
                .server_family,
            "go"
        );
        assert!(language_spec_for_path(Path::new("README.md")).is_none());
    }
}
