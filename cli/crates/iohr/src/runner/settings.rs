//! The runner's settings (`docs/config.md` section 4.4): the `[runner]` table of
//! `config.toml`, a profile's `[profiles.<name>.runner]` over it, and the command-line
//! flags over both. `iohr runner run` resolves them at start and again on SIGHUP, and
//! sends capacity, version and kinds on every heartbeat (platform RFC 0120), so the slots
//! a runner offers change without registering again. Each beat also carries the machine
//! (`runner::host`: cores, memory, disks, load and pressure) for placement (RFC 0197).
//!
//! The build-disk guard lives here too: while the `build_volume` the runner is given has
//! less than `build_volume_min_free_gb` free, the runner declares itself without `build`,
//! so the service offers it no new build turn. Turns already running are never touched.
//! With no `build_volume`, there is no guard.

use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::auth::{RunnerConfig, ToolCeiling};

use super::{sandbox, trust};

use super::provider::AuthPolicy;

use crate::commands::upgrade::{SignWith, sign};

/// The most turns one runner holds at once; the service clamps to the same.
pub(crate) const MAX_CAPACITY: u32 = 32;
/// The turn classes a runner may declare (the service's `coordinate` and `build`).
pub(crate) const CLASSES: [&str; 2] = ["coordinate", "build"];
/// The class the build-disk guard drops.
pub(crate) const BUILD: &str = "build";
/// Declared alone when the guard leaves no class: a kind no turn has, so the runner is
/// offered nothing new. An empty list would not do: the service reads it as "not
/// declared" and keeps the kinds of the beat before.
pub(crate) const NOTHING: &str = "none";
/// The free space a `build_volume` keeps for new build turns when
/// `build_volume_min_free_gb` is not set: 100 GB.
pub(crate) const BUILD_FLOOR_GB: u64 = 100;
/// One GB, as `build_volume_min_free_gb` counts it.
const GB: u64 = 1_000_000_000;

/// Where a setting's value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    Flag,
    /// An environment variable, by name.
    Env(&'static str),
    /// `[profiles.<name>.runner]`.
    Profile(String),
    /// `[runner]`.
    File,
    Default,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Flag => f.write_str("flag"),
            Self::Env(name) => f.write_str(name),
            Self::Profile(p) => write!(f, "[profiles.{p}.runner]"),
            Self::File => f.write_str("[runner]"),
            Self::Default => f.write_str("default"),
        }
    }
}

/// One setting in effect and its source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Setting<T> {
    pub(crate) value: T,
    pub(crate) source: Source,
}

/// The flags of `iohr runner register` and `run` that a setting may come from.
#[derive(Debug, Clone, Default)]
pub(crate) struct Flags {
    pub(crate) capacity: Option<u32>,
    pub(crate) kinds: Option<Vec<String>>,
    /// `--always-on` given (it can only say yes).
    pub(crate) always_on: bool,
    pub(crate) name: Option<String>,
    /// `--no-auto-upgrade` given (it can only say no).
    pub(crate) no_auto_upgrade: bool,
    /// `IOHR_SIGN_IDENTITY`, over `upgrade_sign_identity`.
    pub(crate) sign_identity: Option<String>,
}

/// How an upgraded runner restarts (`upgrade_restart`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RestartMode {
    /// The same process becomes the new binary; the supervisor sees no stop.
    Exec,
    /// Under launchd or systemd, exit with code 75 and let the supervisor start it.
    Exit,
}

impl RestartMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::Exit => "exit",
        }
    }
}

/// Minutes between looks for a newer release, unless set.
pub(crate) const UPGRADE_INTERVAL_MINUTES: u32 = 60;
/// The bounds of `upgrade_interval_minutes`: 5 minutes to 7 days.
pub(crate) const UPGRADE_INTERVAL_RANGE: std::ops::RangeInclusive<u32> = 5..=10_080;

