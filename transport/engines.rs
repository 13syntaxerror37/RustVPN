//! Resolve and validate upstream engine versions before the unprivileged build.
#[allow(dead_code)]
#[path = "../core/src/json.rs"]
mod json;

use std::{collections::BTreeMap, fs, io::ErrorKind, path::Path, process::{Command, ExitCode}};

const API: &str = "https://api.github.com/repos";
const CRATES: &str = "https://crates.io/api/v1/crates";
const GO_PROXY: &str = "https://proxy.golang.org";
const USQUE: &str = "Diniboy1123/usque";
const LYREBIRD: &str = "gitlab.torproject.org/tpo/anti-censorship/pluggable-transports/lyrebird";
const MAX_RESPONSE: usize = 256 * 1024;
const USAGE: &str = concat!(
    "Usage: ./install.sh [--pinned | --update-engine ENGINE... | --reset-engine ENGINE...]\n",
    "Engines: openvpn3 gotatun usque lyrebird arti quinn rustls"
);

#[derive(Clone, Copy)]
enum Source {
    /// OpenVPN 3 Core: the head of the upstream `released` branch.
    OpenVpn,
    /// A GitHub release tag that names a Rust crate (GotaTun).
    GitHubTag(&'static str),
    /// usque: a GitHub release tag together with the commit it names.
    Usque,
    /// A Go module, resolved through the Go module proxy.
    GoModule(&'static str),
    /// A crates.io crate, resolved to its newest stable release.
    Crate(&'static str),
}

struct Engine {
    id: &'static str,
    cmake: &'static str,
    source: Source,
    /// The bundled selection. Empty means the requirement in the source tree.
    default: &'static str,
    /// Checked by a plain `./install.sh`. Libraries change only when named.
    automatic: bool,
}

const ENGINES: [Engine; 7] = [
    Engine { id: "openvpn3", cmake: "RUSTVPN_OPENVPN3_REV", source: Source::OpenVpn,
        default: "4f3bdef73245d4ee9e8216c5d65baccc9568f6ef", automatic: true },
    Engine { id: "gotatun", cmake: "RUSTVPN_GOTATUN_TAG", source: Source::GitHubTag("mullvad/gotatun"),
        default: "v0.11.0", automatic: true },
    Engine { id: "usque", cmake: "RUSTVPN_USQUE_TAG", source: Source::Usque, default: "v4.2.1", automatic: true },
    Engine { id: "lyrebird", cmake: "RUSTVPN_LYREBIRD_VERSION", source: Source::GoModule(LYREBIRD),
        default: "", automatic: false },
    Engine { id: "arti", cmake: "RUSTVPN_ARTI_VERSION", source: Source::Crate("arti-client"),
        default: "", automatic: false },
    Engine { id: "quinn", cmake: "RUSTVPN_QUINN_VERSION", source: Source::Crate("quinn"), default: "", automatic: false },
    Engine { id: "rustls", cmake: "RUSTVPN_RUSTLS_VERSION", source: Source::Crate("rustls"), default: "", automatic: false },
];
const USQUE_REV: (&str, &str, &str) = ("usque_rev", "RUSTVPN_USQUE_REV", "6aa03fc97d12848dce34eedbd187fb1077b5d1ea");

fn sha(value: &str) -> Result<&str, String> {
    if value.len() == 40 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Ok(value);
    }
    Err("Invalid upstream Git revision".into())
}

fn numeric(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn tag(value: &str) -> Result<&str, String> {
    match value.strip_prefix('v') {
        Some(version) if numeric(version) => Ok(value),
        _ => Err("Invalid upstream release tag".into()),
    }
}

/// A stable crate release such as `0.23.31`.
fn crate_version(value: &str) -> Result<&str, String> {
    if numeric(value) { Ok(value) } else { Err("Invalid crate version".into()) }
}

/// A Go module version: a release tag or a pseudo-version such as
/// `v0.0.0-20260115133752-0b10edbb61e0`.
fn module_version(value: &str) -> Result<&str, String> {
    let valid = value.len() <= 64 && value.strip_prefix('v').is_some_and(|version| {
        let (release, suffix) = version.split_once('-').unwrap_or((version, ""));
        numeric(release) && suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    });
    if valid { Ok(value) } else { Err("Invalid Go module version".into()) }
}

fn valid<'a>(engine: &Engine, value: &'a str) -> Result<&'a str, String> {
    if value.is_empty() && engine.default.is_empty() { return Ok(value); }
    match engine.source {
        Source::OpenVpn => sha(value),
        Source::GitHubTag(_) | Source::Usque => tag(value),
        Source::GoModule(_) => module_version(value),
        Source::Crate(_) => crate_version(value),
    }
}

fn field<'a>(data: &'a json::Json, path: &[&str]) -> Result<&'a str, String> {
    path.iter().try_fold(data, |value, name| value.get(name))
        .and_then(json::Json::text)
        .ok_or_else(|| format!("Missing {}", path.join(".")))
}

