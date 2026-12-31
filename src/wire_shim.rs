//! Universal `PATH`-based binary transcoder shim (`#D1` wire format).
//!
//! When prepended to an ACP subprocess's `PATH` (via symlinks `cargo`, `git`,
//! `rg`, `tsc` pointing to the `chat` binary), this shim intercepts raw CLI
//! stdout/stderr across ALL providers (Antigravity, Claude, Codex, Grok),
//! spills oversized output into `#CAS1`, strips noise/progress lines, and emits
//! compact `#D1` diagnostic lines with `#HL1` 2-char line hashes.
//!
//! Escape hatch: set `CHAT_RAW=1` for lossless passthrough.

use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Instant,
};

/// CLI flag invoking the shim explicitly (`chat --shim <tool> [args...]`).
pub const FLAG: &str = "--shim";
/// Binaries symlinked inside the shim directory.
pub const SHIM_TOOLS: &[&str] = &["cargo", "git", "rg", "tsc"];
/// Env var carrying the original `PATH` before the shim dir was prepended.
pub const REAL_PATH_ENV: &str = "CHAT_SHIM_REAL_PATH";
/// Env var disabling `#D1` transcoding for lossless passthrough.
pub const RAW_ENV: &str = "CHAT_RAW";

/// Default shim directory under `~/.cache/chat/shims`.
pub fn shims_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        Some(std::env::temp_dir().join("chat-shims-test"))
    }
    #[cfg(not(test))]
    {
        env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache").join("chat").join("shims"))
    }
}

/// Materialize symlinks for [`SHIM_TOOLS`] pointing at `exe` inside `dir`.
pub fn ensure_shims_dir_at(dir: &Path, exe: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create shim dir {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        for tool in SHIM_TOOLS {
            let link = dir.join(tool);
            let needs_link = match fs::read_link(&link) {
                Ok(target) => target != exe,
                Err(_) => true,
            };
            if needs_link {
                let _ = fs::remove_file(&link);
                std::os::unix::fs::symlink(exe, &link).map_err(|e| {
                    format!("failed to symlink {} -> {}: {e}", link.display(), exe.display())
                })?;
            }
        }
    }
    Ok(dir.to_path_buf())
}

/// Ensure `~/.cache/chat/shims/` exists with symlinks pointing at `exe`.
pub fn ensure_shims_dir(exe: &Path) -> Result<PathBuf, String> {
    let dir = shims_dir().ok_or_else(|| "HOME is not set".to_owned())?;
    ensure_shims_dir_at(&dir, exe)
}

/// Check if `argv[0]` basename matches a shim tool and `CHAT_SHIM_REAL_PATH` is active.
pub fn invoked_as_shim(argv0: &str) -> Option<&'static str> {
    if env::var_os(REAL_PATH_ENV).is_none() {
        return None;
    }
    let name = Path::new(argv0).file_name()?.to_str()?;
    SHIM_TOOLS.iter().copied().find(|t| *t == name)
}