/// The settings in effect.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Effective {
    /// `None` when set nowhere: the runner keeps the capacity it registered with and
    /// sends none, so the service leaves it alone.
    pub(crate) capacity: Option<Setting<u32>>,
    pub(crate) kinds: Setting<Vec<String>>,
    pub(crate) always_on: Setting<bool>,
    /// `None` when set nowhere: register uses the host name, run the key this machine holds.
    pub(crate) name: Option<Setting<String>>,
    /// `None` when set nowhere: `run` and `gate-report` pick by key. The runner id they drive.
    pub(crate) id: Option<Setting<String>>,
    /// `None` when set nowhere: with no kube context either, approved host actions are
    /// refused (every `kubectl` call is pinned to the configured cluster).
    pub(crate) kube_context: Option<Setting<String>>,
    /// The kubeconfig file the pinned `kubectl` reads (absolute path), if any.
    pub(crate) kubeconfig: Option<Setting<String>>,
    /// The build-disk guard (`build_volume`, `build_volume_min_free_gb`); `None` when no
    /// `build_volume` is set: no build-disk pause.
    pub(crate) build_floor: Option<Setting<BuildFloor>>,
    /// Whether the runner upgrades itself (default yes; `--no-auto-upgrade` or
    /// `auto_upgrade = false` turns it off).
    pub(crate) auto_upgrade: Setting<bool>,
    /// How long between looks for a newer release.
    pub(crate) upgrade_interval: Setting<Duration>,
    pub(crate) upgrade_restart: Setting<RestartMode>,
    /// How an upgrade signs the new binary on macOS (`upgrade_sign_identity`; default off).
    pub(crate) upgrade_sign: Setting<SignWith>,
    /// The user service units `systemd.user-restart` may restart; `None` or empty, none.
    pub(crate) user_units: Option<Setting<Vec<String>>>,
    /// The core checkout `build.sweep-targets` runs in (absolute path); `None`, no sweep.
    pub(crate) core_checkout: Option<Setting<String>>,
    /// Which sign-in Claude turns may run on (`claude_auth`; default `api`).
    pub(crate) claude_auth: Setting<AuthPolicy>,
    /// Which sign-in Codex turns may run on (`codex_auth`; default `any`).
    pub(crate) codex_auth: Setting<AuthPolicy>,
    /// Whether git may use the host's own `gh` sign-in where the platform has no GitHub
    /// App installation for the account (default no: such a job is refused).
    pub(crate) allow_host_git_credentials: Setting<bool>,
    /// Days an unused checkout, mirror or build directory is kept (default
    /// [`super::hygiene::KEEP_DAYS`]).
    pub(crate) workspace_keep_days: Setting<u32>,
    /// The most they may take together, in GB; `None`, no cap.
    pub(crate) workspace_max_gb: Option<Setting<u64>>,
    /// The most tools a turn gets (SR-35); default [`trust::DEFAULT_TOOLS`].
    pub(crate) tool_ceiling: Setting<trust::Ceiling>,
    /// The repositories a job turn may be checked out in (SR-35); default none.
    pub(crate) repositories: Setting<trust::Repositories>,
    /// Whether turns run in the OS sandbox (SR-35); default `auto`.
    pub(crate) sandbox: Setting<sandbox::Mode>,
}

impl Effective {
    /// The local policy for a provider: its key, or the strictest for one the runner
    /// has no key for.
    pub(crate) fn auth_policy(&self, provider: &str) -> AuthPolicy {
        match provider {
            "claude" => self.claude_auth.value,
            "codex" => self.codex_auth.value,
            other => AuthPolicy::default_for(other),
        }
    }

    /// The ceiling, the allow-list and the sandbox mode, as the turns use them.
    pub(crate) fn trust(&self) -> trust::Trust {
        trust::Trust {
            ceiling: self.tool_ceiling.value.clone(),
            repositories: self.repositories.value.clone(),
            sandbox: self.sandbox.value,
        }
    }
}

/// The first of the flag, the profile's table and the file's table that sets a value.
fn pick<T: Clone>(
    flag: Option<T>,
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
    get: impl Fn(&RunnerConfig) -> Option<T>,
) -> Option<Setting<T>> {
    if let Some(value) = flag {
        return Some(Setting {
            value,
            source: Source::Flag,
        });
    }
    if let Some((name, p)) = profile
        && let Some(value) = get(p)
    {
        return Some(Setting {
            value,
            source: Source::Profile(name.to_owned()),
        });
    }
    get(file).map(|value| Setting {
        value,
        source: Source::File,
    })
}