fn upstream(url: &str) -> Result<json::Json, String> {
    // crates.io rejects requests that do not name the client.
    let output = Command::new("curl").args([
        "--disable", "--fail", "--silent", "--show-error", "--proto", "=https", "--max-time", "10",
        "--user-agent", "RustVPN", "--max-filesize", &MAX_RESPONSE.to_string(), url,
    ]).output().map_err(|error| format!("Could not run curl: {error}"))?;
    if !output.status.success() {
        return Err(format!("{url}: {}", String::from_utf8_lossy(&output.stderr).trim()));
    }
    json::parse_bounded(std::str::from_utf8(&output.stdout).map_err(|error| error.to_string())?, MAX_RESPONSE)
}

fn upstream_latest(engine: &Engine) -> Result<(String, Option<String>), String> {
    match engine.source {
        Source::OpenVpn => {
            let data = upstream(&format!("{API}/OpenVPN/openvpn3/git/ref/heads/released"))?;
            Ok((sha(field(&data, &["object", "sha"])?)?.into(), None))
        }
        Source::GitHubTag(repository) => {
            let data = upstream(&format!("{API}/{repository}/releases/latest"))?;
            Ok((tag(field(&data, &["tag_name"])?)?.into(), None))
        }
        Source::Usque => {
            let data = upstream(&format!("{API}/{USQUE}/releases/latest"))?;
            let release = tag(field(&data, &["tag_name"])?)?;
            let mut reference = upstream(&format!("{API}/{USQUE}/git/ref/tags/{release}"))?;
            if field(&reference, &["object", "type"])? == "tag" {
                let revision = sha(field(&reference, &["object", "sha"])?)?;
                reference = upstream(&format!("{API}/{USQUE}/git/tags/{revision}"))?;
            }
            if field(&reference, &["object", "type"])? != "commit" {
                return Err("The usque release tag did not resolve to a commit".into());
            }
            Ok((release.into(), Some(sha(field(&reference, &["object", "sha"])?)?.into())))
        }
        Source::GoModule(module) => {
            let data = upstream(&format!("{GO_PROXY}/{module}/@latest"))?;
            Ok((module_version(field(&data, &["Version"])?)?.into(), None))
        }
        Source::Crate(name) => {
            let data = upstream(&format!("{CRATES}/{name}?include=default_version"))?;
            Ok((crate_version(field(&data, &["crate", "default_version"])?)?.into(), None))
        }
    }
}

fn save(path: &Path, text: &str) -> Result<(), std::io::Error> {
    if fs::read_to_string(path).as_deref().ok() == Some(text) {
        return Ok(());
    }
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temporary, text)?;
    fs::rename(temporary, path)
}

fn engine(id: &str) -> Result<&'static Engine, String> {
    ENGINES.iter().find(|engine| engine.id == id).ok_or_else(|| format!("Unknown engine: {id}\n{USAGE}"))
}

enum Plan { Check(Vec<&'static Engine>, bool), Reset(Vec<&'static Engine>) }