/// Locate the real executable for `tool` along `real_path`, skipping `skip_dir`
/// so recursive self-invocation is impossible.
pub fn resolve_real_binary(
    tool: &str,
    real_path: Option<&str>,
    skip_dir: Option<&Path>,
) -> Option<PathBuf> {
    let search = real_path.map(str::to_owned).or_else(|| env::var("PATH").ok())?;
    let skip_canon = skip_dir.and_then(|d| fs::canonicalize(d).ok());
    for dir in env::split_paths(&search) {
        if let Some(skip) = skip_dir
            && (dir == skip
                || skip_canon
                    .as_ref()
                    .is_some_and(|sc| fs::canonicalize(&dir).ok().as_ref() == Some(sc)))
        {
            continue;
        }
        let candidate = dir.join(tool);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path)
            .ok()
            .is_some_and(|m| m.is_file() && (m.permissions().mode() & 0o111 != 0))
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn should_passthrough(args: &[String]) -> bool {
    if env::var(RAW_ENV).as_deref() == Ok("1") {
        return true;
    }
    args.iter()
        .any(|a| matches!(a.as_str(), "--help" | "-h" | "--version" | "-V"))
}

fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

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

fn read_source_line(file: &str, line_no: usize) -> Option<String> {
    if line_no == 0 {
        return None;
    }
    let text = fs::read_to_string(file).ok()?;
    text.lines().nth(line_no - 1).map(str::to_owned)
}

/// Parse `cargo --message-format=json` lines into compact `#D1` diagnostics,
/// deduplicating cascading errors by `(code, file, line)`.
pub fn parse_cargo_json_messages(
    subcmd: &str,
    stdout: &str,
    exit_ok: bool,
    elapsed_ms: u64,
    raw_handle: Option<&str>,
) -> String {
    let mut errors = Vec::new();
    let mut seen: HashSet<(String, String, u64)> = HashSet::new();
    let mut cascades = 0usize;
    let mut warnings = 0usize;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue;
        };
        if val.get("reason").and_then(|v| v.as_str()) != Some("compiler-message") {
            continue;
        }
        let Some(msg) = val.get("message") else {
            continue;
        };
        let level = msg.get("level").and_then(|v| v.as_str()).unwrap_or("");
        if level == "warning" {
            warnings += 1;
            continue;
        }
        if level != "error" {
            continue;
        }
        let code = msg
            .get("code")
            .and_then(|c| c.get("code"))
            .and_then(|v| v.as_str())
            .unwrap_or("err")
            .to_owned();
        let text = msg
            .get("message")
            .and_then(|v| v.as_str())
            .unwrap_or("compile error");
        let primary = msg.get("spans").and_then(|s| s.as_array()).and_then(|arr| {
            arr.iter()
                .find(|sp| sp.get("is_primary").and_then(|v| v.as_bool()) == Some(true))
                .or_else(|| arr.first())
        });
        let (file, line_no, col_no, src_line) = if let Some(sp) = primary {
            let f = sp
                .get("file_name")
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_owned();
            let l = sp.get("line_start").and_then(|v| v.as_u64()).unwrap_or(0);
            let c = sp.get("column_start").and_then(|v| v.as_u64()).unwrap_or(0);
            let txt = sp
                .get("text")
                .and_then(|t| t.as_array())
                .and_then(|arr| arr.first())
                .and_then(|o| o.get("text"))
                .and_then(|v| v.as_str())
                .map(str::to_owned)
                .or_else(|| read_source_line(&f, l as usize));
            (f, l, c, txt)
        } else {
            ("?".to_owned(), 0, 0, None)
        };

        if !seen.insert((code.clone(), file.clone(), line_no)) {
            cascades += 1;
            continue;
        }
        let anchor = if let Some(s) = src_line {
            let h = line_hash_2(&s);
            format!(" {line_no}#{}{}|{}", h[0], h[1], s.trim())
        } else {
            String::new()
        };
        errors.push(format!("!E {code} {file}:{line_no}:{col_no} \"{text}\"{anchor}"));
    }

    let raw_suffix = raw_handle
        .map(|h| format!(" raw={h}"))
        .unwrap_or_default();
    if exit_ok && errors.is_empty() {
        return format!("#D1 OK cargo_{subcmd} warn={warnings} {elapsed_ms}ms{raw_suffix}\n");
    }
    let mut out = format!(
        "#D1 ERR cargo_{subcmd} err={}(+{cascades}cascade) warn={warnings} {elapsed_ms}ms{raw_suffix}\n",
        errors.len()
    );
    for e in errors.into_iter().take(20) {
        out.push_str(&e);
        out.push('\n');
    }
    out
}