/// Resolves each key: flag, then the profile's table, then `[runner]`, then the default.
///
/// # Errors
///
/// A message naming the key and where the bad value came from: a capacity outside 1 to
/// 32, an empty kinds list, a kind other than `coordinate` and `build`, an upgrade
/// interval outside 5 to 10080 minutes, a restart mode other than `exec` and `exit`, or a
/// `user_units` entry that is not a user service unit, a `tool_ceiling` that is neither a
/// known name nor a list of tools, a `repositories` entry that is not `owner/name` or
/// `owner/*`, or a `sandbox` other than `auto` and `off`.
#[allow(clippy::too_many_lines, reason = "one resolution per setting")]
pub(crate) fn resolve(
    file: &RunnerConfig,
    profile: Option<(&str, &RunnerConfig)>,
    flags: &Flags,
) -> Result<Effective, String> {
    let capacity = pick(flags.capacity, profile, file, |c| c.capacity);
    if let Some(c) = &capacity
        && !(1..=MAX_CAPACITY).contains(&c.value)
    {
        return Err(format!(
            "runner capacity {} ({}) is outside 1 to {MAX_CAPACITY}",
            c.value, c.source
        ));
    }
    let kinds = match pick(flags.kinds.clone(), profile, file, |c| c.kinds.clone()) {
        Some(k) => Setting {
            value: kinds_of(&k.value).map_err(|e| format!("runner kinds ({}): {e}", k.source))?,
            source: k.source,
        },
        None => Setting {
            value: CLASSES.iter().map(|c| (*c).to_owned()).collect(),
            source: Source::Default,
        },
    };
    let always_on = pick(flags.always_on.then_some(true), profile, file, |c| {
        c.always_on
    })
    .unwrap_or(Setting {
        value: false,
        source: Source::Default,
    });
    let name = pick(flags.name.clone(), profile, file, |c| c.name.clone());
    if let Some(n) = &name
        && n.value.trim().is_empty()
    {
        return Err(format!("runner name ({}) is empty", n.source));
    }
    let id = pick(None, profile, file, |c| c.id.clone());
    if let Some(i) = &id
        && !i.value.starts_with("rnr_")
    {
        return Err(format!(
            "runner id ({}) is not a runner id (rnr_...)",
            i.source
        ));
    }
    let kube_context = pick(None, profile, file, |c| c.kube_context.clone());
    let kubeconfig = pick(None, profile, file, |c| c.kubeconfig.clone());
    let build_floor = build_floor_of(profile, file)?;
    let auto_upgrade = pick(flags.no_auto_upgrade.then_some(false), profile, file, |c| {
        c.auto_upgrade
    })
    .unwrap_or(Setting {
        value: true,
        source: Source::Default,
    });
    let upgrade_interval = upgrade_interval_of(profile, file)?;
    let upgrade_restart = restart_mode_of(profile, file)?;
    let upgrade_sign = upgrade_sign_of(flags.sign_identity.as_deref(), profile, file);
    let user_units = pick(None, profile, file, |c| c.user_units.clone());
    if let Some(u) = &user_units
        && let Some(bad) = u
            .value
            .iter()
            .find(|n| !super::host_action::is_user_unit(n))
    {
        return Err(format!(
            "runner user_units ({}): {bad:?} is not a user service unit (<name>.service)",
            u.source
        ));
    }
    let core_checkout = pick(None, profile, file, |c| c.core_checkout.clone());
    if let Some(c) = &core_checkout
        && !std::path::Path::new(&c.value).is_absolute()
    {
        return Err(format!(
            "runner core_checkout ({}) is not an absolute path",
            c.source
        ));
    }
    let tool_ceiling = ceiling_of(profile, file)?;
    let repositories = repositories_of(profile, file)?;
    let sandbox = sandbox_of(profile, file)?;
    let claude_auth = auth_policy_of("claude", profile, file, |c| c.claude_auth.clone())?;
    let codex_auth = auth_policy_of("codex", profile, file, |c| c.codex_auth.clone())?;
    Ok(Effective {
        capacity,
        kinds,
        always_on,
        name,
        id,
        kube_context,
        kubeconfig,
        build_floor,
        auto_upgrade,
        upgrade_interval,
        upgrade_restart,
        upgrade_sign,
        user_units,
        core_checkout,
        claude_auth,
        codex_auth,
        allow_host_git_credentials: pick(None, profile, file, |c| c.allow_host_git_credentials)
            .unwrap_or(Setting {
                value: false,
                source: Source::Default,
            }),
        workspace_keep_days: keep_days_of(profile, file)?,
        workspace_max_gb: max_gb_of(profile, file)?,
        tool_ceiling,
        repositories,
        sandbox,
    })
}

/// `tool_ceiling`, checked: `default`, `coordinator` or a list of tool entries.
fn ceiling_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<trust::Ceiling>, String> {
    let Some(c) = pick(None, profile, file, |c| c.tool_ceiling.clone()) else {
        return Ok(Setting {
            value: trust::Ceiling::default(),
            source: Source::Default,
        });
    };
    let value = match &c.value {
        ToolCeiling::Named(n) if n.trim() == trust::DEFAULT => trust::Ceiling::default(),
        ToolCeiling::Named(n) if n.trim() == trust::COORDINATOR => trust::Ceiling::Coordinator,
        ToolCeiling::Named(n) => {
            return Err(format!(
                "runner tool_ceiling {n:?} ({}) is not \"{}\", \"{}\" or a list of tools",
                c.source,
                trust::DEFAULT,
                trust::COORDINATOR
            ));
        }
        ToolCeiling::Tools(t) => {
            if let Some(bad) = t.iter().find(|e| !trust::is_tool_entry(e.trim())) {
                return Err(format!(
                    "runner tool_ceiling ({}): {bad:?} is not a tool name or a rule like Bash(git status:*)",
                    c.source
                ));
            }
            trust::Ceiling::Tools(t.iter().map(|e| e.trim().to_owned()).collect())
        }
    };
    Ok(Setting {
        value,
        source: c.source,
    })
}

/// `sandbox`, checked: `auto` (the default) or `off`.
fn sandbox_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<sandbox::Mode>, String> {
    let Some(m) = pick(None, profile, file, |c| c.sandbox.clone()) else {
        return Ok(Setting {
            value: sandbox::Mode::Auto,
            source: Source::Default,
        });
    };
    let value = sandbox::Mode::parse(&m.value).ok_or_else(|| {
        format!(
            "runner sandbox {:?} ({}) is not auto or off",
            m.value, m.source
        )
    })?;
    Ok(Setting {
        value,
        source: m.source,
    })
}

/// `repositories`, checked: each `owner/name` or `owner/*`.
fn repositories_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<trust::Repositories>, String> {
    let Some(r) = pick(None, profile, file, |c| c.repositories.clone()) else {
        return Ok(Setting {
            value: trust::Repositories::default(),
            source: Source::Default,
        });
    };
    if let Some(bad) = r
        .value
        .iter()
        .find(|p| !trust::is_repository_pattern(p.trim()))
    {
        return Err(format!(
            "runner repositories ({}): {bad:?} is not owner/name or owner/*",
            r.source
        ));
    }
    Ok(Setting {
        value: trust::Repositories(r.value.iter().map(|p| p.trim().to_owned()).collect()),
        source: r.source,
    })
}

