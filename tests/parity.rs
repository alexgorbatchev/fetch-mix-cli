//! The machine interface that callers such as engine-cli rely on.
mod common;
use common::command;
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::{Command, Output},
};

/// An isolated home whose PATH holds stand-ins for the three tools.
struct Fixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let directory = common::scratch();
        let root = directory.path().canonicalize().unwrap();
        let bin = root.join("bin");
        std::fs::create_dir(&bin).unwrap();
        let tool = common::track_fixture(&root);
        for name in ["fetch-track", "yt-dlp", "ffmpeg"] {
            let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
            std::fs::copy(&tool, bin.join(name)).unwrap();
        }
        Self {
            _directory: directory,
            root,
        }
    }
    fn run(&self) -> Command {
        let mut command = command();
        command
            .current_dir(&self.root)
            .env("HOME", &self.root)
            .env("XDG_DATA_HOME", self.root.join("data"))
            .env("XDG_CACHE_HOME", self.root.join("cache"))
            .env("PATH", self.root.join("bin"));
        command
    }
    fn mix(&self, url: &str, args: &[&str]) -> Output {
        self.run()
            .args(["--json", "--no-cache", "--out-dir"])
            .arg(self.root.join("mix"))
            .args(args)
            .args(["--", url])
            .output()
            .unwrap()
    }
}
fn page(text: &'static str) -> common::Http {
    common::Http::new(move |request| {
        request
            .respond(tiny_http::Response::from_string(text))
            .unwrap()
    })
}
/// The one JSON document on stdout.
fn document(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|error| {
        panic!(
            "{error}: {} / {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

#[test]
fn invalid_requests_return_one_error_document() {
    let fixture = Fixture::new();
    for args in [
        vec!["--json"],
        vec!["--json", "youtube"],
        vec!["--list-candidates"],
        vec!["--json", "ai", "inspect"],
        vec!["--json", "ai", "inspect", "unknown"],
        vec!["--json", "--candidate-url", "file:///etc/passwd", "query"],
        vec!["--json", "--candidate-url", "https://user@example.org", "q"],
        vec!["--json", "--llm-provider", "unknown", "query"],
        vec!["--json", "--sources", "elsewhere", "query"],
        vec!["--json", "--progress-target", "nowhere", "query"],
        vec!["--json", "--progress-target", "tcp://127.0.0.1:1", "query"],
        vec!["--json", "youtube", "--list-candidates", "not a video"],
        vec!["--json", "youtube", "--dry-run", "not a video"],
    ] {
        let output = fixture.run().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(1), "{args:?}");
        let result = document(&output);
        assert_eq!(result["status"], "error", "{args:?}");
        assert!(!result["error"].as_str().unwrap().is_empty());
        assert_eq!(
            String::from_utf8_lossy(&output.stderr)
                .matches("ERR:")
                .count(),
            1,
            "{args:?}"
        );
    }
    for args in [
        vec!["ai", "inspect", "unknown"],
        vec!["--sources", "x", "q"],
    ] {
        let output = fixture.run().args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn candidates_are_listed_without_dependencies_or_extraction() {
    let fixture = Fixture::new();
    std::fs::remove_dir_all(fixture.root.join("bin")).unwrap();
    for (args, title, url) in [
        (
            vec!["https://example.org/my-set"],
            "My Set",
            "https://example.org/my-set",
        ),
        (
            vec!["--json", "--dry-run", "https://youtu.be/V19eCd8Odo8"],
            "https://youtu.be/V19eCd8Odo8",
            "https://www.youtube.com/watch?v=V19eCd8Odo8",
        ),
        (
            vec![
                "--candidate-url",
                "https://www.1001tracklists.com/tracklist/1/x-y.html",
                "ignored",
            ],
            "X Y",
            "https://www.1001tracklists.com/tracklist/1/x-y.html",
        ),
    ] {
        let output = fixture
            .run()
            .arg("--list-candidates")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(
            document(&output),
            json!({"status":"success","candidates":[{"title":title,"url":url}]})
        );
    }
    assert!(!fixture.root.join("data").exists());
}

#[test]
fn previews_and_downloads_return_the_whole_mix() {
    let fixture = Fixture::new();
    let server = page("<h1>Tracklist</h1><p>00:30 M - Song</p><p>01:00 ID - ID</p>");
    let url = format!("{}/live-set", server.url);
    let preview = fixture.mix(&url, &["--dry-run"]);
    assert!(preview.status.success());
    assert_eq!(
        document(&preview),
        json!({"status":"preview","title":"Live Set","source_url":url,
            "tracks":[{"index":1,"artist":"M","title":"Song","timestamp":"00:30","status":"planned"}],
            "skipped":[{"timestamp":"01:00","rawText":"ID - ID","reason":"unidentified track placeholder"}]})
    );
    assert!(!fixture.root.join("mix").exists());

    let args = fixture.root.join("args");
    let output = fixture
        .run()
        .env("FETCH_MIX_FIXTURE_ARGS", &args)
        .args(["--json", "--no-cache", "--sources", "bandcamp"])
        .args(["--candidate-url", &url, "--out-dir"])
        .arg(fixture.root.join("mix"))
        .arg("ignored query")
        .output()
        .unwrap();
    assert!(output.status.success());
    let result = document(&output);
    let file = fixture.root.join("mix/01 - chosen.flac");
    assert_eq!(result["status"], "success");
    assert_eq!(result["source_url"], url);
    assert_eq!(
        result["tracks"],
        json!([{"index":1,"artist":"M","title":"Song","timestamp":"00:30","status":"completed","output_file":file}])
    );
    let args = std::fs::read_to_string(args).unwrap();
    assert!(args.contains("--sources\nbandcamp"), "{args}");
    assert!(args.ends_with("--\nM - Song"), "{args}");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(stderr.contains("status: complete\ndownloaded: 1\nfailed: 0"));
    assert!(stderr.contains("Output Directory: ~/mix"), "{stderr}");
    assert!(stderr.contains("[01/01] Fetching track: M - Song [00:30]"));

    let manifest = fixture.root.join("mix/mix_manifest.json");
    let saved: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(saved["tracks"][0]["bandwidthHz"], 20000);
    assert!(saved["tracks"][0].get("error").is_none());
    let output = fixture.mix(&url, &[]);
    assert!(output.status.success());
    assert_eq!(document(&output)["tracks"][0]["status"], "completed");

    // A manifest that cannot be trusted is kept.
    std::fs::write(&manifest, "{").unwrap();
    let output = fixture.mix(&url, &[]);
    assert_eq!(output.status.code(), Some(1));
    let result = document(&output);
    assert_eq!(result["status"], "error");
    assert_eq!(result["tracks"], json!([]));
    assert!(result["error"].as_str().unwrap().contains("--out-dir"));
    assert_eq!(std::fs::read(&manifest).unwrap(), b"{");
    let mut broken = saved.clone();
    broken["tracks"][0]["status"] = "strange".into();
    std::fs::write(&manifest, broken.to_string()).unwrap();
    let error = document(&fixture.mix(&url, &[]))["error"].to_string();
    assert!(error.contains("unknown status"), "{error}");
    let mut broken = saved;
    broken["tracks"][0]["actualFile"] = "../elsewhere".into();
    std::fs::write(&manifest, broken.to_string()).unwrap();
    let error = document(&fixture.mix(&url, &[]))["error"].to_string();
    assert!(error.contains("outside the directory"), "{error}");
}

#[test]
fn failed_tracks_and_playlists_leave_a_partial_result() {
    let fixture = Fixture::new();
    let server = page("<h1>Tracklist</h1><p>A - B</p>");
    let url = format!("{}/set", server.url);
    let failed = fixture
        .run()
        .env("FETCH_MIX_FIXTURE_MODE", "fail")
        .args(["--json", "--no-cache", "--out-dir", "mix", &url])
        .output()
        .unwrap();
    assert_eq!(failed.status.code(), Some(1));
    let result = document(&failed);
    assert_eq!(result["status"], "partial");
    assert_eq!(
        result["tracks"],
        json!([{"index":1,"artist":"A","title":"B","status":"failed","error":"native fixture failed"}])
    );
    let stderr = String::from_utf8_lossy(&failed.stderr).into_owned();
    assert!(stderr.contains("ERR: failed to download track \"A - B\": native fixture failed"));
    assert!(stderr.contains("status: error\ndownloaded: 0\nfailed: 1"));

    let playlist = fixture.root.join("mix/playlist.m3u");
    std::fs::remove_file(&playlist).unwrap();
    std::fs::create_dir(&playlist).unwrap();
    let output = fixture
        .run()
        .args(["--no-cache", "--progress-target", "stdout"])
        .args(["--out-dir", "mix", &url])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let last: Value = serde_json::from_str(
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .last()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(last["type"], "complete");
    assert_eq!(last["summary"]["downloaded"], 1);
    assert_eq!(last["summary"]["failed"], 0);
    assert!(
        last["error"]
            .as_str()
            .unwrap()
            .starts_with("generating playlist: ")
    );
}

/// The overall percentage covers the mix; a track only moves its own share.
#[test]
fn progress_describes_the_whole_mix() {
    let fixture = Fixture::new();
    let server = page("<h1>Tracklist</h1><p>A - B</p>");
    let output = fixture
        .run()
        .env("FETCH_MIX_PROGRESS_TARGET", "stdout://")
        .args(["--no-cache", &format!("{}/set", server.url)])
        .output()
        .unwrap();
    assert!(output.status.success());
    let events: Vec<Value> = String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let mut reached = 0.0;
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["sequence"], index + 1);
        assert_eq!(event["job_id"], events[0]["job_id"]);
        let percent = event["percent"].as_f64().unwrap();
        assert!(percent >= reached, "{events:#?}");
        assert_eq!(percent == 100.0, index + 1 == events.len());
        reached = percent;
    }
    assert!(!events[0]["job_id"].as_str().unwrap().is_empty());
    assert_ne!(events[0]["job_id"], "child");
    let child = events
        .iter()
        .find(|event| event["future_field"] == "retained")
        .unwrap();
    assert_eq!(child["percent"], 10.0 + 89.0 * 0.37);
    assert_eq!(child["track"]["index"], 1);
    let kinds: Vec<_> = events
        .iter()
        .map(|event| event["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds.first(), Some(&"phase_start"));
    assert_eq!(kinds.last(), Some(&"complete"));
    assert!(kinds.contains(&"track_start") && kinds.contains(&"track_complete"));
    // Relative directories stay relative.
    assert_eq!(events.last().unwrap()["summary"]["target_dir"], "Set");

    let output = fixture
        .run()
        .args(["--no-cache", "--dry-run", "--progress-target", "stdout"])
        .arg("http://127.0.0.1:1/unreachable")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let text = String::from_utf8(output.stdout).unwrap();
    let last: Value = serde_json::from_str(text.lines().last().unwrap()).unwrap();
    assert_eq!(last["type"], "error");
    assert_eq!(last["phase"], "scrape");
}

#[test]
fn providers_are_structured() {
    let fixture = Fixture::new();
    let output = fixture
        .run()
        .env("OPENAI_API_KEY", "private")
        .env("GROQ_API_KEY", "private")
        .args(["--json", "ai", "list"])
        .output()
        .unwrap();
    let list = document(&output);
    let providers = list["providers"].as_array().unwrap();
    assert_eq!(providers.len(), 9);
    assert_eq!(
        providers[3],
        json!({"ID":"openai","Name":"OpenAI","DefaultModel":"gpt-4o-mini","EnvVar":"OPENAI_API_KEY","Status":"WILL BE USED","Active":true,"IsDefault":true})
    );
    assert_eq!(providers[7]["Status"], "Detected");
    assert_eq!(providers[7]["IsDefault"], false);
    let output = fixture
        .run()
        .args(["ai", "get", "Ollama (local)", "--json"])
        .output()
        .unwrap();
    assert_eq!(document(&output)["ID"], "ollama");
    let human = fixture.run().env("AGENT", "0").arg("ai").output().unwrap();
    assert!(String::from_utf8_lossy(&human.stdout).contains("Default model"));
}

#[test]
fn dependencies_are_structured() {
    let fixture = Fixture::new();
    let output = fixture.run().args(["--json", "deps"]).output().unwrap();
    assert!(output.status.success());
    let report = document(&output);
    assert_eq!(report["status"], "ok");
    assert_eq!(report["changed"], json!([]));
    assert_eq!(
        report["dependencies"][0],
        json!({"name":"fetch-track","minVersion":"1.4.0","detectedVersion":"2026.10.14","installed":true,"satisfied":true})
    );
    let output = fixture
        .run()
        .args(["--json", "deps", "install", "unknown"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = document(&output);
    assert_eq!(report["status"], "error");
    assert_eq!(report["dependencies"].as_array().unwrap().len(), 3);
    assert!(report["error"].as_str().unwrap().contains("unknown"));
    let output = fixture
        .run()
        .args(["deps", "install", "unknown"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));

    let human = |args: &[&str]| {
        let output = fixture.run().env("AGENT", "0").args(args).output().unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let text = human(&["deps"]);
    assert!(
        text.contains("yt-dlp: 2026.10.14 (min 2024.08.01) [OK]"),
        "{text}"
    );
    assert!(human(&["deps", "install"]).contains("already satisfied"));
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    std::fs::remove_file(fixture.root.join("bin").join(name)).unwrap();
    let text = human(&["deps"]);
    assert!(text.contains("ffmpeg: missing in PATH [FAIL]"), "{text}");
    let output = fixture.run().args(["--json", "deps"]).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    let report = document(&output);
    assert_eq!(report["dependencies"][2]["satisfied"], false);
    assert!(report["error"].as_str().unwrap().contains("ffmpeg"));

    // JSON callers are never prompted, even in human mode.
    let output = fixture
        .run()
        .env("AGENT", "0")
        .args(["--json", "http://127.0.0.1:1/set"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(document(&output)["status"], "error");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("[y/N]"));
}

#[cfg(unix)]
#[test]
fn an_outdated_tool_is_reported_and_batch_failures_are_collected() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    let script = |name: &str, text: &str| {
        let path = fixture.root.join("bin").join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script("ffmpeg", "echo 'ffmpeg version 3.0'");
    for name in ["apt-get", "brew"] {
        script(name, "echo 'no packages' >&2; exit 1");
    }
    let verify = |agent: &str| {
        let output = fixture
            .run()
            .env("AGENT", agent)
            .arg("deps")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    assert!(verify("1").contains("ffmpeg: fail (version 3.0, min 4.4)\nstatus: error"));
    assert!(verify("0").contains("ffmpeg: 3.0 (min 4.4) [FAIL]"));
    for args in [
        vec!["--auto-install", "http://127.0.0.1:1/set"],
        vec!["deps", "install"],
    ] {
        let output = fixture.run().args(args).output().unwrap();
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(stderr.contains("ffmpeg: "), "{stderr}");
    }
}

fn release_server(version: &'static str) -> common::Http {
    let archive = common::archive("fetch-mix", b"#!/bin/sh\nprintf '9.0.0\\n'\n");
    common::Http::new(move |request| {
        if request.url().ends_with("/latest") {
            let location = format!("/owner/mix/releases/tag/v{version}");
            let header = tiny_http::Header::from_bytes("Location", location).unwrap();
            request
                .respond(tiny_http::Response::empty(302).with_header(header))
                .unwrap()
        } else if version == "8.0.0" {
            request.respond(tiny_http::Response::empty(404)).unwrap()
        } else {
            request
                .respond(tiny_http::Response::from_data(archive.clone()))
                .unwrap()
        }
    })
}
#[test]
fn upgrades_are_structured() {
    let fixture = Fixture::new();
    let copy = fixture
        .root
        .join(format!("fetch-mix{}", std::env::consts::EXE_SUFFIX));
    let upgrade = |server: &common::Http, agent: &str, args: &[&str]| {
        Command::new(&copy)
            .args(args)
            .env("AGENT", agent)
            .env("FETCH_MIX_RUST_RELEASE_BASE_URL", &server.url)
            .env("FETCH_MIX_RUST_RELEASE_OWNER", "owner")
            .env("FETCH_MIX_RUST_RELEASE_REPO", "mix")
            .output()
            .unwrap()
    };
    let install = || std::fs::copy(env!("CARGO_BIN_EXE_fetch-mix"), &copy).unwrap();
    install();
    let current = env!("CARGO_PKG_VERSION");
    let same = release_server("0.0.1");
    let output = upgrade(&same, "1", &["--json", "self", "upgrade"]);
    assert_eq!(
        document(&output),
        json!({"status":"current","version":current})
    );
    let output = upgrade(&same, "1", &["self", "upgrade"]);
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        format!("status: current\nversion: {current}\n")
    );
    let output = upgrade(&same, "0", &["self", "upgrade"]);
    assert!(String::from_utf8_lossy(&output.stdout).contains("already up to date"));
    let missing = release_server("8.0.0");
    let output = upgrade(&missing, "1", &["--json", "self", "upgrade"]);
    assert_eq!(output.status.code(), Some(1));
    let report = document(&output);
    assert_eq!(report["status"], "error");
    assert_eq!(report["version"], current);
    assert!(!report["error"].as_str().unwrap().is_empty());
    let output = upgrade(&missing, "1", &["self", "upgrade"]);
    assert_eq!(output.status.code(), Some(1));
    let newer = release_server("9.0.0");
    let output = upgrade(&newer, "1", &["--json", "self", "upgrade"]);
    assert_eq!(document(&output), json!({"status":"ok","version":"9.0.0"}));
    install();
    let output = upgrade(&newer, "0", &["self", "upgrade"]);
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Upgraded fetch-mix to version 9.0.0")
    );
}

#[test]
fn human_output_narrates_previews_and_downloads() {
    let fixture = Fixture::new();
    let server = page("<h1>Tracklist</h1><p>1:00:30 A - B</p><p>Intro - Talk</p>");
    let url = format!("{}/set", server.url);
    let run = |mode: &str, args: &[&str]| {
        let output = fixture
            .run()
            .env("AGENT", "0")
            .env("FETCH_MIX_FIXTURE_MODE", mode)
            .args(["--no-cache"])
            .args(args)
            .arg(&url)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let text = run("", &["--dry-run"]);
    for expected in [
        "DRY RUN PREVIEW",
        "Target Directory  : Set/",
        "  [01:00:30] 01 - A - B",
        "Skipped / Non-Track Items (1):\n  - Intro - Talk (intro marker)",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    let text = run("fail", &[]);
    assert!(text.contains("  [ERROR] Failed to download track \"A - B\": native fixture failed"));
    assert!(text.contains("Failed Tracks (1):\n  - [01/01] A - B (native fixture failed)"));
    let text = run("", &[]);
    for expected in [
        "  - Searching sources: youtube,soundcloud",
        "  - Downloading audio stream & artwork...",
        "  - Inspecting audio quality & spectrum...",
        "  - Enriching metadata & cover art...",
        "  - Selected: \"Chosen\" [youtube 2:01]",
        "  - Quality: full (20 kHz) | Gain Offset: -2.5 dB",
        "  - Metadata: \"Song\" (Album, 2020)",
        "  [OK] Completed: 01 - chosen.flac",
        "Download Process Finished!",
        "  Downloaded: 1 tracks",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(run("", &[]).contains("Skipping already downloaded track: 01 - chosen.flac"));
}

/// A preview runs a yt-dlp that only fetch-mix manages.
#[cfg(unix)]
#[test]
fn previews_run_managed_tools() {
    use std::os::unix::fs::PermissionsExt;
    let fixture = Fixture::new();
    std::fs::remove_file(fixture.root.join("bin/yt-dlp")).unwrap();
    let managed = fixture.root.join("data/fetch-mix/bin");
    std::fs::create_dir_all(&managed).unwrap();
    let ran = fixture.root.join("ran");
    let script = managed.join("yt-dlp");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) echo 2026.01.01; exit 0;; esac\necho ran > '{}'\nprintf '%s\\n' '{{\"title\":\"Set\",\"comments\":null}}'\n",
            ran.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let output = fixture
        .run()
        .args(["--json", "--no-cache", "--dry-run", "V19eCd8Odo8"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(ran.exists(), "{}", document(&output));
    assert!(
        document(&output)["error"]
            .as_str()
            .unwrap()
            .contains("no comments found")
    );
}

/// A second interrupt does not leave behind a child that ignores the first.
#[cfg(unix)]
#[test]
fn a_second_interrupt_kills_running_groups() {
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let started = fixture.root.join("started");
    let member = fixture.root.join("member");
    let term = fixture.root.join("term");
    let script = fixture.root.join("bin/yt-dlp");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) echo 2026.01.01; exit 0;; esac\ntrap 'echo term > \"{}\"' TERM\n(trap '' TERM; exec sleep 60) &\nprintf %s $! > '{}'\nprintf %s $$ > '{}.tmp'\nmv '{started}.tmp' '{started}'\nwhile :; do sleep 0.1; done\n",
            term.display(),
            member.display(),
            started.display(),
            started = started.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let wait = |what: &std::path::Path| {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !what.exists() {
            assert!(Instant::now() < deadline, "{} is missing", what.display());
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let mut child = fixture
        .run()
        .args(["--dry-run", "--no-cache", "youtube", "V19eCd8Odo8"])
        .env(
            "PATH",
            format!("{}:/bin:/usr/bin", fixture.root.join("bin").display()),
        )
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let process = child.id() as libc::pid_t;
    wait(&started);
    let read = |path: &std::path::Path| -> libc::pid_t {
        std::fs::read_to_string(path).unwrap().parse().unwrap()
    };
    let (leader, member) = (read(&started), read(&member));
    let interrupt = || assert_eq!(unsafe { libc::kill(process, libc::SIGINT) }, 0);
    interrupt();
    wait(&term);
    let second = Instant::now();
    interrupt();
    let status = child.wait().unwrap();
    let elapsed = second.elapsed();
    let deadline = Instant::now() + Duration::from_secs(2);
    let alive = || unsafe { libc::kill(-leader, 0) == 0 };
    while alive() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let survived = alive();
    if survived {
        unsafe {
            libc::kill(-leader, libc::SIGKILL);
        }
    }
    assert!(!survived, "group {leader} with member {member} survived");
    assert_eq!(status.code(), Some(130));
    assert!(elapsed < Duration::from_secs(3), "{elapsed:?}");
}