/// Summarize `cargo test` stdout into a compact `#D1` line on pass, preserving
/// failure blocks (with `#CAS1` spill fallback) when any test fails.
pub fn summarize_cargo_test_output(stdout: &str, exit_ok: bool, elapsed_ms: u64) -> String {
    let mut passed = 0usize;
    let mut failed = 0usize;
    let mut ignored = 0usize;
    let mut found_summary = false;

    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("test result:") {
            found_summary = true;
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            for pair in parts.windows(2) {
                if let Ok(n) = pair[0].parse::<usize>() {
                    match pair[1].trim_end_matches(';').trim_end_matches('.') {
                        "passed" => passed += n,
                        "failed" => failed += n,
                        "ignored" => ignored += n,
                        _ => {}
                    }
                }
            }
        }
    }

    let spilled = if stdout.len() > crate::spill_firewall::SPILL_THRESHOLD_BYTES {
        let s = crate::spill_firewall::spill_text("cargo_test", stdout);
        (!s.handle.is_empty()).then_some(s.handle)
    } else {
        None
    };
    let raw_suffix = spilled
        .as_deref()
        .map(|h| format!(" raw={h}"))
        .unwrap_or_default();

    if exit_ok && found_summary && failed == 0 {
        return format!(
            "#D1 OK cargo_test pass={passed} fail=0 ign={ignored} {elapsed_ms}ms{raw_suffix}\n"
        );
    }

    if !exit_ok {
        let mut kept: Vec<&str> = Vec::new();
        let mut in_failures = false;
        for line in stdout.lines() {
            let t = line.trim();
            if t.starts_with("failures:") || t.contains("FAILED") || t.starts_with("panicked at") {
                in_failures = true;
            }
            if in_failures || t.starts_with("error") || t.starts_with("test result:") {
                kept.push(line);
                if kept.len() >= 120 {
                    break;
                }
            }
        }
        let body = if kept.is_empty() {
            crate::spill_firewall::spill_if_large("cargo_test", stdout)
        } else {
            kept.join("\n")
        };
        return format!(
            "#D1 ERR cargo_test pass={passed} fail={failed} {elapsed_ms}ms{raw_suffix}\n{body}\n"
        );
    }

    crate::spill_firewall::spill_if_large("cargo_test", stdout)
}

/// Entrypoint for `chat --shim <tool> [args...]`.
pub fn serve(args: &[String]) -> i32 {
    let Some((tool, rest)) = args.split_first() else {
        eprintln!("usage: chat {FLAG} <cargo|git|rg|tsc> [args...]");
        return 2;
    };
    run_shim(tool, rest)
}