/// `<provider>_auth`: the profile's table, then `[runner]`, then the provider's default.
/// Never a flag and never the server: only this machine's config turns a looser
/// sign-in on.
fn auth_policy_of(
    provider: &str,
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
    get: impl Fn(&RunnerConfig) -> Option<String>,
) -> Result<Setting<AuthPolicy>, String> {
    match pick(None, profile, file, get) {
        Some(m) => Ok(Setting {
            value: AuthPolicy::parse(&m.value).ok_or_else(|| {
                format!(
                    "runner {provider}_auth {:?} ({}) is not any, plan or api",
                    m.value, m.source
                )
            })?,
            source: m.source,
        }),
        None => Ok(Setting {
            value: AuthPolicy::default_for(provider),
            source: Source::Default,
        }),
    }
}

/// `workspace_keep_days`: 1 to [`super::hygiene::MAX_KEEP_DAYS`], else
/// [`super::hygiene::KEEP_DAYS`].
fn keep_days_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<u32>, String> {
    use super::hygiene::{KEEP_DAYS, MAX_KEEP_DAYS};
    let days = pick(None, profile, file, |c| c.workspace_keep_days).unwrap_or(Setting {
        value: KEEP_DAYS,
        source: Source::Default,
    });
    if !(1..=MAX_KEEP_DAYS).contains(&days.value) {
        return Err(format!(
            "runner workspace_keep_days ({}) is {}: it must be 1 to {MAX_KEEP_DAYS}",
            days.source, days.value
        ));
    }
    Ok(days)
}

/// `workspace_max_gb`: at least 1 when set.
fn max_gb_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Option<Setting<u64>>, String> {
    let cap = pick(None, profile, file, |c| c.workspace_max_gb);
    if let Some(c) = &cap
        && c.value == 0
    {
        return Err(format!(
            "runner workspace_max_gb ({}) is 0: leave it unset for no cap",
            c.source
        ));
    }
    Ok(cap)
}

/// `upgrade_sign_identity`: `IOHR_SIGN_IDENTITY`, then the profile's table, then
/// `[runner]`, then `auto` when this Mac holds an identity (off with none). Every value is taken (`-` is off, `auto` picks, the rest is a
/// name `codesign` is asked for), so it never stops a runner or an upgrade.
pub(crate) fn upgrade_sign_of(
    env: Option<&str>,
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Setting<SignWith> {
    if let Some(v) = env.filter(|v| !v.trim().is_empty()) {
        return Setting {
            value: SignWith::parse(v),
            source: Source::Env(sign::ENV),
        };
    }
    pick(None, profile, file, |c| c.upgrade_sign_identity.clone()).map_or(
        Setting {
            value: SignWith::AutoIfAny,
            source: Source::Default,
        },
        |s| Setting {
            value: SignWith::parse(&s.value),
            source: s.source,
        },
    )
}

/// The upgrade interval, checked, from the profile, the file or the default.
fn upgrade_interval_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<Duration>, String> {
    Ok(
        match pick(None, profile, file, |c| c.upgrade_interval_minutes) {
            Some(m) if !UPGRADE_INTERVAL_RANGE.contains(&m.value) => {
                return Err(format!(
                    "runner upgrade_interval_minutes {} ({}) is outside {} to {}",
                    m.value,
                    m.source,
                    UPGRADE_INTERVAL_RANGE.start(),
                    UPGRADE_INTERVAL_RANGE.end()
                ));
            }
            Some(m) => Setting {
                value: Duration::from_secs(u64::from(m.value) * 60),
                source: m.source,
            },
            None => Setting {
                value: Duration::from_secs(u64::from(UPGRADE_INTERVAL_MINUTES) * 60),
                source: Source::Default,
            },
        },
    )
}

/// The restart mode, checked, from the profile, the file or the default.
fn restart_mode_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Setting<RestartMode>, String> {
    Ok(
        match pick(None, profile, file, |c| c.upgrade_restart.clone()) {
            Some(m) => Setting {
                value: match m.value.trim() {
                    "exec" => RestartMode::Exec,
                    "exit" => RestartMode::Exit,
                    other => {
                        return Err(format!(
                            "runner upgrade_restart {other:?} ({}) is not exec or exit",
                            m.source
                        ));
                    }
                },
                source: m.source,
            },
            None => Setting {
                value: RestartMode::Exec,
                source: Source::Default,
            },
        },
    )
}

/// The kinds, checked and in the order given, once each.
fn kinds_of(kinds: &[String]) -> Result<Vec<String>, String> {
    if kinds.is_empty() {
        return Err("name at least one of coordinate, build".into());
    }
    let mut out: Vec<String> = Vec::new();
    for k in kinds {
        let k = k.trim();
        if !CLASSES.contains(&k) {
            return Err(format!("{k:?} is not a turn class: coordinate or build"));
        }
        if !out.iter().any(|o| o == k) {
            out.push(k.to_owned());
        }
    }
    Ok(out)
}

/// What a heartbeat declares: sent on every beat.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Declared {
    /// `None`: the registered capacity stands, and none is sent.
    pub(crate) capacity: Option<u32>,
    pub(crate) version: String,
    pub(crate) kinds: Vec<String>,
    /// The machine as read for this beat; `None` sends no resources or signals, and the
    /// coordinator keeps what it had.
    pub(crate) host: Option<super::host::Host>,
}