fn plan(args: &[String]) -> Result<Plan, String> {
    let named = |ids: &[String]| -> Result<Vec<&'static Engine>, String> {
        if ids.is_empty() { return Err(USAGE.into()); }
        let mut selected: Vec<&'static Engine> = Vec::new();
        for id in ids {
            let engine = engine(id)?;
            if !selected.iter().any(|known| known.id == engine.id) { selected.push(engine); }
        }
        Ok(selected)
    };
    match args {
        [] => Ok(Plan::Check(ENGINES.iter().filter(|engine| engine.automatic).collect(), false)),
        [flag] if flag == "--pinned" => Ok(Plan::Check(Vec::new(), false)),
        [flag, ids @ ..] if flag == "--update-engine" => Ok(Plan::Check(named(ids)?, true)),
        [flag, ids @ ..] if flag == "--reset-engine" => Ok(Plan::Reset(named(ids)?)),
        _ => Err(USAGE.into()),
    }
}

fn load(cache: &Path) -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let mut selected: BTreeMap<String, String> = ENGINES.iter()
        .map(|engine| (engine.id.to_owned(), engine.default.to_owned())).collect();
    selected.insert(USQUE_REV.0.into(), USQUE_REV.2.into());
    let text = match fs::read_to_string(cache) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(selected),
        Err(error) => return Err(error.into()),
    };
    let data = json::parse(&text)?;
    for engine in &ENGINES {
        // Selections saved before an engine was listed keep its bundled version.
        let saved = match field(&data, &[engine.id]) {
            Ok(value) => valid(engine, value)?,
            Err(_) if engine.default.is_empty() => continue,
            Err(error) => return Err(error.into()),
        };
        selected.insert(engine.id.into(), saved.into());
    }
    selected.insert(USQUE_REV.0.into(), sha(field(&data, &[USQUE_REV.0])?)?.into());
    Ok(selected)
}

fn run(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    let plan = plan(args)?;
    let cache = Path::new("build/engines.json");
    let mut current = load(cache)?;
    match plan {
        Plan::Reset(engines) => for engine in engines {
            current.insert(engine.id.into(), engine.default.into());
            if engine.id == "usque" { current.insert(USQUE_REV.0.into(), USQUE_REV.2.into()); }
        },
        Plan::Check(selected, strict) => {
            let updates = std::thread::scope(|scope| {
                selected.iter().map(|&engine| (engine, scope.spawn(move || upstream_latest(engine))))
                    .collect::<Vec<_>>().into_iter()
                    .map(|(engine, thread)| (engine, thread.join().expect("engine check panicked")))
                    .collect::<Vec<_>>()
            });
            for (engine, result) in updates {
                match (engine.source, result) {
                    (Source::Usque, Ok((version, Some(revision)))) => {
                        current.insert(engine.id.into(), version);
                        current.insert(USQUE_REV.0.into(), revision);
                    }
                    (Source::Usque, Ok(_)) => return Err("The usque check did not report a revision".into()),
                    (_, Ok((version, _))) => { current.insert(engine.id.into(), version); }
                    (_, Err(error)) if strict => return Err(format!("Could not update {}: {error}", engine.id).into()),
                    (_, Err(error)) => eprintln!("Could not check {}: {error}. Keeping its saved or bundled version.", engine.id),
                }
            }
        }
    }
    let saved: Vec<_> = current.iter().filter(|(_, version)| !version.is_empty())
        .map(|(id, version)| format!("  \"{id}\": \"{version}\"")).collect();
    save(cache, &format!("{{\n{}\n}}\n", saved.join(",\n")))?;
    let line = |name: &str, version: &str|
        format!("set({name} \"{version}\" CACHE STRING \"Selected upstream engine\" FORCE)\n");
    let mut config: String = ENGINES.iter().map(|engine| line(engine.cmake, &current[engine.id])).collect();
    config.push_str(&line(USQUE_REV.1, &current[USQUE_REV.0]));
    save(Path::new("build/engines.cmake"), &config)?;
    Ok(())
}

fn main() -> ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => { eprintln!("{error}"); ExitCode::FAILURE }
    }
}
