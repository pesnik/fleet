//! Putting Fleet on another machine, for one user and without sudo.
//!
//! The machine downloads this Fleet's own release and checks it against the
//! checksum published with it. If it can't, this computer fetches the same file
//! and sends it. Nothing is put in place before it has started there once, and
//! no shell profile is touched: Fleet looks in `~/.local/bin` by itself.

use crate::machines::{sh, talk_with};
use anyhow::{anyhow, bail, Context, Result};
use fleet_core::machine::{clean_text, Way};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES: &str = "https://github.com/pesnik/fleet/releases/download";
/// Where it goes when there is none yet.
pub const PLACE: &str = "~/.local/bin/fleet";
const SAYS: &str = "fleet-install ";
/// A slow line may need minutes for a few megabytes.
const PATIENCE: Duration = Duration::from_secs(420);

/// Which release fits, where it goes, and an empty folder next to that place.
const PREPARE: &str = r#"say() { printf 'fleet-install %s\n' "$*"; }
s=$(uname -s) m=$(uname -m)
case "$s-$m" in
  Linux-x86_64|Linux-amd64) t=x86_64-unknown-linux-gnu;;
  Darwin-arm64) t=aarch64-apple-darwin;;
  Darwin-x86_64) t=x86_64-apple-darwin;;
  *) say nobuild "$s $m"; exit 0;;
esac
old=$(command -v "$F" 2>/dev/null)
if [ -n "$old" ]; then
  d=$(dirname "$old")
  if [ -L "$old" ] || [ ! -w "$old" ] || [ ! -w "$d" ]; then say managed "$old"; exit 0; fi
else
  d="$HOME/.local/bin"
  mkdir -p "$d" 2>/dev/null
fi
w=$(mktemp -d "$d/.fleet-XXXXXX" 2>/dev/null) || { say nodir "$d"; exit 0; }
trap 'rm -f "$w/a" "$w/s" "$w/fleet"; rmdir "$w"' EXIT
trap 'exit 1' HUP INT TERM
sum() { { sha256sum "$1" 2>/dev/null || shasum -a 256 "$1"; } | cut -d' ' -f1; }
"#;

/// `$w/fleet` is there: try it, and only then put it in place, at once, so that
/// a Fleet that runs goes on undisturbed.
const FINISH: &str = r#"
chmod 755 "$w/fleet"
v=$("$w/fleet" --version 2>"$w/s") || { say norun "$(head -n 1 "$w/s")"; exit 0; }
mv -f "$w/fleet" "$d/fleet" || { say nodir "$d"; exit 0; }
say done "${v#fleet }" "$d/fleet"
"#;

fn download_script(way: &Way) -> String {
    format!(
        r#"{{
{prelude}{PREPARE}
get() {{ curl -fsSL --connect-timeout 10 --max-time 300 -o "$2" "$1" 2>/dev/null || wget -q -T 20 -t 1 -O "$2" "$1" 2>/dev/null; }}
u={RELEASES}/v{VERSION}/fleet-$t.tar.xz
get "$u.sha256" "$w/s" && get "$u" "$w/a" || {{ say noget "$t"; exit 0; }}
[ "$(sum "$w/a")" = "$(cut -d' ' -f1 "$w/s")" ] || {{ say badsum; exit 0; }}
tar -xJOf "$w/a" "fleet-$t/fleet" >"$w/fleet" 2>/dev/null && [ -s "$w/fleet" ] || {{ say noget "$t"; exit 0; }}
{FINISH}}} </dev/null
"#,
        prelude = way.prelude()
    )
}

/// Reads the program, compressed, from its standard input.
fn receive_script(way: &Way, sum: &str) -> String {
    format!(
        "{prelude}{PREPARE}cat >\"$w/a\"\n\
         [ \"$(sum \"$w/a\")\" = {sum} ] || {{ say badsum; exit 0; }}\n\
         gzip -dc <\"$w/a\" >\"$w/fleet\" || {{ say badsum; exit 0; }}\n{FINISH}",
        prelude = way.prelude()
    )
}

enum Said {
    Done {
        version: String,
        path: String,
    },
    /// It couldn't fetch or unpack the release for this system.
    NoGet(String),
}

fn read(said: &str) -> Result<Said> {
    let line = said
        .lines()
        .find_map(|l| l.trim_end().strip_prefix(SAYS))
        .context("it stopped halfway; nothing was put in place")?;
    let line = clean_text(line);
    let (what, rest) = line.split_once(' ').unwrap_or((&line, ""));
    Ok(match what {
        "done" => {
            let (version, path) = rest.split_once(' ').unwrap_or((rest, ""));
            Said::Done {
                version: version.into(),
                path: path.into(),
            }
        }
        "noget" => Said::NoGet(rest.into()),
        "nobuild" => bail!("there is no ready-made Fleet for {rest} yet. It can be built there from source: https://github.com/pesnik/fleet#install"),
        "managed" => bail!("the Fleet at {rest} was put there by something else, such as Homebrew or an admin. Update it the same way"),
        "nodir" => bail!("Fleet can't write to {rest} there"),
        "badsum" => bail!("the download doesn't match its checksum, so it wasn't used"),
        "norun" if rest.contains("GLIBC") => bail!(
            "that system is too old for the ready-made Fleet (it needs glibc 2.34: Ubuntu 22.04, Debian 12, Red Hat 9 or newer)"
        ),
        "norun" => bail!("Fleet doesn't start there: {rest}"),
        _ => bail!("it gave an answer Fleet doesn't know"),
    })
}