impl Declared {
    pub(crate) fn of(e: &Effective) -> Self {
        Self {
            capacity: e.capacity.as_ref().map(|c| c.value),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            kinds: e.kinds.value.clone(),
            host: None,
        }
    }

    /// These kinds replaced by [`NOTHING`]: a runner that is draining for an upgrade is
    /// offered no new lease.
    #[must_use]
    pub(crate) fn drained(mut self) -> Self {
        self.kinds = vec![NOTHING.to_owned()];
        self
    }

    /// These kinds, without `build` while the build volume is under the floor. An
    /// unknown free space (no such volume, `df` failed) keeps them as they are.
    #[must_use]
    pub(crate) fn guarded(mut self, free: Option<u64>, floor: u64) -> Self {
        if free.is_some_and(|f| f < floor) {
            self.kinds.retain(|k| k != BUILD);
            if self.kinds.is_empty() {
                self.kinds.push(NOTHING.to_owned());
            }
        }
        self
    }
}

/// The build-disk guard: a volume and the free space it must keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildFloor {
    pub(crate) volume: PathBuf,
    pub(crate) bytes: u64,
}

/// `build_volume` and `build_volume_min_free_gb`, each from the profile's table, then
/// `[runner]`. `None` when no volume is set.
///
/// # Errors
///
/// A volume that is not an absolute path, a floor of 0, or a floor with no volume.
fn build_floor_of(
    profile: Option<(&str, &RunnerConfig)>,
    file: &RunnerConfig,
) -> Result<Option<Setting<BuildFloor>>, String> {
    let volume = pick(None, profile, file, |c| c.build_volume.clone());
    let gb = pick(None, profile, file, |c| c.build_volume_min_free_gb);
    if let Some(g) = &gb
        && g.value == 0
    {
        return Err(format!(
            "runner build_volume_min_free_gb ({}) is 0; leave it out for {BUILD_FLOOR_GB}",
            g.source
        ));
    }
    let Some(volume) = volume else {
        return match gb {
            Some(g) => Err(format!(
                "runner build_volume_min_free_gb ({}) needs a build_volume",
                g.source
            )),
            None => Ok(None),
        };
    };
    if !Path::new(&volume.value).is_absolute() {
        return Err(format!(
            "runner build_volume ({}) is not an absolute path",
            volume.source
        ));
    }
    let bytes = gb
        .as_ref()
        .map_or(BUILD_FLOOR_GB, |g| g.value)
        .saturating_mul(GB);
    Ok(Some(Setting {
        value: BuildFloor {
            volume: PathBuf::from(&volume.value),
            bytes,
        },
        source: volume.source,
    }))
}

/// Free and total bytes of one volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DiskSpace {
    pub(crate) free: u64,
    pub(crate) total: u64,
}

/// Free bytes on the volume holding `path`; `None` as [`disk_space`] gives it.
pub(crate) async fn free_bytes(path: &Path) -> Option<u64> {
    disk_space(path).await.map(|(_, s)| s.free)
}

/// The mount point and space of the volume holding `path`, from `df -Pk` (POSIX output,
/// Linux and macOS); `None` when the path does not exist or `df` does not answer in 5 s.
pub(crate) async fn disk_space(path: &Path) -> Option<(String, DiskSpace)> {
    if !path.exists() {
        return None;
    }
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        tokio::process::Command::new("df")
            .arg("-Pk")
            .arg(path)
            .kill_on_drop(true)
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    if !out.status.success() {
        return None;
    }
    df_line(&String::from_utf8_lossy(&out.stdout))
}

/// The second line of `df -Pk` output: total (column 2) and available (column 4) in KiB,
/// and the mount point (column 6 on, which may hold spaces). Free never exceeds total.
fn df_line(text: &str) -> Option<(String, DiskSpace)> {
    let line = text.lines().filter(|l| !l.trim().is_empty()).nth(1)?;
    let cols: Vec<&str> = line.split_whitespace().collect();
    let kib = |i: usize| cols.get(i)?.parse::<u64>().ok()?.checked_mul(1024);
    let total = kib(1)?;
    let free = kib(3)?.min(total);
    let mount = cols.get(5..).filter(|m| !m.is_empty())?.join(" ");
    Some((mount, DiskSpace { free, total }))
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)] // the test builds a RunnerConfig key by key (the type now lives in this crate)
mod tests {
    use super::*;

    fn table(capacity: Option<u32>, kinds: Option<&[&str]>) -> RunnerConfig {
        let mut c = RunnerConfig::default();
        c.capacity = capacity;
        c.kinds = kinds.map(|k| k.iter().map(|s| (*s).to_owned()).collect());
        c
    }

    #[test]
    fn a_flag_beats_the_profile_which_beats_the_file_which_beats_the_default() {
        let file = table(Some(4), Some(&["coordinate"]));
        let work = table(Some(8), None);
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(
            e.capacity,
            Some(Setting {
                value: 8,
                source: Source::Profile("work".into())
            })
        );
        assert_eq!(e.kinds.value, ["coordinate"]);
        assert_eq!(e.kinds.source, Source::File);
        assert_eq!(e.always_on.source, Source::Default);
        assert_eq!(e.name, None);

        let flags = Flags {
            capacity: Some(2),
            always_on: true,
            ..Flags::default()
        };
        let e = resolve(&file, Some(("work", &work)), &flags).unwrap();
        assert_eq!(e.capacity.unwrap().source, Source::Flag);
        assert_eq!(
            e.always_on,
            Setting {
                value: true,
                source: Source::Flag
            }
        );

        let e = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(e.capacity, None, "unset: the registered capacity stands");
        assert_eq!(e.kinds.value, ["coordinate", "build"]);
        assert_eq!(e.kinds.source, Source::Default);
        assert_eq!(Declared::of(&e).capacity, None);
    }

