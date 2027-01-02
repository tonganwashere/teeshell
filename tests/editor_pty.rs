#![cfg(unix)]

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};

const TIMEOUT: Duration = Duration::from_secs(5);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let path = std::env::temp_dir().join(format!("teesh_pty_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        TempDir(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
    child: Box<dyn Child + Send + Sync>,
    output: Arc<(Mutex<String>, Condvar)>,
    reader_thread: Option<JoinHandle<()>>,
}

impl PtySession {
    fn spawn(cwd: &Path, cfg_home: &Path, data_home: &Path) -> PtySession {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("openpty");

        let mut cmd = CommandBuilder::new(env!("CARGO_BIN_EXE_teesh"));
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("XDG_CONFIG_HOME", cfg_home);
        cmd.env("XDG_DATA_HOME", data_home);

        let child = pair.slave.spawn_command(cmd).expect("spawn teesh in pty");
        drop(pair.slave);

        let mut reader = pair.master.try_clone_reader().expect("clone reader");
        let writer = Arc::new(Mutex::new(Some(
            pair.master.take_writer().expect("take writer"),
        )));
        let writer_clone = Arc::clone(&writer);
        let output = Arc::new((Mutex::new(String::new()), Condvar::new()));
        let out_clone = Arc::clone(&output);

        let reader_thread = thread::spawn(move || {
            let mut buf = [0u8; 4096];
            let mut dsr_scan = Vec::new();

            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        // reply to dsr cursor query
                        dsr_scan.extend_from_slice(&buf[..n]);
                        let queries = dsr_scan.windows(4).filter(|w| *w == b"\x1b[6n").count();
                        let keep = dsr_scan.len().saturating_sub(3);
                        dsr_scan.drain(..keep);

                        if queries > 0
                            && let Ok(mut guard) = writer_clone.lock()
                            && let Some(w) = guard.as_mut()
                        {
                            for _ in 0..queries {
                                let _ = w.write_all(b"\x1b[1;1R");
                            }

                            let _ = w.flush();
                        }

                        let chunk = String::from_utf8_lossy(&buf[..n]);
                        let (lock, cvar) = &*out_clone;

                        if let Ok(mut text) = lock.lock() {
                            text.push_str(&chunk);
                            cvar.notify_all();
                        }
                    }
                }
            }
        });

        PtySession {
            master: pair.master,
            writer,
            child,
            output,
            reader_thread: Some(reader_thread),
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        let mut guard = self.writer.lock().expect("lock pty writer");
        let writer = guard.as_mut().expect("pty writer open");
        writer.write_all(bytes).expect("write to pty");
        writer.flush().expect("flush pty");
    }

    fn resize(&self, cols: u16, rows: u16) {
        self.master
            .resize(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .expect("resize pty");
    }

    fn wait_for(&self, needle: &str, from: usize) -> usize {
        let deadline = Instant::now() + TIMEOUT;
        let (lock, cvar) = &*self.output;
        let mut text = lock.lock().expect("lock output");

        loop {
            if let Some(rel) = text[from..].find(needle) {
                return from + rel + needle.len();
            }

            let now = Instant::now();

            if now >= deadline {
                panic!(
                    "timed out waiting for {needle:?} in pty output:\n{:?}",
                    *text
                );
            }

            let (guard, _) = cvar
                .wait_timeout(text, deadline - now)
                .expect("condvar wait");
            text = guard;
        }
    }

    fn finish(mut self) -> (u32, String) {
        let status = self.child.wait().expect("wait for teesh");
        let _ = self.writer.lock().expect("lock pty writer").take();
        drop(self.master);

        if let Some(handle) = self.reader_thread.take() {
            let _ = handle.join();
        }

        let text = self.output.0.lock().expect("lock output").clone();
        (status.exit_code(), text)
    }
}

#[test]
fn edits_unicode_undo_redo_and_restores_terminal_on_ctrl_d() {
    let dir = TempDir::new("unicode_undo");
    let mut pty = PtySession::spawn(&dir.0, &dir.0.join("cfg"), &dir.0.join("data"));

    let pos = pty.wait_for("teesh> ", 0);
    pty.send("printf 'OUT:%s\\n' caféxyz".as_bytes());
    pty.send(b"\x7f\x7f\x7f");
    pty.send(b"!\x1a\x19\r");

    let pos = pty.wait_for("OUT:café!", pos);
    let _ = pty.wait_for("teesh> ", pos);

    pty.send(b"\x04");
    let (code, out) = pty.finish();
    assert_eq!(code, 0);
    assert!(
        out.contains("\x1b[?2004l"),
        "expected bracketed paste disable"
    );
    assert!(out.contains("\x1b[?25h"), "expected cursor show");
}

