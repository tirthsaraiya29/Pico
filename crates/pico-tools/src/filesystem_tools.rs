use async_trait::async_trait;
use pico_core::error::{PicoError, Result};
use pico_core::traits::{PermissionTier, Tool};
use pico_security::PathSandbox;
use serde_json::json;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

const MAX_READ_BYTES: usize = 256 * 1024;
const MAX_READ_LINES: usize = 2000;
const MAX_WRITE_BYTES: usize = 2 * 1024 * 1024;
const MAX_SEARCH_VISITED: usize = 5000;
const MAX_SEARCH_MATCHES: usize = 50;

/// Tool to read file contents within sandbox boundaries with streaming byte/line caps.
pub struct ReadFileTool {
    sandbox: Arc<PathSandbox>,
}

impl ReadFileTool {
    pub fn new(sandbox: Arc<PathSandbox>) -> Self {
        Self { sandbox }
    }
}

#[async_trait]
impl Tool for ReadFileTool {
    fn name(&self) -> &str {
        "read_file"
    }

    fn description(&self) -> &str {
        "Reads textual contents of a specified file within allowed workspace directories."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to read",
                    "maxLength": 4096
                },
                "max_lines": {
                    "type": "integer",
                    "description": "Maximum number of lines to read (default 500, max 2000)",
                    "minimum": 1,
                    "maximum": 2000
                }
            },
            "required": ["path"],
            "additionalProperties": false
        })
    }

    fn permission_tier(&self) -> PermissionTier {
        PermissionTier::ReadOnly
    }

    async fn execute(&self, arguments: serde_json::Value) -> Result<serde_json::Value> {
        let path_str = arguments
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| PicoError::ToolExecution {
                tool: self.name().into(),
                message: "Missing 'path' argument".into(),
            })?;

        let max_lines = (arguments
            .get("max_lines")
            .and_then(|v| v.as_u64())
            .unwrap_or(500) as usize)
            .clamp(1, MAX_READ_LINES);

        let safe_path = self.sandbox.validate_path(path_str)?;
        if std::fs::symlink_metadata(&safe_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(PicoError::Security(format!(
                "Refusing to read symbolic link '{}'",
                safe_path.display()
            )));
        }

        // Bound the read itself, not just the final response: read_line() can allocate
        // an arbitrarily large buffer for a single newline-free input line.
        let file = std::fs::File::open(&safe_path).map_err(|e| PicoError::ToolExecution {
            tool: self.name().into(),
            message: format!("Failed to open file {}: {}", safe_path.display(), e),
        })?;
        let mut bytes = Vec::with_capacity(MAX_READ_BYTES + 1);
        file.take((MAX_READ_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| PicoError::ToolExecution {
                tool: self.name().into(),
                message: format!("Failed reading file {}: {}", safe_path.display(), e),
            })?;

        let byte_truncated = bytes.len() > MAX_READ_BYTES;
        bytes.truncate(MAX_READ_BYTES);
        let bytes_read = bytes.len();
        let text = String::from_utf8_lossy(&bytes);
        let mut collected_lines = Vec::with_capacity(max_lines.min(128));
        let mut line_iter = text.split_inclusive('\n');
        for line in line_iter.by_ref().take(max_lines) {
            collected_lines.push(line.trim_end_matches(['\r', '\n']).to_string());
        }
        let line_truncated = line_iter.next().is_some();
        let truncated = byte_truncated || line_truncated;

        Ok(json!({
            "path": safe_path.display().to_string(),
            "content": collected_lines.join("\n"),
            "lines_read": collected_lines.len(),
            "bytes_read": bytes_read,
            "truncated": truncated
        }))
    }
}

/// Tool to write file contents within sandbox boundaries with size and symlink TOCTOU guards.
pub struct WriteFileTool {
    sandbox: Arc<PathSandbox>,
}

impl WriteFileTool {
    pub fn new(sandbox: Arc<PathSandbox>) -> Self {
        Self { sandbox }
    }
}

