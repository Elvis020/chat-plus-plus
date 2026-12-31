//! Synchronous shadow verifier for fast post-edit feedback.
//! Detects a project's fast type/compile check (`cargo check`, `tsc --noEmit`, `go vet`),
//! runs it with a bounded timeout, strips passing/noisy lines, and produces a compact
//! <=200-token repair prompt with optional AST symbol context.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const CHECK_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_CAPTURE_BYTES: usize = 64 * 1024;
const MAX_FAILING_LINES: usize = 15;
const MAX_REPAIR_PROMPT_BYTES: usize = 800; // ~200 tokens
const MAX_FILE_READ_BYTES: u64 = 512 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShadowVerifyStatus {
    Passed,
    Failed {
        error_count: usize,
        summary: String,
        repair_prompt: String,
    },
    /// No applicable compiler/linter/UI oracle exists for this repo or touched files.
    NoOracle,
    /// The oracle itself failed to run (missing binary, spawn error, or lock timeout).
    InfraFault {
        summary: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadowVerifyResult {
    pub root: PathBuf,
    pub check_name: String,
    pub status: ShadowVerifyStatus,
    pub duration_ms: u64,
}

const CARGO_ARGS: &[&str] = &["check", "--offline", "--quiet"];
const CARGO_TAURI_ARGS: &[&str] = &[
    "check",
    "--offline",
    "--quiet",
    "--manifest-path",
    "src-tauri/Cargo.toml",
];
const LOCAL_TSC_ARGS: &[&str] = &["--noEmit"];
const TSC_ARGS: &[&str] = &["--no-install", "tsc", "--noEmit"];
const GO_ARGS: &[&str] = &["vet", "./..."];

/// Detect the fastest non-destructive project check command for `root`.
/// Prefers local `./node_modules/.bin/tsc` directly over `npx` to avoid ~400ms wrapper startup.
pub fn detect_fast_check_command(
    root: &Path,
) -> Option<(&'static str, &'static [&'static str])> {
    if root.join("Cargo.toml").is_file() {
        return Some(("cargo", CARGO_ARGS));
    }
    if root.join("src-tauri/Cargo.toml").is_file() {
        return Some(("cargo", CARGO_TAURI_ARGS));
    }
    if root.join("tsconfig.json").is_file() {
        if root.join("node_modules/.bin/tsc").is_file() {
            return Some(("./node_modules/.bin/tsc", LOCAL_TSC_ARGS));
        }
        return Some(("npx", TSC_ARGS));
    }
    if root.join("go.mod").is_file() {
        return Some(("go", GO_ARGS));
    }
    None
}

/// Detect lightweight per-file syntax checks when a repo has no project-level
/// compiler manifest (covers Python and vanilla JS/MJS repos).
fn touched_syntax_checks(
    root: &Path,
    touched_files: &[PathBuf],
) -> Vec<(&'static str, Vec<String>)> {
    let mut py_files = Vec::new();
    let mut js_files = Vec::new();
    for path in touched_files {
        let abs = if path.is_absolute() {
            path.clone()
        } else {
            root.join(path)
        };
        if !abs.is_file() {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .unwrap_or(path.as_path())
            .to_string_lossy()
            .replace('\\', "/");
        match abs.extension().and_then(|e| e.to_str()) {
            Some("py") if py_files.len() < 12 => py_files.push(rel),
            Some("js" | "mjs" | "cjs") if js_files.len() < 8 => js_files.push(rel),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if !py_files.is_empty() {
        let mut args = vec!["-m".to_string(), "py_compile".to_string()];
        args.extend(py_files);
        out.push(("python3", args));
    }
    for file in js_files {
        out.push(("node", vec!["--check".to_string(), file]));
    }
    out
}

/// Compute a 2-char base64url content hash for a trimmed line (`#HL1` anchor).
fn line_hash_2(line: &str) -> [char; 2] {
    const ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut h: u64 = 0xcbf29ce484222325;
    for b in line.trim().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    [
        ALPHABET[((h >> 6) & 63) as usize] as char,
        ALPHABET[(h & 63) as usize] as char,
    ]
}

fn format_diag_tuple(line: &str) -> String {
    let trimmed = line.trim();
    if let Some((file, line_no)) = has_file_line_ref(trimmed) {
        let code = if let Some(idx) = trimmed.find('[')
            && let Some(end) = trimmed[idx + 1..].find(']')
        {
            &trimmed[idx + 1..idx + 1 + end]
        } else {
            "err"
        };
        serde_json::json!({
            "f": file,
            "l": line_no,
            "c": code,
            "m": trimmed,
        })
        .to_string()
    } else {
        serde_json::json!({
            "c": "diag",
            "m": trimmed,
        })
        .to_string()
    }
}

fn hash_slice_lines(snippet: &str) -> String {
    snippet
        .lines()
        .map(|raw| {
            if let Some((num, rest)) = raw.split_once(": ")
                && num.chars().all(|c| c.is_ascii_digit())
            {
                let h = line_hash_2(rest);
                format!("{num}#{}{}|{rest}", h[0], h[1])
            } else {
                raw.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn spawn_capped_reader<R: Read + Send + 'static>(
    mut reader: R,
    tx: mpsc::SyncSender<Vec<u8>>,
) {
    thread::spawn(move || {
        let mut total = 0usize;
        let mut chunk = [0u8; 4096];
        loop {
            match reader.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let remaining = MAX_CAPTURE_BYTES.saturating_sub(total);
                    if remaining == 0 {
                        break;
                    }
                    let take = n.min(remaining);
                    total += take;
                    if tx.send(chunk[..take].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
}

fn drain_capped(rx: &mpsc::Receiver<Vec<u8>>, wait_for_eof: Duration) -> String {
    let mut buf = Vec::with_capacity(4096);
    let deadline = Instant::now() + wait_for_eof;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            while let Ok(chunk) = rx.try_recv() {
                let left = MAX_CAPTURE_BYTES.saturating_sub(buf.len());
                if left == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..chunk.len().min(left)]);
            }
            break;
        }
        match rx.recv_timeout(remaining) {
            Ok(chunk) => {
                let left = MAX_CAPTURE_BYTES.saturating_sub(buf.len());
                if left > 0 {
                    buf.extend_from_slice(&chunk[..chunk.len().min(left)]);
                }
                if buf.len() >= MAX_CAPTURE_BYTES {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) | Err(mpsc::RecvTimeoutError::Timeout) => {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn terminate_and_reap(child: &mut std::process::Child, pid: u32) {
    crate::dev_server::terminate_pid_group(pid);
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => return,
            Ok(None) => {
                if Instant::now() >= deadline {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
    crate::dev_server::kill_pid_group(pid);
    let _ = child.kill();
    let _ = child.wait();
}

/// Build an effective `PATH` for shadow-verifier subprocesses.
/// Dock-launched macOS apps start with a bare `/usr/bin:/bin:/usr/sbin:/sbin` PATH
/// that omits `~/.cargo/bin`, Homebrew, and version-manager shims, so prefer the
/// user's login-shell PATH, preserve the process PATH, and append standard tool dirs.
fn verifier_path(
    shell_path: Option<&str>,
    process_path: Option<&str>,
    home: Option<&std::ffi::OsStr>,
) -> Option<String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    };

    for raw in [shell_path, process_path].into_iter().flatten() {
        for dir in std::env::split_paths(raw) {
            push_unique(dir);
        }
    }

    if let Some(home) = home {
        let home = PathBuf::from(home);
        push_unique(home.join(".cargo/bin"));
        push_unique(home.join(".local/bin"));
    }
    for fallback in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/local/go/bin"] {
        push_unique(PathBuf::from(fallback));
    }

    let joined = std::env::join_paths(dirs).ok()?;
    let text = joined.to_string_lossy().into_owned();
    (!text.is_empty()).then_some(text)
}

/// Resolve a verifier executable before spawning so macOS `posix_spawn` does not
/// search only the parent's bare GUI `PATH` (and relative repo shims like
/// `./node_modules/.bin/tsc` resolve against `root` rather than the parent cwd).
fn resolve_verifier_program(root: &Path, cmd: &str, effective_path: Option<&str>) -> PathBuf {
    if cmd.contains('/') {
        let p = Path::new(cmd);
        if p.is_relative() {
            let abs_root = if root.is_absolute() {
                root.to_path_buf()
            } else {
                std::env::current_dir()
                    .map(|cwd| cwd.join(root))
                    .unwrap_or_else(|_| root.to_path_buf())
            };
            return abs_root.join(p);
        }
        return p.to_path_buf();
    }
    crate::lsp::which(cmd, effective_path).unwrap_or_else(|| PathBuf::from(cmd))
}

fn run_command_bounded(
    root: &Path,
    cmd: &str,
    args: &[&str],
) -> Result<(bool, String), String> {
    let shell = crate::agent::shell_path();
    let proc_path = std::env::var("PATH").ok();
    let home = std::env::var_os("HOME");
    let effective_path = verifier_path(shell.as_deref(), proc_path.as_deref(), home.as_deref());
    run_command_bounded_with_path(root, cmd, args, effective_path.as_deref())
}

fn run_command_bounded_with_path(
    root: &Path,
    cmd: &str,
    args: &[&str],
    effective_path: Option<&str>,
) -> Result<(bool, String), String> {
    let program = resolve_verifier_program(root, cmd, effective_path);
    let mut command = Command::new(&program);
    command
        .args(args)
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(path) = effective_path {
        command.env("PATH", path);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    let mut child = command
        .spawn()
        .map_err(|e| format!("failed to spawn {cmd}: {e}"))?;
    let pid = child.id();

    let (out_tx, out_rx) = mpsc::sync_channel(64);
    let (err_tx, err_rx) = mpsc::sync_channel(64);
    if let Some(stdout) = child.stdout.take() {
        spawn_capped_reader(stdout, out_tx);
    } else {
        drop(out_tx);
    }
    if let Some(stderr) = child.stderr.take() {
        spawn_capped_reader(stderr, err_tx);
    } else {
        drop(err_tx);
    }

    let start = Instant::now();
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if start.elapsed() >= CHECK_TIMEOUT {
                    timed_out = true;
                    terminate_and_reap(&mut child, pid);
                    break None;
                }
                thread::sleep(Duration::from_millis(25));
            }
            Err(e) => {
                terminate_and_reap(&mut child, pid);
                return Err(format!("wait failed for {cmd}: {e}"));
            }
        }
    };

    let stdout = drain_capped(&out_rx, Duration::from_millis(50));
    let stderr = drain_capped(&err_rx, Duration::from_millis(50));

    let mut combined = String::new();
    if !stderr.trim().is_empty() {
        combined.push_str(&stderr);
    }
    if !stdout.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(&stdout);
    }

    if timed_out {
        return Err(format!(
            "{cmd} timed out after {}s\n{combined}",
            CHECK_TIMEOUT.as_secs()
        ));
    }

    let success = status.is_some_and(|s| s.success());
    Ok((success, combined))
}

fn is_noisy_or_passing_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return true;
    }
    const NOISE_PREFIXES: &[&str] = &[
        "Compiling ",
        "Checking ",
        "Finished ",
        "Downloading ",
        "Downloaded ",
        "Updating ",
        "Fresh ",
        "Blocking waiting for file lock",
        "Running ",
        "warning:",
        "ok ",
        "PASS",
        "=== RUN",
        "--- PASS",
        "| ",
        "|",
        "= note:",
        "= help:",
    ];
    if NOISE_PREFIXES.iter().any(|p| trimmed.starts_with(p)) {
        return true;
    }
    if trimmed.chars().all(|c| c == '|' || c == '^' || c == '-' || c == '~' || c == ' ') {
        return true;
    }
    false
}

fn is_error_line(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.contains("error")
        || lower.contains("panic")
        || lower.contains("fatal")
        || lower.contains("failed")
        || lower.starts_with("fail ")
        || lower.starts_with("--> ")
        || has_file_line_ref(trimmed).is_some()
}

fn extract_failing_lines(raw_output: &str, command_failed: bool) -> Vec<String> {
    let mut kept = Vec::new();
    for line in raw_output.lines() {
        let trimmed = line.trim();
        if is_noisy_or_passing_line(trimmed) {
            continue;
        }
        if is_error_line(trimmed) {
            kept.push(trimmed.to_string());
            if kept.len() >= MAX_FAILING_LINES {
                break;
            }
        }
    }
    if kept.is_empty() && command_failed {
        for line in raw_output.lines().rev() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !is_noisy_or_passing_line(trimmed) {
                kept.push(trimmed.to_string());
                if kept.len() >= MAX_FAILING_LINES {
                    break;
                }
            }
        }
        kept.reverse();
    }
    kept
}

fn has_file_line_ref(line: &str) -> Option<(String, usize)> {
    // Handle `--> path/to/file.rs:42:5`, `path/to/file.go:42:5: ...`, `path/to/file.ts(42,5): ...`
    let cleaned = line.trim().strip_prefix("--> ").unwrap_or(line.trim());
    for token in cleaned.split_whitespace() {
        let candidate = token.trim_matches(|c: char| matches!(c, '`' | '\'' | '"' | ',' | ';'));
        // Format: file(line,col)
        if let Some((path, rest)) = candidate.split_once('(')
            && let Some(line_str) = rest.split([',', ')']).next()
            && let Ok(line_no) = line_str.parse::<usize>()
            && (path.contains('/') || path.contains('.'))
            && line_no > 0
        {
            return Some((path.to_string(), line_no));
        }
        // Format: file:line[:col][:] or file:Lline[:]
        let parts: Vec<&str> = candidate.split(':').collect();
        if parts.len() >= 2 {
            let path = parts[0];
            let line_str = parts[1].strip_prefix('L').unwrap_or(parts[1]);
            if (path.contains('/') || path.contains('.'))
                && let Ok(line_no) = line_str.parse::<usize>()
                && line_no > 0
            {
                return Some((path.to_string(), line_no));
            }
        }
    }
    None
}

fn infer_symbol_near_line(code: &str, target_line_1based: usize) -> Option<String> {
    let lines: Vec<&str> = code.lines().collect();
    if lines.is_empty() {
        return None;
    }
    let idx = target_line_1based.saturating_sub(1).min(lines.len() - 1);
    let search_start = idx.saturating_sub(30);
    for i in (search_start..=idx).rev() {
        let trimmed = lines[i].trim();
        for kw in ["fn ", "struct ", "enum ", "impl ", "def ", "function ", "func ", "class "] {
            if let Some(pos) = trimmed.find(kw) {
                let after = trimmed[pos + kw.len()..].trim_start();
                let ident: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                if ident.len() >= 2 {
                    return Some(ident);
                }
            }
        }
    }
    None
}

fn ast_context_for_failures(
    root: &Path,
    failing_lines: &[String],
    _touched_files: &[PathBuf],
) -> Option<String> {
    let Ok(canon_root) = fs::canonicalize(root) else {
        return None;
    };
    for line in failing_lines {
        let Some((raw_path, line_no)) = has_file_line_ref(line) else {
            continue;
        };
        let path_obj = Path::new(&raw_path);
        let rel = path_obj
            .strip_prefix(root)
            .unwrap_or(path_obj)
            .to_string_lossy()
            .into_owned();
        let abs = if path_obj.is_absolute() {
            path_obj.to_path_buf()
        } else {
            root.join(&rel)
        };
        let Ok(canon_abs) = fs::canonicalize(&abs) else {
            continue;
        };
        if !canon_abs.starts_with(&canon_root) || !canon_abs.is_file() {
            continue;
        }
        let Ok(meta) = fs::metadata(&canon_abs) else {
            continue;
        };
        if meta.len() > MAX_FILE_READ_BYTES {
            continue;
        }
        let Ok(code) = fs::read_to_string(&canon_abs) else {
            continue;
        };
        if let Some(sym) = infer_symbol_near_line(&code, line_no)
            && let Some((start, end, slice)) =
                crate::codebase_index::extract_symbol_slice(&rel, &code, &sym, 45)
            && line_no >= start
            && line_no <= end
        {
            return Some(format!("Context ({rel}:L{start}-L{end} {sym}):\n{slice}"));
        }
        // Fallback: centered 30-line numbered window around line_no so the failing line is included.
        let lines: Vec<&str> = code.lines().collect();
        if !lines.is_empty() {
            let center = line_no.saturating_sub(1).min(lines.len() - 1);
            let start = center.saturating_sub(14);
            let end = (start + 29).min(lines.len() - 1);
            let snippet = (start..=end)
                .map(|i| format!("{}: {}", i + 1, lines[i]))
                .collect::<Vec<_>>()
                .join("\n");
            return Some(format!("Context ({rel}:{line_no}):\n{snippet}"));
        }
    }
    None
}

fn touched_relative_paths(root: &Path, touched_files: &[PathBuf]) -> Vec<String> {
    touched_files
        .iter()
        .map(|p| {
            p.strip_prefix(root)
                .unwrap_or(p.as_path())
                .to_string_lossy()
                .replace('\\', "/")
        })
        .filter(|s| !s.is_empty())
        .collect()
}

fn build_failure_result(
    root: &Path,
    check_name: String,
    duration_ms: u64,
    command_output: Option<(&str, bool)>,
    touched_files: &[PathBuf],
    lsp_errors: &[String],
    dev_crash: Option<&str>,
) -> ShadowVerifyResult {
    let mut failing_lines = Vec::new();

    if let Some((raw, failed)) = command_output {
        let distilled = crate::codebase_index::distill_log_output(raw, 200);
        failing_lines.extend(extract_failing_lines(&distilled, failed));
    }

    for err in lsp_errors {
        let trimmed = err.trim();
        if !trimmed.is_empty() && failing_lines.len() < MAX_FAILING_LINES {
            failing_lines.push(trimmed.to_string());
        }
    }

    if let Some(crash) = dev_crash.map(str::trim).filter(|s| !s.is_empty()) {
        for line in crash.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && !is_noisy_or_passing_line(trimmed) {
                failing_lines.push(trimmed.to_string());
                if failing_lines.len() >= MAX_FAILING_LINES {
                    break;
                }
            }
        }
    }

    if failing_lines.is_empty() {
        return ShadowVerifyResult {
            root: root.to_path_buf(),
            check_name,
            status: ShadowVerifyStatus::Passed,
            duration_ms,
        };
    }

    let touched_rel = touched_relative_paths(root, touched_files);
    let covering_tests = crate::codebase_index::covering_test_files_for(root, &touched_rel, 3);

    let error_count = failing_lines.len();
    let mut summary = format!(
        "{check_name} failed ({error_count} error line{})",
        if error_count == 1 { "" } else { "s" }
    );
    if !covering_tests.is_empty() {
        summary.push_str(&format!(" · Covering tests: {}", covering_tests.join(", ")));
    }

    let mut prompt = format!(
        "#DIAG1 orc={} n={error_count}\n",
        check_name.replace(' ', "_")
    );
    for line in &failing_lines {
        prompt.push_str(&format_diag_tuple(line));
        prompt.push('\n');
    }
    if !covering_tests.is_empty() {
        prompt.push_str(&format!("@T={}\n", covering_tests.join(",")));
    }
    if let Some(first) = failing_lines.first() {
        let code = if let Some(idx) = first.find('[')
            && let Some(end) = first[idx + 1..].find(']')
        {
            &first[idx + 1..idx + 1 + end]
        } else {
            "diag"
        };
        let sig = crate::rule_engine::canonical_diag_fingerprint(&check_name, code, first);
        if let Some(entry) = crate::rule_engine::lookup_fix_delta_from_db(root, &sig) {
            prompt.push_str(&crate::rule_engine::format_prior_delta_hint(&entry));
            prompt.push('\n');
        }
    }
    if let Some(ctx) = ast_context_for_failures(root, &failing_lines, touched_files) {
        prompt.push_str("@CTX\n");
        prompt.push_str(&hash_slice_lines(&ctx));
    }
    let repair_prompt = crate::context_pack::truncate_utf8(&prompt, MAX_REPAIR_PROMPT_BYTES).to_string();

    ShadowVerifyResult {
        root: root.to_path_buf(),
        check_name,
        status: ShadowVerifyStatus::Failed {
            error_count,
            summary,
            repair_prompt,
        },
        duration_ms,
    }
}

/// Synchronously verify `root` using its fast check command (if any), combined
/// with active `lsp_errors`, `dev_crash`, and default `UiLintTier::Recommended`
/// UI lint guardrails.
pub fn verify_project_sync(
    root: &Path,
    touched_files: &[PathBuf],
    lsp_errors: &[String],
    dev_crash: Option<&str>,
) -> ShadowVerifyResult {
    verify_project_sync_with_ui_lint(
        root,
        touched_files,
        lsp_errors,
        dev_crash,
        crate::ui_lint::UiLintTier::default(),
    )
}

/// Synchronously verify `root` using its fast compile/type check, optional web
/// `oxlint`/`outtrue` UI linter, GPUI/Canvas static UI guardrails at
/// `ui_lint_tier`, plus active `lsp_errors` and `dev_crash`.
pub fn verify_project_sync_with_ui_lint(
    root: &Path,
    touched_files: &[PathBuf],
    lsp_errors: &[String],
    dev_crash: Option<&str>,
    ui_lint_tier: crate::ui_lint::UiLintTier,
) -> ShadowVerifyResult {
    let start = Instant::now();
    let detected = detect_fast_check_command(root);
    let web_linter = if ui_lint_tier != crate::ui_lint::UiLintTier::Off {
        crate::ui_lint::detect_web_ui_linter(root)
    } else {
        None
    };

    let mut check_name = detected
        .map(|(cmd, args)| format!("{cmd} {}", args.join(" ")))
        .unwrap_or_else(|| "diagnostics".to_string());
    if web_linter.is_some() {
        if check_name == "diagnostics" {
            check_name = "oxlint".to_string();
        } else {
            check_name.push_str(" + oxlint");
        }
    }

    let mut combined_output = String::new();
    let mut command_failed = false;
    let mut checks_run = 0usize;
    let mut infra_fault: Option<String> = None;

    if let Some((cmd, args)) = detected {
        checks_run += 1;
        match run_command_bounded(root, cmd, args) {
            Ok((true, _)) => {}
            Ok((false, out)) => {
                command_failed = true;
                combined_output.push_str(&out);
            }
            Err(err_out) => {
                infra_fault.get_or_insert(err_out);
            }
        }
    } else {
        for (cmd, owned_args) in touched_syntax_checks(root, touched_files) {
            let arg_refs: Vec<&str> = owned_args.iter().map(String::as_str).collect();
            let label = if cmd == "python3" {
                "python3 -m py_compile"
            } else {
                "node --check"
            };
            if check_name == "diagnostics" {
                check_name = label.to_string();
            } else if !check_name.contains(label) {
                check_name.push_str(&format!(" + {label}"));
            }
            checks_run += 1;
            match run_command_bounded(root, cmd, &arg_refs) {
                Ok((true, _)) => {}
                Ok((false, out)) => {
                    command_failed = true;
                    if !combined_output.is_empty() {
                        combined_output.push('\n');
                    }
                    combined_output.push_str(&out);
                }
                Err(err_out) => {
                    infra_fault.get_or_insert(err_out);
                }
            }
        }
    }

    if let Some((cmd, args)) = web_linter {
        checks_run += 1;
        match run_command_bounded(root, cmd, args) {
            Ok((true, _)) => {}
            Ok((false, out)) => {
                command_failed = true;
                if !combined_output.is_empty() {
                    combined_output.push('\n');
                }
                combined_output.push_str(&out);
            }
            Err(err_out) => {
                infra_fault.get_or_insert(err_out);
            }
        }
    }

    let ui_findings = crate::ui_lint::lint_touched_files(root, touched_files, ui_lint_tier);
    let ui_lint_applicable = ui_lint_tier != crate::ui_lint::UiLintTier::Off
        && touched_files.iter().any(|p| {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(p.as_path())
                .to_string_lossy()
                .replace('\\', "/");
            (rel.starts_with("src/workspace/") && rel.ends_with(".rs"))
                || (rel.contains(".chat/canvases/") && rel.ends_with(".html"))
        });
    if ui_lint_applicable {
        checks_run += 1;
    }
    let mut merged_lsp_and_ui: Vec<String> = lsp_errors.to_vec();
    for finding in &ui_findings {
        merged_lsp_and_ui.push(finding.format_diagnostic());
    }
    if !ui_findings.is_empty() && !check_name.contains("ui-lint") {
        if check_name == "diagnostics" {
            check_name = "ui-lint".to_string();
        } else {
            check_name.push_str(" + ui-lint");
        }
    }

    let has_external_signal = !merged_lsp_and_ui.is_empty()
        || dev_crash.is_some_and(|s| !s.trim().is_empty());

    let duration_ms = start.elapsed().as_millis() as u64;
    if !command_failed && !has_external_signal {
        if let Some(summary) = infra_fault {
            return ShadowVerifyResult {
                root: root.to_path_buf(),
                check_name,
                status: ShadowVerifyStatus::InfraFault { summary },
                duration_ms,
            };
        }
        if checks_run == 0 {
            return ShadowVerifyResult {
                root: root.to_path_buf(),
                check_name,
                status: ShadowVerifyStatus::NoOracle,
                duration_ms,
            };
        }
    }

    let command_output = command_failed.then_some((combined_output, true));
    let result = build_failure_result(
        root,
        check_name,
        duration_ms,
        command_output
            .as_ref()
            .map(|(s, failed)| (s.as_str(), *failed)),
        touched_files,
        &merged_lsp_and_ui,
        dev_crash,
    );

    if let ShadowVerifyStatus::Failed {
        ref repair_prompt, ..
    } = result.status
    {
        let first_err = repair_prompt
            .lines()
            .skip(1)
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("Covering tests:"))
            .unwrap_or("verification failed");
        let raw_note = format!("Shadow verify failed ({}): {first_err}", result.check_name);
        let note_text = crate::context_pack::truncate_utf8(&raw_note, 180);
        let touched_rel = touched_relative_paths(root, touched_files);
        let _ = crate::codebase_index::append_dead_end_note(
            root,
            "dead_end",
            note_text,
            &touched_rel,
        );
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = format!(
                "chat-shadow-verify-{label}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            );
            let path = std::env::temp_dir().join(unique);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }

        fn write(&self, rel: &str, contents: &str) {
            let full = self.path.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            fs::write(full, contents).unwrap();
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn detect_fast_check_command_matches_known_manifests() {
        let rust_dir = TempDir::new("detect-rust");
        rust_dir.write("Cargo.toml", "[package]\nname = \"demo\"\n");
        assert_eq!(
            detect_fast_check_command(&rust_dir.path),
            Some(("cargo", CARGO_ARGS))
        );

        let ts_dir = TempDir::new("detect-ts");
        ts_dir.write("tsconfig.json", "{}");
        assert_eq!(
            detect_fast_check_command(&ts_dir.path),
            Some(("npx", TSC_ARGS))
        );

        let go_dir = TempDir::new("detect-go");
        go_dir.write("go.mod", "module example.com/demo\n");
        assert_eq!(
            detect_fast_check_command(&go_dir.path),
            Some(("go", GO_ARGS))
        );

        let empty_dir = TempDir::new("detect-empty");
        assert_eq!(detect_fast_check_command(&empty_dir.path), None);
    }

    #[test]
    fn strips_passing_and_noisy_lines_into_compact_repair_prompt() {
        let dir = TempDir::new("strip-noise");
        dir.write(
            "src/lib.rs",
            "pub fn compute_sum(a: i32, b: i32) -> i32 {\n    a + \"bad\"\n}\n",
        );

        let noisy = "\
Compiling chat v0.1.0 (/tmp/demo)
Checking serde v1.0.0
warning: unused variable `x`
   |
   = note: `#[warn(unused_variables)]` on by default
error[E0308]: mismatched types
  --> src/lib.rs:2:9
Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.42s
";

        let res = build_failure_result(
            &dir.path,
            "cargo check --offline --quiet".to_string(),
            12,
            Some((noisy, true)),
            &[dir.path.join("src/lib.rs")],
            &[],
            None,
        );

        match res.status {
            ShadowVerifyStatus::Failed {
                error_count,
                repair_prompt,
                ..
            } => {
                assert_eq!(error_count, 2);
                assert!(repair_prompt.len() <= MAX_REPAIR_PROMPT_BYTES);
                assert!(repair_prompt.starts_with("#DIAG1 orc="));
                assert!(repair_prompt.contains("error[E0308]: mismatched types"));
                assert!(repair_prompt.contains("--> src/lib.rs:2:9"));
                assert!(repair_prompt.contains("compute_sum"));
                assert!(!repair_prompt.contains("Compiling chat"));
                assert!(!repair_prompt.contains("Checking serde"));
                assert!(!repair_prompt.contains("Finished `dev`"));
                assert!(!repair_prompt.contains("unused variable"));
            }
            other => panic!("expected Failed status, got {other:?}"),
        }
    }

    #[test]
    fn has_file_line_ref_handles_lsp_l_format_and_ts_parens() {
        assert_eq!(
            has_file_line_ref("src/main.rs:L42: mismatched types"),
            Some(("src/main.rs".to_string(), 42))
        );
        assert_eq!(
            has_file_line_ref("src/App.tsx(12,5): error TS2322"),
            Some(("src/App.tsx".to_string(), 12))
        );
    }

    #[test]
    fn ast_context_rejects_traversal_and_includes_deep_failing_line() {
        let dir = TempDir::new("ast-safety");
        let mut long_fn = String::from("pub fn long_fn() {\n");
        for i in 2..=60 {
            long_fn.push_str(&format!("    let x{i} = {i};\n"));
        }
        long_fn.push_str("}\n");
        dir.write("src/long.rs", &long_fn);

        assert_eq!(
            ast_context_for_failures(&dir.path, &["../../etc/passwd:1:1".to_string()], &[]),
            None
        );

        let ctx = ast_context_for_failures(&dir.path, &["src/long.rs:L55: bad".to_string()], &[])
            .expect("context for line 55");
        assert!(ctx.contains("55:     let x55 = 55;"));
    }

    #[test]
    fn ui_lint_guardrails_integrate_into_shadow_verifier_and_honor_tier() {
        let dir = TempDir::new("ui-lint-integration");
        dir.write(
            ".chat/canvases/demo/screens/home.html",
            "<style>.card { color: #ff0000; outline: none; }</style>\n",
        );
        let touched = vec![dir.path.join(".chat/canvases/demo/screens/home.html")];

        let failed = verify_project_sync_with_ui_lint(
            &dir.path,
            &touched,
            &[],
            None,
            crate::ui_lint::UiLintTier::Recommended,
        );
        assert_eq!(failed.check_name, "ui-lint");
        match failed.status {
            ShadowVerifyStatus::Failed {
                error_count,
                repair_prompt,
                ..
            } => {
                assert_eq!(error_count, 2);
                assert!(repair_prompt.contains("canvas/no-raw-color"));
                assert!(repair_prompt.contains("canvas/focus-visible"));
            }
            other => panic!("expected UI lint failures, got {other:?}"),
        }

        let off = verify_project_sync_with_ui_lint(
            &dir.path,
            &touched,
            &[],
            None,
            crate::ui_lint::UiLintTier::Off,
        );
        assert!(matches!(off.status, ShadowVerifyStatus::NoOracle));
    }

    #[test]
    fn empty_repo_returns_no_oracle_instead_of_vacuous_pass() {
        let dir = TempDir::new("no-oracle");
        dir.write("notes.md", "# hello\n");
        let res = verify_project_sync_with_ui_lint(
            &dir.path,
            &[dir.path.join("notes.md")],
            &[],
            None,
            crate::ui_lint::UiLintTier::Recommended,
        );
        assert_eq!(res.status, ShadowVerifyStatus::NoOracle);
    }

    #[test]
    fn touched_python_file_uses_py_compile_oracle() {
        let dir = TempDir::new("py-compile");
        dir.write("script.py", "def ok(x):\n    return x + 1\n");
        let touched = vec![dir.path.join("script.py")];
        let checks = touched_syntax_checks(&dir.path, &touched);
        assert_eq!(checks.len(), 1);
        assert_eq!(checks[0].0, "python3");
        assert_eq!(checks[0].1, vec!["-m", "py_compile", "script.py"]);

        dir.write("broken.py", "def bad(:\n    pass\n");
        let broken = verify_project_sync_with_ui_lint(
            &dir.path,
            &[dir.path.join("broken.py")],
            &[],
            None,
            crate::ui_lint::UiLintTier::Recommended,
        );
        assert_eq!(broken.check_name, "python3 -m py_compile");
        assert!(matches!(
            broken.status,
            ShadowVerifyStatus::Failed { .. } | ShadowVerifyStatus::InfraFault { .. }
        ));
    }

    #[test]
    fn verifier_path_merges_shell_process_and_cargo_fallbacks_without_duplicates() {
        let merged = verifier_path(
            Some("/custom/bin:/usr/bin"),
            Some("/usr/bin:/bin"),
            Some(std::ffi::OsStr::new("/Users/tester")),
        )
        .expect("merged PATH");
        let parts: Vec<PathBuf> = std::env::split_paths(&merged).collect();
        assert_eq!(parts[0], PathBuf::from("/custom/bin"));
        assert_eq!(parts[1], PathBuf::from("/usr/bin"));
        assert_eq!(parts[2], PathBuf::from("/bin"));
        assert!(parts.contains(&PathBuf::from("/Users/tester/.cargo/bin")));
        assert!(parts.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert_eq!(
            parts.iter().filter(|p| **p == PathBuf::from("/usr/bin")).count(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_and_spawn_verifier_program_uses_supplied_path_and_root_relative_shims() {
        use std::os::unix::fs::PermissionsExt;

        let tool_dir = TempDir::new("tool-bin");
        let fake_cargo = tool_dir.path.join("fake-cargo-verifier");
        fs::write(&fake_cargo, "#!/bin/sh\necho \"PATH=$PATH\"\n").unwrap();
        let mut perms = fs::metadata(&fake_cargo).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake_cargo, perms).unwrap();

        let proj_dir = TempDir::new("proj-shim");
        proj_dir.write("node_modules/.bin/tsc", "#!/bin/sh\nexit 0\n");
        let shim = proj_dir.path.join("node_modules/.bin/tsc");
        let mut shim_perms = fs::metadata(&shim).unwrap().permissions();
        shim_perms.set_mode(0o755);
        fs::set_permissions(&shim, shim_perms).unwrap();

        let custom_path = format!("{}:/usr/bin:/bin", tool_dir.path.display());
        assert_eq!(
            resolve_verifier_program(&proj_dir.path, "fake-cargo-verifier", Some(&custom_path)),
            fake_cargo
        );
        assert_eq!(
            resolve_verifier_program(&proj_dir.path, "./node_modules/.bin/tsc", Some(&custom_path)),
            proj_dir.path.join("./node_modules/.bin/tsc")
        );

        let (ok, out) = run_command_bounded_with_path(
            &proj_dir.path,
            "fake-cargo-verifier",
            &[],
            Some(&custom_path),
        )
        .expect("spawn fake verifier binary");
        assert!(ok);
        assert!(out.contains(&tool_dir.path.to_string_lossy().into_owned()));
    }
}