/// Execute `tool` via the real binary on `CHAT_SHIM_REAL_PATH` and emit `#D1` wire output.
pub fn run_shim(tool: &str, args: &[String]) -> i32 {
    let real_path = env::var(REAL_PATH_ENV).ok();
    let skip_dir = shims_dir();
    let Some(real_bin) = resolve_real_binary(tool, real_path.as_deref(), skip_dir.as_deref())
    else {
        eprintln!("chat shim: could not locate real binary for {tool:?}");
        return 127;
    };

    if should_passthrough(args) {
        let status = Command::new(&real_bin)
            .args(args)
            .stdin(Stdio::inherit())
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .status();
        return status.ok().and_then(|s| s.code()).unwrap_or(1);
    }

    let subcmd = args.first().map(String::as_str).unwrap_or("");
    let is_cargo_json = tool == "cargo"
        && matches!(subcmd, "check" | "build" | "clippy")
        && !args.iter().any(|a| a.starts_with("--message-format"));

    let mut cmd = Command::new(&real_bin);
    cmd.args(args)
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if is_cargo_json {
        cmd.arg("--message-format=json");
    }

    let start = Instant::now();
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("chat shim: failed to spawn {}: {e}", real_bin.display());
            return 127;
        }
    };
    let elapsed_ms = start.elapsed().as_millis() as u64;
    let code = output.status.code().unwrap_or(1);
    let stdout = strip_ansi(&String::from_utf8_lossy(&output.stdout));
    let stderr = strip_ansi(&String::from_utf8_lossy(&output.stderr));

    if is_cargo_json {
        let raw_combined = if stderr.is_empty() {
            stdout.clone()
        } else {
            format!("{stdout}\n{stderr}")
        };
        let raw_handle = (raw_combined.len() > crate::spill_firewall::SPILL_THRESHOLD_BYTES).then(|| {
            crate::spill_firewall::spill_text("cargo_json", &raw_combined).handle
        });
        let formatted = parse_cargo_json_messages(
            subcmd,
            &stdout,
            output.status.success(),
            elapsed_ms,
            raw_handle.as_deref().filter(|h| !h.is_empty()),
        );
        print!("{formatted}");
        if !output.status.success() && formatted.contains("err=0(") && !stderr.trim().is_empty() {
            eprint!("{}", crate::spill_firewall::spill_if_large("cargo_err", &stderr));
        }
        return code;
    }

    if tool == "cargo" && subcmd == "test" {
        print!("{}", summarize_cargo_test_output(&stdout, output.status.success(), elapsed_ms));
        if !output.status.success() && !stderr.trim().is_empty() {
            eprint!("{}", crate::spill_firewall::spill_if_large("cargo_test_err", &stderr));
        }
        return code;
    }

    if !stdout.is_empty() {
        print!("{}", crate::spill_firewall::spill_if_large(tool, &stdout));
    }
    if !stderr.is_empty() {
        eprint!("{}", crate::spill_firewall::spill_if_large(tool, &stderr));
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_cargo_json_deduplicates_errors_and_attaches_hashline_anchor() {
        let jsonl = "\
{\"reason\":\"compiler-artifact\",\"package_id\":\"demo\"}\n\
{\"reason\":\"compiler-message\",\"message\":{\"level\":\"warning\",\"message\":\"unused var\",\"spans\":[]}}\n\
{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"code\":{\"code\":\"E0308\"},\"message\":\"mismatched types\",\"spans\":[{\"file_name\":\"src/lib.rs\",\"line_start\":12,\"column_start\":5,\"is_primary\":true,\"text\":[{\"text\":\"    let x: u64 = \\\"bad\\\";\"}]}]}}\n\
{\"reason\":\"compiler-message\",\"message\":{\"level\":\"error\",\"code\":{\"code\":\"E0308\"},\"message\":\"mismatched types\",\"spans\":[{\"file_name\":\"src/lib.rs\",\"line_start\":12,\"column_start\":5,\"is_primary\":true,\"text\":[{\"text\":\"    let x: u64 = \\\"bad\\\";\"}]}]}}\n";
        let out = parse_cargo_json_messages("check", jsonl, false, 140, Some("cas_deadbeef01"));
        assert!(out.starts_with("#D1 ERR cargo_check err=1(+1cascade) warn=1 140ms raw=cas_deadbeef01"));
        assert!(out.contains("!E E0308 src/lib.rs:12:5 \"mismatched types\" 12#"));
        assert!(!out.contains("unused var"));
        assert!(!out.contains("compiler-artifact"));

        let ok = parse_cargo_json_messages("check", "{\"reason\":\"compiler-artifact\"}\n", true, 20, None);
        assert_eq!(ok, "#D1 OK cargo_check warn=0 20ms\n");
    }

    #[test]
    fn summarize_cargo_test_output_compacts_pass_and_preserves_failures() {
        let pass = "running 3 tests\ntest a ... ok\ntest b ... ok\ntest c ... ignored\ntest result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(
            summarize_cargo_test_output(pass, true, 55),
            "#D1 OK cargo_test pass=2 fail=0 ign=1 55ms\n"
        );

        let fail = "running 2 tests\ntest a ... ok\ntest b ... FAILED\nfailures:\n---- b stdout ----\nthread 'b' panicked at src/lib.rs:5:1\ntest result: FAILED. 1 passed; 1 failed; 0 ignored\n";
        let fail_out = summarize_cargo_test_output(fail, false, 80);
        assert!(fail_out.starts_with("#D1 ERR cargo_test pass=1 fail=1 80ms"));
        assert!(fail_out.contains("test b ... FAILED"));
        assert!(fail_out.contains("panicked at src/lib.rs:5:1"));
    }

    #[cfg(unix)]
    #[test]
    fn resolve_real_binary_skips_shim_dir_to_prevent_recursion() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("chat-shim-resolve-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let shim_dir = base.join("shims");
        let real_dir = base.join("real");
        fs::create_dir_all(&shim_dir).unwrap();
        fs::create_dir_all(&real_dir).unwrap();

        let fake_shim = shim_dir.join("cargo");
        let fake_real = real_dir.join("cargo");
        fs::write(&fake_shim, "#!/bin/sh\nexit 99\n").unwrap();
        fs::write(&fake_real, "#!/bin/sh\nexit 0\n").unwrap();
        for p in [&fake_shim, &fake_real] {
            let mut perms = fs::metadata(p).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(p, perms).unwrap();
        }

        let joined = format!("{}:{}", shim_dir.display(), real_dir.display());
        let resolved = resolve_real_binary("cargo", Some(&joined), Some(&shim_dir)).unwrap();
        assert_eq!(resolved, fake_real);

        let _ = fs::remove_dir_all(&base);
    }
}