#[test]
fn handles_multiline_paste_and_ctrl_c_cancel() {
    let dir = TempDir::new("multiline_paste");
    let mut pty = PtySession::spawn(&dir.0, &dir.0.join("cfg"), &dir.0.join("data"));

    let pos = pty.wait_for("teesh> ", 0);
    pty.send(b"printf 'ML:%s\\n' 'lineA\r");
    let pos = pty.wait_for("... ", pos);

    pty.send(b"\x1b[200~lineB\nlineC'\x1b[201~\r");
    let pos = pty.wait_for("ML:lineA", pos);
    let pos = pty.wait_for("lineB", pos);
    let pos = pty.wait_for("lineC", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'SHOULD_NOT_RUN'\x03");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'ST:%s\\n' $status\r");
    let pos = pty.wait_for("ST:130", pos);
    let _ = pty.wait_for("teesh> ", pos);

    pty.send(b"\x04");
    let (code, out) = pty.finish();
    assert_eq!(code, 0);
    assert!(!out.contains("SHOULD_NOT_RUN\r\n"));
}

#[test]
fn persists_and_searches_history_across_pty_sessions() {
    let dir = TempDir::new("history");
    let cfg = dir.0.join("cfg");
    let data = dir.0.join("data");

    let mut s1 = PtySession::spawn(&dir.0, &cfg, &data);
    let pos = s1.wait_for("teesh> ", 0);
    s1.send(b"printf 'H:%s\\n' ALPHA_ONE\r");
    let pos = s1.wait_for("H:ALPHA_ONE", pos);
    let pos = s1.wait_for("teesh> ", pos);

    s1.send(b" printf 'H:%s\\n' SECRET_SPACE\r");
    let pos = s1.wait_for("H:SECRET_SPACE", pos);
    let pos = s1.wait_for("teesh> ", pos);

    s1.send(b"printf 'H:%s\\n' BETA_TWO\r");
    let pos = s1.wait_for("H:BETA_TWO", pos);
    let _ = s1.wait_for("teesh> ", pos);

    s1.send(b"\x04");
    assert_eq!(s1.finish().0, 0);

    let saved = fs::read_to_string(data.join("teeshell").join("history")).expect("read history");
    assert!(saved.contains("ALPHA_ONE"));
    assert!(saved.contains("BETA_TWO"));
    assert!(!saved.contains("SECRET_SPACE"));

    let mut s2 = PtySession::spawn(&dir.0, &cfg, &data);
    let pos = s2.wait_for("teesh> ", 0);
    s2.send(b"\x1b[A\r");
    let pos = s2.wait_for("H:BETA_TWO", pos);
    let pos = s2.wait_for("teesh> ", pos);

    s2.send(b"\x12alpha");
    let pos = s2.wait_for("ALPHA_ONE", pos);
    s2.send(b"\r");
    let pos = s2.wait_for("teesh> ", pos);
    s2.send(b"\r");
    let pos = s2.wait_for("H:ALPHA_ONE", pos);
    let _ = s2.wait_for("teesh> ", pos);

    s2.send(b"\x04");
    assert_eq!(s2.finish().0, 0);
}

#[test]
fn loads_custom_prompt_and_handles_terminal_resize() {
    let dir = TempDir::new("resize_cfg");
    let cfg = dir.0.join("cfg");
    let data = dir.0.join("data");
    fs::create_dir_all(cfg.join("teeshell")).expect("create cfg dir");
    fs::write(
        cfg.join("teeshell").join("config.toml"),
        "[prompt]\ntext = 'custom> '\n",
    )
    .expect("write config");

    let mut pty = PtySession::spawn(&dir.0, &cfg, &data);
    let pos = pty.wait_for("custom> ", 0);

    pty.resize(40, 12);
    pty.send(b"printf 'RS:%s\\n' RESIZED_OK\r");
    let pos = pty.wait_for("RS:RESIZED_OK", pos);
    let _ = pty.wait_for("custom> ", pos);

    pty.send(b"\x04");
    assert_eq!(pty.finish().0, 0);
}