#[async_trait]
impl Tool for WriteFileTool {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> &str {
        "Writes content to a file in an allowed directory. Requires user confirmation."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the file to create or overwrite",
                    "maxLength": 4096
                },
                "content": {
                    "type": "string",
                    "description": "Textual content to write"
                }
            },
            "required": ["path", "content"],
            "additionalProperties": false
        })
    }

    fn permission_tier(&self) -> PermissionTier {
        PermissionTier::ConfirmationRequired
    }

    async fn execute(&self, arguments: serde_json::Value) -> Result<serde_json::Value> {
        let path_str = arguments
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| PicoError::ToolExecution {
                tool: self.name().into(),
                message: "Missing 'path' argument".into(),
            })?;

        let content = arguments
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| PicoError::ToolExecution {
                tool: self.name().into(),
                message: "Missing 'content' argument".into(),
            })?;

        if content.len() > MAX_WRITE_BYTES {
            return Err(PicoError::Security(format!(
                "Write payload ({} bytes) exceeds 2 MB safety limit",
                content.len()
            )));
        }

        let safe_path = self.sandbox.validate_path(path_str)?;

        if let Some(parent) = safe_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| PicoError::ToolExecution {
                tool: self.name().into(),
                message: format!("Failed to create parent directory: {}", e),
            })?;
        }

        // Re-validate after parent directory creation to prevent symlink swap races.
        let verified_path = self.sandbox.validate_path(&safe_path)?;
        if std::fs::symlink_metadata(&verified_path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            return Err(PicoError::Security(format!(
                "Refusing to overwrite symbolic link '{}'",
                verified_path.display()
            )));
        }

        std::fs::write(&verified_path, content).map_err(|e| PicoError::ToolExecution {
            tool: self.name().into(),
            message: format!("Failed to write file {}: {}", verified_path.display(), e),
        })?;

        Ok(json!({
            "path": verified_path.display().to_string(),
            "bytes_written": content.len(),
            "status": "success"
        }))
    }
}

/// Tool to search files matching pattern safely without traversing symlinks/junctions.
pub struct SearchFilesTool {
    sandbox: Arc<PathSandbox>,
}

impl SearchFilesTool {
    pub fn new(sandbox: Arc<PathSandbox>) -> Self {
        Self { sandbox }
    }
}

#[async_trait]
impl Tool for SearchFilesTool {
    fn name(&self) -> &str {
        "search_files"
    }

    fn description(&self) -> &str {
        "Searches for files matching a pattern in allowed directories."
    }