fn run(program: &str, args: &[&str]) -> Result<Vec<u8>> {
    let o = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("starting {program}"))?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        bail!("{}", clean_text(e.trim()));
    }
    Ok(o.stdout)
}

fn sum(file: &Path) -> Result<String> {
    let f = file.to_string_lossy();
    let out = run("sha256sum", &[&f]).or_else(|_| run("shasum", &["-a", "256", &f]))?;
    let out = String::from_utf8_lossy(&out);
    let first = out.split_whitespace().next().unwrap_or("");
    Ok(first.trim_start_matches('\\').to_string())
}

/// The program in a release's archive.
fn unpack(archive: &Path) -> Result<Vec<u8>> {
    let a = archive.to_string_lossy();
    let names = String::from_utf8(run("tar", &["-tJf", &a])?)?;
    let name = names
        .lines()
        .find(|n| *n == "fleet" || n.ends_with("/fleet"))
        .context("there is no fleet in that archive")?;
    run("tar", &["-xJOf", &a, name])
}

/// The release for `target`, fetched and checked on this computer.
fn fetch(target: &str) -> Result<Vec<u8>> {
    let dir = tempfile::tempdir()?;
    let url = format!("{RELEASES}/v{VERSION}/fleet-{target}.tar.xz");
    let (a, s) = (dir.path().join("a.tar.xz"), dir.path().join("s"));
    for (from, to) in [(format!("{url}.sha256"), &s), (url, &a)] {
        let to = to.to_string_lossy();
        let limits = ["-fsSL", "--connect-timeout", "10", "--max-time", "300"];
        run("curl", &[&limits[..], &["-o", &to, &from]].concat())
            .with_context(|| format!("downloading Fleet {VERSION} from GitHub"))?;
    }
    let want = std::fs::read_to_string(&s)?;
    if want.split_whitespace().next() != Some(&sum(&a)?) {
        bail!("the download doesn't match its checksum, so it wasn't used");
    }
    unpack(&a)
}

fn send(way: &Way, program: &[u8]) -> Result<Said> {
    let dir = tempfile::tempdir()?;
    let file = dir.path().join("fleet");
    std::fs::File::create(&file)?.write_all(program)?;
    let packed = run("gzip", &["-c", &file.to_string_lossy()])?;
    let gz = dir.path().join("fleet.gz");
    std::fs::write(&gz, &packed)?;
    let script = receive_script(way, &sum(&gz)?);
    let said =
        talk_with(way, &sh(&script), packed, PATIENCE).map_err(|(_, why)| anyhow!("{why}"))?;
    read(&said)
}

/// Install or update Fleet there; its version and place. `file`: a release
/// archive or a program on this computer, to use instead of downloading.
/// `tell`: hears what is going on.
pub fn install(way: &Way, file: Option<&Path>, tell: &dyn Fn(&str)) -> Result<(String, String)> {
    let said = match file {
        Some(f) => {
            let program = if f.to_string_lossy().ends_with(".tar.xz") {
                unpack(f)?
            } else {
                std::fs::read(f).with_context(|| format!("reading {}", f.display()))?
            };
            tell("Sending Fleet there…");
            send(way, &program)?
        }
        None => {
            tell(&format!("Downloading Fleet {VERSION} there…"));
            let script = download_script(way).into_bytes();
            let said =
                talk_with(way, "sh -s", script, PATIENCE).map_err(|(_, why)| anyhow!("{why}"))?;
            match read(&said)? {
                Said::NoGet(target) => {
                    tell("It couldn't download that itself. Fetching it here and sending it…");
                    let known = target
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c));
                    if target.is_empty() || !known {
                        bail!("it gave an answer Fleet doesn't know");
                    }
                    let program = fetch(&target).context(
                        "neither that machine nor this computer could get Fleet's download",
                    )?;
                    send(way, &program)?
                }
                done => done,
            }
        }
    };
    match said {
        Said::Done { version, path } => Ok((version, path)),
        Said::NoGet(_) => bail!("it gave an answer Fleet doesn't know"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_machine_says_becomes_advice() {
        let e = |s: &str| read(s).err().unwrap().to_string();
        assert!(e("Welcome\n").contains("nothing was put in place"));
        assert!(e("hi\nfleet-install nobuild Linux aarch64\n").contains("Linux aarch64"));
        assert!(
            e("fleet-install norun /x: /lib64/libc.so.6: version `GLIBC_2.34' not found")
                .contains("too old")
        );
        let Ok(Said::Done { version, path }) =
            read("Welcome\nfleet-install done 1.2.3 /home/a b/fleet\n")
        else {
            panic!()
        };
        assert_eq!((&*version, &*path), ("1.2.3", "/home/a b/fleet"));
    }
}