#[test]
fn accepts_history_ghost_text_with_right_and_keeps_end_as_move() {
    let dir = TempDir::new("ghost_text");
    let mut pty = PtySession::spawn(&dir.0, &dir.0.join("cfg"), &dir.0.join("data"));

    let pos = pty.wait_for("teesh> ", 0);
    pty.send(b"printf 'G:%s\\n' ALPHA_HINT\r");
    let pos = pty.wait_for("G:ALPHA_HINT", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'W:%s_%s\\n' one two\r");
    let pos = pty.wait_for("W:one_two", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'G:%s\\n' AL\x1b[F\r");
    let pos = pty.wait_for("G:AL\r\n", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'G:%s\\n' ALP");
    let pos = pty.wait_for("HA_HINT", pos);
    pty.send(b"\x1b[C\r");
    let pos = pty.wait_for("G:ALPHA_HINT", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'W:%s_%s\\n'");
    let pos = pty.wait_for(" one two", pos);
    pty.send(b"\x1b[1;5C three\r");
    let pos = pty.wait_for("W:one_three", pos);
    let _ = pty.wait_for("teesh> ", pos);

    pty.send(b"\x04");
    let (code, out) = pty.finish();
    assert_eq!(code, 0);
    assert!(
        out.contains("\x1b[90m"),
        "expected muted dark-gray ANSI escape for ghost text"
    );
}

#[test]
fn completes_paths_variables_cycles_menu_and_cancels_with_ctrl_c() {
    let dir = TempDir::new("completion_pty");
    fs::create_dir_all(dir.0.join("alpha_one")).expect("mkdir alpha_one");
    fs::create_dir_all(dir.0.join("alpha_two")).expect("mkdir alpha_two");
    fs::write(dir.0.join("my file.txt"), "hi").expect("write space file");

    let mut pty = PtySession::spawn(&dir.0, &dir.0.join("cfg"), &dir.0.join("data"));
    let pos = pty.wait_for("teesh> ", 0);

    pty.send(b"printf 'F:%s\\n' my\t\r");
    let pos = pty.wait_for("F:my file.txt", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"cd al\t");
    let pos = pty.wait_for("pha_two/", pos);
    pty.send(b"\t");
    let pos = pty.wait_for("\x1b[1;7;36mpha_two/", pos);
    pty.send(b"\x1b[Z");
    let pos = pty.wait_for("\x1b[1;7;36mpha_one/", pos);
    pty.send(b"\t");
    let pos = pty.wait_for("\x1b[1;7;36mpha_two/", pos);
    pty.send(b"\r");
    let pos = pty.wait_for("alpha_two/", pos);
    pty.send(b"\r");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'PWD:%s\\n' $PWD\r");
    let pos = pty.wait_for("alpha_two", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"cd ..\r");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'K:%s\\n' al\t");
    let pos = pty.wait_for("pha_two/", pos);
    pty.send(b"\x03X\r");
    let pos = pty.wait_for("K:alX", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"set MY_CUSTOM_TOKEN ok_val\r");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"printf 'V:%s\\n' ${MCT\t\r");
    let pos = pty.wait_for("V:ok_val", pos);
    let _ = pty.wait_for("teesh> ", pos);

    pty.send(b"\x04");
    let (code, out) = pty.finish();
    assert_eq!(code, 0);
    assert!(
        out.contains("\x1b[1;32m"),
        "expected bold green ANSI escape for builtins"
    );
    assert!(
        out.contains("\x1b[32m"),
        "expected green ANSI escape for valid external commands"
    );
}

#[test]
fn edits_multiline_blocks_and_completes_function_and_alias() {
    let dir = TempDir::new("blocks_pty");
    let mut pty = PtySession::spawn(&dir.0, &dir.0.join("cfg"), &dir.0.join("data"));

    let pos = pty.wait_for("teesh> ", 0);
    pty.send(b"function greet_user\r");
    let pos = pty.wait_for("... ", pos);
    pty.send(b"printf 'HI:%s\\n' $argv[1]\r");
    let pos = pty.wait_for("... ", pos);
    pty.send(b"end\r");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"alias hi_alias 'greet_user from_alias'\r");
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"greet_u\tWorld\r");
    let pos = pty.wait_for("HI:World", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"hi_al\t\r");
    let pos = pty.wait_for("HI:from_alias", pos);
    let pos = pty.wait_for("teesh> ", pos);

    pty.send(b"if test 1 -eq 1\r");
    let pos = pty.wait_for("... ", pos);
    pty.send(b"printf 'IF:OK\\n'\r");
    let pos = pty.wait_for("... ", pos);
    pty.send(b"end\r");
    let pos = pty.wait_for("IF:OK", pos);
    let _ = pty.wait_for("teesh> ", pos);

    pty.send(b"\x04");
    let (code, out) = pty.finish();
    assert_eq!(code, 0);
    assert!(
        out.contains("\x1b[1;34m"),
        "expected bold blue ANSI escape for block keywords"
    );
}