    fn parameters_schema(&self) -> serde_json::Value {
        json!({
            "type": "object",
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "File substring or extension to match (e.g. '.rs', 'config')",
                    "minLength": 1,
                    "maxLength": 256
                },
                "directory": {
                    "type": "string",
                    "description": "Directory to search within (defaults to current workspace)",
                    "maxLength": 4096
                },
                "exclude_dirs": {
                    "type": "array",
                    "items": { "type": "string", "maxLength": 255 },
                    "maxItems": 64,
                    "description": "Additional directory names to exclude from traversal"
                }
            },
            "required": ["pattern"],
            "additionalProperties": false
        })
    }

    fn permission_tier(&self) -> PermissionTier {
        PermissionTier::ReadOnly
    }

    async fn execute(&self, arguments: serde_json::Value) -> Result<serde_json::Value> {
        let pattern = arguments
            .get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| PicoError::ToolExecution {
                tool: self.name().into(),
                message: "Missing 'pattern' argument".into(),
            })?;

        let dir_str = arguments
            .get("directory")
            .and_then(|v| v.as_str())
            .unwrap_or(".");

        let mut excluded: Vec<String> = [
            "target",
            ".git",
            "node_modules",
            ".venv",
            "venv",
            "__pycache__",
            "models",
            ".mypy_cache",
            ".pytest_cache",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        if let Some(arr) = arguments.get("exclude_dirs").and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let trimmed = s.trim();
                    if !trimmed.is_empty() {
                        excluded.push(trimmed.to_string());
                    }
                }
            }
        }

        let safe_dir = self.sandbox.validate_path(dir_str)?;
        let mut matches = Vec::new();
        let mut visited = 0usize;
        let pattern_lower = pattern.to_lowercase();

        fn walk(
            sandbox: &PathSandbox,
            dir: &Path,
            pattern: &str,
            excluded: &[String],
            matches: &mut Vec<String>,
            visited: &mut usize,
            depth: usize,
        ) {
            if depth > 5 || matches.len() >= MAX_SEARCH_MATCHES || *visited >= MAX_SEARCH_VISITED {
                return;
            }
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if *visited >= MAX_SEARCH_VISITED || matches.len() >= MAX_SEARCH_MATCHES {
                        break;
                    }
                    *visited += 1;
                    // Check lstat/reparse attributes before ever following directories.
                    let Ok(ft) = entry.file_type() else {
                        continue;
                    };
                    if ft.is_symlink() {
                        continue;
                    }
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();
                    if excluded.iter().any(|ex| ex.eq_ignore_ascii_case(&name)) {
                        continue;
                    }
                    if name.to_lowercase().contains(pattern) {
                        if let Ok(valid) = sandbox.validate_path(&path) {
                            matches.push(valid.display().to_string());
                        }
                    }
                    if ft.is_dir() && sandbox.validate_path(&path).is_ok() {
                        walk(
                            sandbox,
                            &path,
                            pattern,
                            excluded,
                            matches,
                            visited,
                            depth + 1,
                        );
                    }
                }
            }
        }

        walk(
            &self.sandbox,
            &safe_dir,
            &pattern_lower,
            &excluded,
            &mut matches,
            &mut visited,
            0,
        );

        Ok(json!({
            "pattern": pattern,
            "root": safe_dir.display().to_string(),
            "matches": matches,
            "count": matches.len(),
            "visited_entries": visited
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_read_file_streaming_respects_max_lines_and_blocks_sensitive() {
        let root =
            std::env::temp_dir().join(format!("pico_fs_test_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        let big = root.join("large.txt");
        let lines: String = (0..100).map(|i| format!("line-{}\n", i)).collect();
        std::fs::write(&big, lines).unwrap();

        let sandbox = Arc::new(PathSandbox::new(vec![root.clone()], vec![]));
        let reader = ReadFileTool::new(sandbox.clone());
        let res = reader
            .execute(json!({ "path": big.to_str().unwrap(), "max_lines": 5 }))
            .await
            .unwrap();
        assert_eq!(res["lines_read"], 5);
        assert_eq!(res["truncated"], true);

        let env_path = root.join(".env");
        assert!(reader
            .execute(json!({ "path": env_path.to_str().unwrap() }))
            .await
            .is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn test_search_files_skips_venv_pycache_and_custom_excludes() {
        let root =
            std::env::temp_dir().join(format!("pico_search_ex_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join(".venv")).unwrap();
        std::fs::create_dir_all(root.join("__pycache__")).unwrap();
        std::fs::create_dir_all(root.join("custom_skip")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join(".venv/secret.py"), "x").unwrap();
        std::fs::write(root.join("__pycache__/mod.pyc"), "x").unwrap();
        std::fs::write(root.join("custom_skip/target.txt"), "x").unwrap();
        std::fs::write(root.join("src/target.txt"), "x").unwrap();

        let sandbox = Arc::new(PathSandbox::new(vec![root.clone()], vec![]));
        let search = SearchFilesTool::new(sandbox);
        let res = search
            .execute(json!({
                "pattern": "t",
                "directory": root.to_str().unwrap(),
                "exclude_dirs": ["custom_skip"]
            }))
            .await
            .unwrap();
        let matches = res["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert!(matches[0].as_str().unwrap().contains("src"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn read_file_bounds_a_single_unterminated_line() {
        let root = std::env::temp_dir().join(format!(
            "pico_fs_long_line_{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let large = root.join("long-line.txt");
        std::fs::write(&large, vec![b'x'; MAX_READ_BYTES + 4096]).unwrap();

        let sandbox = Arc::new(PathSandbox::new(vec![root.clone()], vec![]));
        let reader = ReadFileTool::new(sandbox);
        let result = reader
            .execute(json!({ "path": large.to_str().unwrap(), "max_lines": 10 }))
            .await
            .unwrap();

        assert_eq!(result["bytes_read"], MAX_READ_BYTES);
        assert_eq!(result["lines_read"], 1);
        assert_eq!(result["truncated"], true);
        assert_eq!(result["content"].as_str().unwrap().len(), MAX_READ_BYTES);

        let _ = std::fs::remove_dir_all(&root);
    }
}