    #[test]
    fn a_bad_value_is_refused_naming_its_source() {
        let e = resolve(&table(Some(33), None), None, &Flags::default()).unwrap_err();
        assert!(e.contains("33") && e.contains("[runner]"), "{e}");
        let e = resolve(&table(Some(0), None), None, &Flags::default()).unwrap_err();
        assert!(e.contains("outside 1 to 32"), "{e}");
        let e = resolve(&table(None, Some(&["bild"])), None, &Flags::default()).unwrap_err();
        assert!(e.contains("bild"), "{e}");
        let e = resolve(&table(None, Some(&[])), None, &Flags::default()).unwrap_err();
        assert!(e.contains("at least one"), "{e}");
        let flags = Flags {
            kinds: Some(vec!["build".into(), "build".into(), " coordinate".into()]),
            ..Flags::default()
        };
        let e = resolve(&RunnerConfig::default(), None, &flags).unwrap();
        assert_eq!(e.kinds.value, ["build", "coordinate"]);
    }

    #[test]
    fn the_upgrade_settings_follow_the_same_order_and_default_to_on_hourly_exec() {
        let e = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(
            (e.auto_upgrade.value, e.auto_upgrade.source.clone()),
            (true, Source::Default)
        );
        assert_eq!(e.upgrade_interval.value, Duration::from_hours(1));
        assert_eq!(e.upgrade_restart.value, RestartMode::Exec);

        let mut file = RunnerConfig::default();
        file.auto_upgrade = Some(false);
        file.upgrade_interval_minutes = Some(30);
        file.upgrade_restart = Some("exit".into());
        let mut work = RunnerConfig::default();
        work.auto_upgrade = Some(true);
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            (e.auto_upgrade.value, e.auto_upgrade.source),
            (false, Source::File)
        );
        assert_eq!(e.upgrade_interval.value, Duration::from_mins(30));
        assert_eq!(e.upgrade_restart.value, RestartMode::Exit);
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(
            e.auto_upgrade,
            Setting {
                value: true,
                source: Source::Profile("work".into())
            }
        );
        // The flag turns it off over a file that turns it on, and never turns it on.
        let flags = Flags {
            no_auto_upgrade: true,
            ..Flags::default()
        };
        let e = resolve(&file, Some(("work", &work)), &flags).unwrap();
        assert_eq!(
            e.auto_upgrade,
            Setting {
                value: false,
                source: Source::Flag
            }
        );
    }

    #[test]
    fn signing_is_auto_if_any_unless_set_and_the_variable_beats_the_tables() {
        let e = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(
            e.upgrade_sign,
            Setting {
                value: SignWith::AutoIfAny,
                source: Source::Default
            }
        );
        let mut file = RunnerConfig::default();
        file.upgrade_sign_identity = Some("auto".into());
        let mut work = RunnerConfig::default();
        work.upgrade_sign_identity = Some("Apple Development: Someone (ABC123)".into());
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            (e.upgrade_sign.value, e.upgrade_sign.source),
            (SignWith::Auto, Source::File)
        );
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(
            e.upgrade_sign,
            Setting {
                value: SignWith::Named("Apple Development: Someone (ABC123)".into()),
                source: Source::Profile("work".into())
            }
        );
        // `-` from the environment turns it off over both tables; an empty one is unset.
        let flags = Flags {
            sign_identity: Some("-".into()),
            ..Flags::default()
        };
        let e = resolve(&file, Some(("work", &work)), &flags).unwrap();
        assert_eq!(
            (e.upgrade_sign.value, e.upgrade_sign.source.to_string()),
            (SignWith::Off, "IOHR_SIGN_IDENTITY".to_owned())
        );
        assert_eq!(upgrade_sign_of(Some(" "), None, &file).source, Source::File);
        // Any value is taken: it never stops a runner.
        file.upgrade_sign_identity = Some("no such identity".into());
        assert!(resolve(&file, None, &Flags::default()).is_ok());
    }

    #[test]
    fn a_bad_upgrade_interval_or_restart_mode_is_refused_naming_its_source() {
        for bad in [0, 4, 10_081] {
            let mut c = RunnerConfig::default();
            c.upgrade_interval_minutes = Some(bad);
            let e = resolve(&c, None, &Flags::default()).unwrap_err();
            assert!(
                e.contains(&bad.to_string()) && e.contains("5 to 10080"),
                "{e}"
            );
        }
        for ok in [5, 10_080] {
            let mut c = RunnerConfig::default();
            c.upgrade_interval_minutes = Some(ok);
            assert!(resolve(&c, None, &Flags::default()).is_ok());
        }
        let mut c = RunnerConfig::default();
        c.upgrade_restart = Some("kickstart".into());
        let e = resolve(&c, None, &Flags::default()).unwrap_err();
        assert!(e.contains("kickstart") && e.contains("exec or exit"), "{e}");
    }

    #[test]
    fn a_drained_declaration_names_no_kind_and_keeps_the_rest() {
        let d = Declared {
            capacity: Some(4),
            version: "v".into(),
            kinds: vec!["coordinate".into(), "build".into()],
            host: None,
        };
        let drained = d.clone().drained();
        assert_eq!(drained.kinds, [NOTHING]);
        assert_eq!((drained.capacity, drained.version), (d.capacity, d.version));
    }

    #[test]
    fn under_the_build_floor_the_runner_declares_no_build() {
        let d = Declared {
            capacity: Some(4),
            version: "v".into(),
            kinds: vec!["coordinate".into(), "build".into()],
            host: None,
        };
        let floor = BUILD_FLOOR_GB * GB;
        assert_eq!(
            d.clone().guarded(Some(floor - 1), floor).kinds,
            ["coordinate"]
        );
        assert_eq!(
            d.clone().guarded(Some(floor), floor).kinds,
            ["coordinate", "build"]
        );
        assert_eq!(
            d.clone().guarded(None, floor).kinds,
            ["coordinate", "build"]
        );
        assert_eq!(
            d.guarded(Some(0), floor).capacity,
            Some(4),
            "capacity is untouched"
        );
        // A build-only runner never sends an empty list (read as "not declared").
        let only = Declared {
            capacity: None,
            version: "v".into(),
            kinds: vec!["build".into()],
            host: None,
        };
        assert_eq!(only.guarded(Some(0), floor).kinds, [NOTHING]);
    }

    #[test]
    fn the_build_volume_has_no_default_and_its_floor_needs_it() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(none.build_floor, None, "unset: no build-disk pause");

        let mut file = RunnerConfig::default();
        // Absolute on every OS: `/srv/build` has no drive letter on Windows.
        let build = std::env::temp_dir().join("build");
        file.build_volume = Some(build.to_string_lossy().into_owned());
        let e = resolve(&file, None, &Flags::default()).unwrap();
        let floor = e.build_floor.unwrap();
        assert_eq!(floor.source, Source::File);
        assert_eq!(floor.value.volume, build);
        assert_eq!(floor.value.bytes, BUILD_FLOOR_GB * GB);

        let mut work = RunnerConfig::default();
        work.build_volume_min_free_gb = Some(20);
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(e.build_floor.unwrap().value.bytes, 20 * GB);

        let err = resolve(&work, None, &Flags::default()).unwrap_err();
        assert!(err.contains("needs a build_volume"), "{err}");
        work.build_volume_min_free_gb = Some(0);
        let err = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap_err();
        assert!(err.contains("is 0") && err.contains("work"), "{err}");
        file.build_volume = Some("build".into());
        let err = resolve(&file, None, &Flags::default()).unwrap_err();
        assert!(
            err.contains("not an absolute path") && err.contains("[runner]"),
            "{err}"
        );
    }

    #[test]
    fn reads_the_available_column_of_df() {
        let linux = "Filesystem     1024-blocks      Used Available Capacity Mounted on\n\
                     /dev/nvme1n1   3844640564 2950015300 699253584      81% /srv/build\n";
        assert_eq!(
            df_line(linux),
            Some((
                "/srv/build".into(),
                DiskSpace {
                    free: 699_253_584 * 1024,
                    total: 3_844_640_564 * 1024
                }
            ))
        );
        let mac = "Filesystem 1024-blocks Used Available Capacity  Mounted on\n\
                   /dev/disk3s1s1 971350180 10652320 72290648    13%    /\n";
        assert_eq!(
            df_line(mac).map(|(m, d)| (m, d.free)),
            Some(("/".into(), 72_290_648 * 1024))
        );
        let spaced = "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                      /dev/disk4s1 100 40 60 40% /Volumes/Build Disk\n";
        assert_eq!(
            df_line(spaced).map(|(m, _)| m),
            Some("/Volumes/Build Disk".into())
        );
        assert_eq!(df_line("Filesystem\n"), None);
        assert_eq!(df_line(""), None);
    }

    #[test]
    fn the_kube_target_comes_from_the_profile_then_the_file_and_is_unset_by_default() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!((none.kube_context, none.kubeconfig), (None, None));
        let mut file = RunnerConfig::default();
        file.kube_context = Some("prod".into());
        file.kubeconfig = Some("/etc/k/config".into());
        let mut work = RunnerConfig::default();
        work.kube_context = Some("work".into());
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(
            e.kube_context.unwrap().source,
            Source::Profile("work".into())
        );
        assert_eq!(e.kubeconfig.unwrap().source, Source::File);
    }

    #[test]
    fn user_units_are_unset_by_default_and_a_bad_entry_names_its_source() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(none.user_units, None);
        let mut file = RunnerConfig::default();
        file.user_units = Some(vec!["iohr-runner.service".into()]);
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            e.user_units.map(|u| (u.value, u.source)),
            Some((vec!["iohr-runner.service".to_owned()], Source::File))
        );
        let mut work = RunnerConfig::default();
        work.user_units = Some(vec!["sshd".into()]);
        let err = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap_err();
        assert!(err.contains("user_units") && err.contains("work"), "{err}");
    }

    #[test]
    fn claude_is_api_and_codex_any_by_default_and_a_bad_value_names_its_source() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(none.claude_auth.value, AuthPolicy::Api);
        assert_eq!(none.claude_auth.source, Source::Default);
        assert_eq!(none.codex_auth.value, AuthPolicy::Any);
        assert_eq!(none.auth_policy("gemini"), AuthPolicy::Api);
        let mut file = RunnerConfig::default();
        file.claude_auth = Some("any".into());
        file.codex_auth = Some("plan".into());
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            (e.claude_auth.value, e.claude_auth.source.clone()),
            (AuthPolicy::Any, Source::File)
        );
        assert_eq!(e.auth_policy("codex"), AuthPolicy::Plan);
        let mut work = RunnerConfig::default();
        work.claude_auth = Some("subscription".into());
        let err = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap_err();
        assert!(err.contains("claude_auth") && err.contains("work"), "{err}");
    }

    #[test]
    fn core_checkout_is_unset_by_default_and_a_relative_path_names_its_source() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(none.core_checkout, None);
        // A platform-absolute path: "/srv/..." has no drive, so it is relative on Windows.
        let dir = tempfile::tempdir().unwrap();
        let core = dir.path().join("core").to_string_lossy().into_owned();
        let mut file = RunnerConfig::default();
        file.core_checkout = Some(core.clone());
        assert!(!file.is_empty());
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            e.core_checkout.map(|c| (c.value, c.source)),
            Some((core, Source::File))
        );
        let mut work = RunnerConfig::default();
        work.core_checkout = Some("development/core".into());
        let err = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap_err();
        assert!(
            err.contains("core_checkout") && err.contains("work"),
            "{err}"
        );
    }

    #[test]
    fn the_trust_keys_default_closed_and_a_bad_value_names_its_source() {
        let none = resolve(&RunnerConfig::default(), None, &Flags::default()).unwrap();
        assert_eq!(none.tool_ceiling.value, trust::Ceiling::default());
        assert_eq!(none.tool_ceiling.source, Source::Default);
        assert_eq!(none.repositories.value.0, Vec::<String>::new());
        assert_eq!(none.sandbox.value, sandbox::Mode::Auto);

        let mut file = RunnerConfig::default();
        file.tool_ceiling = Some(ToolCeiling::Named("coordinator".into()));
        file.repositories = Some(vec!["acme/*".into()]);
        file.sandbox = Some("off".into());
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(e.trust().ceiling, trust::Ceiling::Coordinator);
        assert!(e.trust().repositories.allows("acme/app"));
        assert_eq!(
            (e.sandbox.value, e.sandbox.source),
            (sandbox::Mode::Off, Source::File)
        );

        let mut work = RunnerConfig::default();
        work.tool_ceiling = Some(ToolCeiling::Tools(vec!["Read".into(), "--bare".into()]));
        let err = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap_err();
        assert!(
            err.contains("tool_ceiling") && err.contains("work") && err.contains("--bare"),
            "{err}"
        );
        let mut c = RunnerConfig::default();
        c.tool_ceiling = Some(ToolCeiling::Named("everything".into()));
        assert!(
            resolve(&c, None, &Flags::default())
                .unwrap_err()
                .contains("everything")
        );
        let mut c = RunnerConfig::default();
        c.repositories = Some(vec!["*/*".into()]);
        assert!(
            resolve(&c, None, &Flags::default())
                .unwrap_err()
                .contains("owner/name")
        );
        let mut c = RunnerConfig::default();
        c.sandbox = Some("on".into());
        assert!(
            resolve(&c, None, &Flags::default())
                .unwrap_err()
                .contains("auto or off")
        );
    }

    #[test]
    fn host_git_credentials_are_off_unless_a_table_turns_them_on() {
        let file = RunnerConfig::default();
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            e.allow_host_git_credentials,
            Setting {
                value: false,
                source: Source::Default
            }
        );
        let mut work = RunnerConfig::default();
        work.allow_host_git_credentials = Some(true);
        let e = resolve(&file, Some(("work", &work)), &Flags::default()).unwrap();
        assert_eq!(
            e.allow_host_git_credentials,
            Setting {
                value: true,
                source: Source::Profile("work".into())
            }
        );
    }

    #[test]
    fn workspace_retention_has_a_default_and_refuses_values_out_of_range() {
        let mut file = RunnerConfig::default();
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(
            e.workspace_keep_days.value,
            super::super::hygiene::KEEP_DAYS
        );
        assert_eq!(e.workspace_keep_days.source, Source::Default);
        assert_eq!(e.workspace_max_gb, None);
        file.workspace_keep_days = Some(3);
        file.workspace_max_gb = Some(200);
        let e = resolve(&file, None, &Flags::default()).unwrap();
        assert_eq!(e.workspace_keep_days.value, 3);
        assert_eq!(e.workspace_max_gb.map(|c| c.value), Some(200));
        for (days, cap, word) in [
            (Some(0), None, "workspace_keep_days"),
            (Some(100_000), None, "workspace_keep_days"),
            (None, Some(0), "workspace_max_gb"),
        ] {
            let mut bad = RunnerConfig::default();
            bad.workspace_keep_days = days;
            bad.workspace_max_gb = cap;
            let err = resolve(&bad, None, &Flags::default()).unwrap_err();
            assert!(err.contains(word), "{err}");
        }
    }
}
