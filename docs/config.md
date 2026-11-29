# Configuration, credentials and the middleware pipeline

The normative contract for how a client is configured, where it finds credentials and how
a request travels through it, in all six languages. The decisions and the research
behind them are in [ADR 0015](adr/0015-configuration-and-middleware.md). Ready-made
setups for common environments are in [recipes.md](recipes.md). Where this page and
`design.md` disagree on configuration, this page wins and `design.md` is corrected in the
same pull request.

Status: designed 2026-10-04, milestone M6 in [roadmap.md](roadmap.md). All six runtimes
implement all of it, and every conformance case and vector passes in each.

Words used here:

- A **setting** is one configurable value (`timeout`, `base_url`).
- A **source** is where a setting's value comes from: code, the environment, the config
  file, or the default.
- A **profile** is a named table in the config file and, for a generated surface, a type
  (ADR 0011). The two are the same name.
- A **credential source** is a place the client may find credentials. The ordered list of
  them is the **credential chain**.
- A **middleware** is one named step a request passes through. The ordered list of them
  is the **pipeline**.

## 1. Building a client

Every runtime has three ways to build a client. The first two exist today and keep
working unchanged.

| Way | Reads | Use |
|---|---|---|
| Explicit options (`Client::builder()...build()`, `new Client({...})`, `Client(...)`, `NewClient(...)`, `Client.builder()...build()`, `new Client<P>(new ClientOptions{...})`) | code only | Libraries that must not pick up ambient configuration, tests |
| `from_env` | code (where the language takes overrides today) and the environment, credentials only | Existing code; kept, soft-deprecated in favour of `load` |
| **`load`** (new) | code, the environment, the config file, the `iohr` login, defaults | Applications. The default answer in every README |

`load` takes the same options as explicit construction. An option set in code always
wins. The names in each language:

| Language | Load | With overrides |
|---|---|---|
| Rust | `Client::<P>::load()?` | `Client::<P>::builder().timeout(..).load()?` |
| TypeScript | `Client.load()` | `Client.load({ timeout: 5_000 })` |
| Python | `Client.load()`, `AsyncClient.load()` | `Client.load(timeout=5.0)` |
| Go | `inorbit.Load(ctx)` | `inorbit.Load(ctx, inorbit.WithTimeout(5 * time.Second))` |
| Java | `Client.load()` | `Client.builder().timeout(Duration.ofSeconds(5)).load()` |
| C# | `Client.Load()`, `Client.Load<TProfile>()` | `Client.Load(new ClientOptions { Timeout = TimeSpan.FromSeconds(5) })` |

A generated surface gets the same entry point: `Public::load()`, `Public.load()`,
`public.Load()` and so on, next to its `from_env`.

`load` does its I/O at construction: it reads the environment, the config file and any
files the settings name, and it checks that `iohr` exists when the chain reaches it.
It contacts no host. The first token is fetched on the first call, as today.

`from_env` keeps today's exact behaviour: credentials and URLs from `INORBIT_[<P>_]*`,
nothing else. Its doc comment points to `load`. A compiler-level deprecation waits for a
minor release before 1.0 and is announced in the changelog first.

## 2. Resolution

### 2.1 Precedence

Each setting is resolved on its own. The first source that sets it wins:

| Rank | Source | Notes |
|---|---|---|
| 1 | Code | An option passed to `load` or the builder |
| 2 | Environment | `INORBIT_<P>_<NAME>` for a typed profile, then `INORBIT_<NAME>` (section 2.3) |
| 3 | Config file | The selected profile's table, then the file's `[sdk]` table |
| 4 | Default | The catalogue in section 3 |

Rules every runtime applies:

- **An empty environment variable is unset.** `INORBIT_TIMEOUT=` behaves as if the
  variable did not exist. Kubernetes and CI templates produce empty values often.
- **Values never merge across sources.** `scopes` from code replaces `scopes` from the
  file; it is not a union.
- **Credentials are chosen whole.** The pieces of one credential (an id and its secret, or
  a token) come from one source, never an id from the file and a secret from the
  environment (section 5). `scopes` is a setting, not a credential piece, and resolves
  normally.
- **The `iohr` keychain is a credential source, not a settings source.** It never sets a
  timeout or a URL. It sits at the end of the credential chain.

### 2.2 Choosing the profile

The **public client** (the published package's `Public` profile, and every client built
without a generated profile type) chooses its file profile in this order:

1. `profile` in code;
2. `INORBIT_PROFILE`;
3. `default` at the top of the config file (the profile `iohr login` and
   `iohr profile use` set);
4. none: only the file's `[sdk]` table applies, and the `cli` credential source is
   skipped.

A profile chosen by code or `INORBIT_PROFILE` that the file does not have is a
`ConfigError`. The file's own `default` naming a missing profile is a `ConfigError` too.

A **typed profile** (`Client<AcmeCi>`, `AcmeCi.load()`) is its own profile: the file
table `[profiles.acme-ci]`, the environment prefix `INORBIT_ACME_CI_`. Neither code nor
`INORBIT_PROFILE` can point it elsewhere: ADR 0011's rule that a named profile calls its
own account or nothing holds.

`IOHR_PROFILE`, the command line's switch, is not read by the SDK. One variable per tool
keeps a shell set up for the command line from silently changing what a service calls.

### 2.2.1 Targeting an environment

The command line takes `--env <name>` (or `IOHR_ENV`): `production`, the default, or
`local`. The list is closed (`cli/crates/iohr/environments.toml`, mirroring core's
`devops/ci/envs.toml`; `mise run env:drift <path>` compares them) and any other name is a
usage error (exit 2). An environment sets the API and sign-in addresses; `--base-url` /
`IOHR_BASE_URL` and `IOHR_ISSUER` still win. `local` has no public address: it is reached on
loopback (API `http://localhost:28080`, sign-in `http://auth.localhost:28080`) through a
tunnel to the machine that runs it (`mise run local:tunnel` in core), matching core's
command-line doc. The SDKs take no environment name: point one at an environment with
`INORBIT_BASE_URL` and `INORBIT_TOKEN_URL`, which is also how their tests run against `local`.

### 2.3 Environment names

- Profile names follow the command line's rule: 1 to 64 characters from `a-z`, `0-9`, `_`
  and `-`, starting with a letter or digit. The environment form is upper case with `-`
  turned into `_`: `acme-ci` reads `INORBIT_ACME_CI_*`. Every runtime normalises the same
  way. Rust does this today; the other five use the name verbatim, which is fixed in M6.
- A **typed profile** reads each setting as `INORBIT_<P>_<NAME>` first and `INORBIT_<NAME>`
  second, **except credentials** (`key_id`, `key_secret`, `key_secret_file`, `token`,
  `token_file`), which are read only with the prefix. This keeps today's fallback for
  `base_url` and `token_url` and the rule that credentials never fall back.
- The **public client** reads `INORBIT_<NAME>` only. Credentials in the bare environment
  belong to the public client, whatever `INORBIT_PROFILE` selects. This is the same as
  AWS, where `AWS_ACCESS_KEY_ID` wins over `AWS_PROFILE`. `credential_sources` narrows it
  when that is not wanted (section 5).
- Standard variables that are not ours keep their own names: `HTTPS_PROXY`, `NO_PROXY`
  (section 6.2), `XDG_CONFIG_HOME`, `APPDATA` and `IOHR_CONFIG_DIR` (section 4.1).

### 2.4 Value syntax

| Type | Environment | Config file | Code |
|---|---|---|---|
| Duration | `500ms`, `30s`, `2m`, `1h`: digits, then `ms`, `s`, `m` or `h`. No bare numbers, no fractions, no spaces | the same, as a string | the language's duration type (`Duration`, `time.Duration`, `TimeSpan`, `timedelta` or float seconds in Python, milliseconds in TypeScript as today) |
| Integer | decimal digits | integer | integer |
| Boolean | `true`, `false`, `1`, `0`, any case | boolean | boolean |
| List | `scopes`: separated by spaces (as today). Every other list: separated by commas, spaces around items trimmed | array of strings | the language's list |
| URL | absolute URL | string | string (C# `Uri`) |
| Path | absolute, or relative to the working directory | absolute, `~/`-prefixed, or relative **to the config file's directory** | string or the language's path type |

A duration must be greater than zero unless the catalogue says otherwise. `max_retries`
may be `0`. Every timeout is finite: there is no "never" value (SR-19).

### 2.5 Errors

A bad value fails `load` with one `ConfigError` that lists **every** problem found, in
catalogue order, each naming the setting, the source and what to do:

```
configuration is invalid (2 problems):
  timeout: "30" is not a duration; write it with a unit, such as 30s (from env INORBIT_TIMEOUT)
  key_secret: secrets are not allowed in the config file; use key_secret_file, the
    environment, or iohr login (from file /home/ana/.config/iohr/config.toml [profiles.work])
```

The error exposes the list as data (`problems`: setting, source, message) so tests and
tools can read it without parsing text. Source labels are fixed strings:

| Source | Label |
|---|---|
| Code | `code` |
| Environment | `env INORBIT_TIMEOUT` (the variable actually read) |
| Config file, profile table | `file <path> [profiles.<name>]` |
| Config file, `[sdk]` table | `file <path> [sdk]` |
| Config file, top level | `file <path>` |
| Default | `default` |

A message never contains a secret's value. A bad secret value is named, never echoed.

### 2.6 Inspecting the effective configuration

Every client and every `load` result can describe itself, the SDK's equivalent of
`chaos config`: `client.config()` returns a `ResolvedConfig` whose `describe()` (`Describe`,
`toJSON`) gives this JSON document. It is stable within a major version:

```json
{
  "profile": { "name": "work", "source": "env INORBIT_PROFILE" },
  "config_file": "/home/ana/.config/iohr/config.toml",
  "settings": {
    "base_url":    { "value": "https://api.inorbit.hr", "source": "default" },
    "timeout":     { "value": "10s", "source": "env INORBIT_TIMEOUT" },
    "key_id":      { "value": "ak_7f3c", "source": "file /home/ana/.config/iohr/config.toml [profiles.work]" },
    "key_secret_file": { "value": "/run/secrets/inorbit", "source": "file /home/ana/.config/iohr/config.toml [profiles.work]" },
    "scopes":      { "value": ["identity:read", "radar:read"], "source": "file /home/ana/.config/iohr/config.toml [profiles.work]" },
    "proxy":       { "value": "http://<redacted>@proxy.corp:3128", "source": "env HTTPS_PROXY" }
  },
  "credential": {
    "source": "file",
    "kind": "client_credentials",
    "tried": [
      { "source": "code", "result": "skipped", "reason": "none set" },
      { "source": "env", "result": "skipped", "reason": "INORBIT_TOKEN, INORBIT_TOKEN_FILE and INORBIT_KEY_ID are not set" },
      { "source": "workload", "result": "skipped", "reason": "not offered by the platform yet" },
      { "source": "file", "result": "used" }
    ]
  },
  "pipeline": ["request_id", "user_agent", "idempotency_key", "call_tracing", "deadline", "retry", "auth", "rate_limit", "attempt_tracing", "logging", "hooks", "timeout"],
  "ignored": [
    { "key": "colour", "source": "file /home/ana/.config/iohr/config.toml [profiles.work]", "reason": "unknown key" }
  ]
}
```

- Only settings with a value appear, defaults included. A secret's value is always
  `<redacted>`; the key id is not secret and is shown. A URL's user-info is redacted.
- `ignored` lists what was read and not used: unknown file keys, settings a caller-supplied
  HTTP client makes meaningless (section 6.6), scopes a `cli` or token credential does not
  use.
- The command line prints the same document with `iohr sdk config [--profile NAME]
  [--for TYPE]` (iohr 0.1.0-alpha.9 and later), so "what will my service see" has a
  one-line answer. `--profile` stands for `profile` in code (source `code`), `--for`
  resolves for a typed profile, and `IOHR_PROFILE` is not read. A configuration `load`
  would refuse exits 1 with the `ConfigError`'s text on stderr. The command line
  resolves with the Rust runtime's own `inorbithr::config`, so the two cannot disagree.
- When no source has credentials, the `ConfigError` holds one problem with the setting
  `credential` and an empty source, whose message is the chain's (section 5.1). When it
  is the only problem, the error's text is that message alone.

For tests, `load` accepts its environment and file system as inputs (section 9.2), so a
test can resolve a configuration without touching the process environment.

## 3. Settings catalogue

Scope: **profile** settings belong to one account and are credential or endpoint
settings; **process** settings are about how this program talks to the network. Both
follow section 2.3. "File" says whether the key may appear in the config file.

### 3.1 Endpoint and profile

| Setting | Environment | File | Type | Default | Meaning |
|---|---|---|---|---|---|
| `profile` | `INORBIT_PROFILE` | top-level `default` | name | none | The file profile (section 2.2); public client only |
| `config_file` | `INORBIT_CONFIG_FILE` | no | path or `off` | the OS location (section 4.1) | Which file to read; `off` reads none |
| `base_url` | `INORBIT_BASE_URL` | yes | URL | `https://api.inorbit.hr` | The API origin. `https://`, or `http://` on loopback only (SR-07) |
| `token_url` | `INORBIT_TOKEN_URL` | yes | URL | `https://auth.inorbit.hr/oauth2/token` | The token endpoint; same rule |
| `region` | `INORBIT_REGION` (reserved) | reserved | `eu`, `us` | none | Reserved until the API offers regions (SR-09); setting it today is a `ConfigError` |

### 3.2 Credentials

| Setting | Environment | File | Type | Default | Meaning |
|---|---|---|---|---|---|
| `key_id` | `INORBIT_KEY_ID` | yes | string | none | An API key's id (`ak_...`), the OAuth client id |
| `key_secret` | `INORBIT_KEY_SECRET` | **never** | secret | none | The key's secret |
| `key_secret_file` | `INORBIT_KEY_SECRET_FILE` | yes | path | none | A file holding the secret, read before every token exchange (rotation) |
| `scopes` | `INORBIT_SCOPES` | yes | list | none | Scopes to ask for with a key; required with a key |
| `token` | `INORBIT_TOKEN` | **never** | secret | none | A bearer token used as is (an API token, RFC 0016) |
| `token_file` | `INORBIT_TOKEN_FILE` | yes | path | none | A file holding a bearer token, re-read when it changes |
| `credential_sources` | `INORBIT_CREDENTIAL_SOURCES` | yes | list of `env`, `workload`, `file`, `login`, `cli` | all five | Which credential sources the chain may use (section 5.1). Code is always allowed |
| `cli_path` | `INORBIT_CLI_PATH` | yes | path | `iohr` on `PATH` | The command line the `cli` source runs |

### 3.3 Time and retries

| Setting | Environment | File | Type | Default | Meaning |
|---|---|---|---|---|---|
| `connect_timeout` | `INORBIT_CONNECT_TIMEOUT` | yes | duration | 10 s | DNS, TCP and TLS, per connection |
| `timeout` | `INORBIT_TIMEOUT` | yes | duration | 30 s | One attempt: from sending to the last byte of the answer |
| `total_timeout` | `INORBIT_TOTAL_TIMEOUT` | yes | duration | 120 s | One call, every attempt and every wait included. A caller's own deadline that is shorter wins |
| `stream_idle_timeout` | `INORBIT_STREAM_IDLE_TIMEOUT` | yes | duration | 45 s | A stream silent this long ends (design.md section 7) |
| `max_retries` | `INORBIT_MAX_RETRIES` | yes | integer, 0 or more | 2 | Retries, not attempts; `0` disables |
| `retry_base_delay` | `INORBIT_RETRY_BASE_DELAY` | yes | duration | 500 ms | Exponential backoff base, full jitter |
| `retry_max_delay` | `INORBIT_RETRY_MAX_DELAY` | yes | duration | 8 s | Backoff cap |
| `retry_after_max` | `INORBIT_RETRY_AFTER_MAX` | yes | duration | 60 s | The longest `Retry-After` the client waits; a longer one ends the call with the error |
| `retry_budget` | `INORBIT_RETRY_BUDGET` | yes | boolean | `true` | The per-client retry quota (section 7.4) |
| `streams` | `INORBIT_STREAMS` | yes | `sse`, `socket` | `sse` | How streams open (design.md section 7) |

### 3.4 Network

| Setting | Environment | File | Type | Default | Meaning |
|---|---|---|---|---|---|
| `proxy` | `INORBIT_PROXY`, then `https_proxy`, then `HTTPS_PROXY` | yes, without user-info | URL or `off` | none | Section 6.2. User-info in the URL is a secret: code and environment only |
| `no_proxy` | `INORBIT_NO_PROXY`, then `no_proxy`, then `NO_PROXY` | yes | list | none | Section 6.2 |
| `ca_bundle` | `INORBIT_CA_BUNDLE` | yes | path | none | PEM certificates **added** to the trust store (SR-03) |
| `system_trust` | `INORBIT_SYSTEM_TRUST` | yes | boolean | `true` | `false` trusts `ca_bundle` only, for a private gateway |
| `client_cert` | `INORBIT_CLIENT_CERT` | yes | path | none | PEM client certificate chain for mTLS (SR-04) |
| `client_key` | `INORBIT_CLIENT_KEY` | yes | path | none | PEM private key for `client_cert` |
| `client_key_password` | `INORBIT_CLIENT_KEY_PASSWORD` | **never** | secret | none | For an encrypted key |
| `pinned_keys` | `INORBIT_PINNED_KEYS` | yes | list of base64 SPKI SHA-256 | none | Opt-in pinning, at least two pins (SR-06) |

### 3.5 Observability and behaviour

| Setting | Environment | File | Type | Default | Meaning |
|---|---|---|---|---|---|
| `log` | `INORBIT_LOG` | yes | `off`, `error`, `warn`, `info`, `debug` | `off` | Section 7.9 |
| `log_headers` | `INORBIT_LOG_HEADERS` | yes | boolean | `false` | Log allowlisted header values at `debug` |
| `log_allow_headers` | `INORBIT_LOG_ALLOW_HEADERS` | yes | list | none | Header names added to the allowlist; the never-log list still applies |
| `tracing` | `INORBIT_TRACING` | yes | boolean | `true` when an OpenTelemetry integration is installed | Section 7.10 |
| `metrics` | `INORBIT_METRICS` | yes | boolean | same as `tracing` | Section 7.10 |
| `rate_limit` | `INORBIT_RATE_LIMIT` | yes | `observe`, `wait`, `off` | `observe` | Section 7.8 |
| `user_agent_suffix` | `INORBIT_USER_AGENT_SUFFIX` | yes | string | none | Appended to the user agent: RFC 9110 product tokens, at most 128 characters |

Code-only options (no environment variable, no file key, because they hold objects):
`token_provider` (a credential), `http_client`, `pipeline`, `hooks`, `logger`, `redact`,
`tracer_provider` and `meter_provider`, `executor` (Java), and per-call options
(`timeout`, cancellation, `idempotency_key`, `traceparent`).

## 4. The config file

### 4.1 Location

The SDK reads the command line's file, so `iohr login` is enough for a working client.
The first rule that applies wins:

1. `config_file` in code (`off` reads no file);
2. `INORBIT_CONFIG_FILE` (`off` reads no file);
3. `$IOHR_CONFIG_DIR/config.toml`, the command line's own override;
4. the command line's default directory (its `etcetera` native strategy,
   `cli/docs/files-and-dependencies.md`):

| OS | File |
|---|---|
| Linux and other Unix | `$XDG_CONFIG_HOME/iohr/config.toml`, or `~/.config/iohr/config.toml` when `XDG_CONFIG_HOME` is unset or not absolute |
| macOS | `~/Library/Application Support/hr.InOrbit.iohr/config.toml` |
| Windows | `%APPDATA%\InOrbit\iohr\config\config.toml` |

- A file named by rule 1 or 2 that does not exist is a `ConfigError`. A file at rule 3 or
  4 that does not exist is normal: there is no file layer.
- No home directory (a serverless sandbox, a distroless container) is the same as no file.
- Where the runtime has no file system (browsers, edge workers), the file layer and the
  `cli` source are skipped and `describe()` says so.
- The file is read once, at `load`. At most 1 MiB; larger is a `ConfigError`.

### 4.2 Format

TOML 1.0, the command line's format. One file holds the command line's keys and the
SDK's:

```toml
default = "work"                    # set by iohr login / iohr profile use

[sdk]                               # every profile, below its own table
log = "warn"
proxy = "http://proxy.corp.example:3128"
no_proxy = "localhost,.corp.example"
ca_bundle = "~/certs/corp-root.pem"

[profiles.work]                     # written by iohr login
kind = "person"
account = "acc_8d2e"
account_pinned = true               # set by `iohr login --account` or `iohr profile account`
storage = "keyring"

[profiles.ci]                       # written by hand or by configuration management
key_id = "ak_7f3c"
key_secret_file = "/run/secrets/inorbit-ci"
scopes = ["identity:read", "radar:read"]
timeout = "10s"
max_retries = 4

[runner]                            # iohr runner, every profile (section 4.3)
capacity = 4
kinds = ["coordinate", "build"]
workspace_keep_days = 14
workspace_max_gb = 200

[profiles.ci.runner]                # this profile's runner, over [runner]
capacity = 8

[project]                           # iohr project init (section 4.4)
template = "coordinated"

[ask]                               # iohr ask (section 4.5)
agent = "claude"
model = "haiku"
allow_edits = false
permissions = "prompt"
mode = "manual"
thinking = "show"
hints = "sometimes"
menu_key = "down"
read = []                           # more folders Io may read (below)

[sync]                              # iohr sync (section 4.6)
background = false

[memory]                            # iohr memory (section 4.7)
scope = "project"
sync = false

[panel]                             # the floating panel (section 4.8)
mouse = "menu"
chat = "on"

[doctor]                            # `iohr doctor` and the `?` card (section 4.9)
auto_fix = false
```

Rules:

- The file layer for a profile is its `[profiles.<name>]` table over the `[sdk]` table.
  With no profile chosen, only `[sdk]` applies.
- The command line's keys (`kind`, `account`, `account_pinned`, `storage`, `issuer`, `client_id`, and the
  top-level `ext`) are read by the `cli` credential source and otherwise left alone.
- `account_pinned = true` means the account was chosen (by `iohr login --account` or
  `iohr profile account`) and a later `iohr login` keeps it. Absent, a sign-in picks the
  account again: the `default_account_id` preference when you belong to it, else your own.
- **Secrets are never in the file.** `key_secret`, `token`, `client_key_password` and a
  `proxy` URL with user-info are a `ConfigError` naming the file and the table, with the
  way out: `key_secret_file`, `token_file`, the environment, or `iohr login`. A secret
  that sits in a file the SDK reads, and that dotfile backups and support bundles copy,
  is the leak SR-24 exists to prevent.
- Unknown keys are ignored and listed in `describe()`'s `ignored`, so a newer command
  line or SDK can add keys without breaking an older reader, and a typo is still visible.
- A value of the wrong type is a `ConfigError`, the same as a bad environment value.

The command line keeps what it does not own. It changes only `default`, its own profile
keys (`kind`, `account`, `account_pinned`, `storage`, `issuer`, `client_id`) and the `[ext]` table, and keeps
every other key, table and comment (`toml_edit`). A profile without `kind` holds SDK keys
only: `iohr` does not list it as one of its profiles. `iohr logout` removes the profile's
command-line keys and leaves its SDK keys; the table goes when nothing is left.

### 4.3 The runner tables

`iohr runner` reads `[runner]` and the chosen profile's `[profiles.<name>.runner]` (the
profile's keys win), and its flags win over both. `iohr upgrade` reads
`upgrade_sign_identity` from the same two tables. The SDK does not read them.

`iohr runner` runs on macOS and Linux. It is not supported on Windows yet: `iohr runner
run` refuses to start there. What a runner sends, the hosts it reaches and how its
automatic upgrade is checked are in [SECURITY.md, "The runner"](../SECURITY.md#the-runner).

| Key | Values | Default | Read by |
|---|---|---|---|
| `capacity` | 1 to 32 | as registered | `register` and `run`: the turns the runner takes at once |
| `kinds` | `coordinate`, `build` | both | `register` and `run`: the turn classes the runner takes |
| `always_on` | true or false | false | `register` |
| `name` | text | the host name | `register`, and `run` to find the runner |
| `id` | a runner id (`rnr_...`) | not set | `run` and `gate-report`: the runner they drive when this machine's key matches more than one; `register` refreshes that one. `--runner` and `IOHR_RUNNER_ID` win over it |
| `kube_context` | a kubeconfig context name | not set | `run`: the cluster approved host actions reach, passed to every `kubectl` call as `--context` |
| `kubeconfig` | an absolute path | not set | `run`: the kubeconfig the pinned `kubectl` reads, passed as `--kubeconfig` |
| `build_volume` | an absolute path | not set | `run`, at start: the volume whose free space pauses new build turns; unset, there is no such pause |
| `build_volume_min_free_gb` | a whole number of GB, 1 or more; needs `build_volume` | 100 | `run`, at start: the free space `build_volume` keeps for new build turns |
| `auto_upgrade` | true or false | true | `run`: look for a newer `iohr` release and install it (below); `--no-auto-upgrade` turns it off for one run |
| `upgrade_interval_minutes` | 5 to 10080 | 60 | `run`: minutes between looks for a newer release |
| `upgrade_restart` | `exec` or `exit` | `exec` | `run`: how the runner starts the new binary (below) |
| `upgrade_sign_identity` | `auto`, a code-signing identity, or `-` | not set: `auto` when the keychain holds an identity, else off | `run` and `iohr upgrade`, macOS only: sign each new `iohr` with this identity before it is installed (below); `IOHR_SIGN_IDENTITY` wins over it |
| `user_units` | user service unit names (`<name>.service`) | not set | `run`: the only units an approved `systemd.user-restart` may restart; unset or empty, every one is refused before it starts |
| `core_checkout` | an absolute path to a core checkout (it holds `mise.toml`) | not set | `run`: where an approved `build.sweep-targets` runs `mise run target:sweep` or `target:guard`, and where an approved `agent.install-checks` reads core's check files with `git` and `disk.prune` with the target `host` runs `mise run host:prune`; unset, every sweep and install is refused before it starts |
| `claude_auth` | `api`, `plan` or `any` | `api` | `register` and `run`: how `claude` may sign in for a turn: `api` takes only an Anthropic API key (`iohr runner api-key set`); `plan` takes only your own Claude plan, for personal use only (below), and leaves a stored key unused; `any` allows either. A server policy can narrow it, never widen it |
| `codex_auth` | `api`, `plan` or `any` | `any` | `run`: the same for Codex turns |
| `allow_host_git_credentials` | true or false | false | `run`: a job whose lease brings no GitHub token may use this machine's own `gh` sign-in to fetch and push; false, such a job fails before its checkout, saying why |
| `workspace_keep_days` | 1 to 3650 | 14 | `run` and `prune`: a job checkout, repository mirror or build directory nothing has used for this many days is removed (below) |
| `workspace_max_gb` | 1 or more (GB, 10^9 bytes) | not set (no cap) | `run` and `prune`: while the checkouts, mirrors and build directories take more than this, the oldest unused go first |

With neither `kube_context` nor `kubeconfig` set, the runner refuses every approved Kubernetes action. An approved action whose tool this runner lacks (no cluster for a Kubernetes action, no `docker`, `gh`, `mise`, `systemctl`, `git`, `df` or `helm` on its `PATH`, no `~/.inorbit/roll/remote-roll.sh` for `roll.task`, no `core_checkout` for `build.sweep-targets`, `agent.install-checks` or `disk.prune` with the target `host`, no cluster for `helm.runner-scale`, a system that is not Linux for `disk.prune`, no `~/.config/iohr-agent/checks.toml` or an agent unit outside `user_units` for `agent.install-checks`) is refused before it is reported started, as `not_allowed_here`, so the ask shows why and nothing ran.

One machine key holds one runner. `register` finds the runner this machine's key already
holds, whatever name it was registered under, and says "already registered" rather than
making a second one. When the key matches more than one runner (an older `iohr` could
register twice), `run` and `gate-report` refuse to guess and list the ids: pin one with `id` in
the profile's runner table (or `--runner <id>`, or `IOHR_RUNNER_ID`), then
revoke the others. `register` prints the `id = "rnr_..."` line to add.

#### How `claude` signs in

A runner's `claude` turns run on an Anthropic API key, the path for organisations and
teams. `iohr runner api-key set` stores the key in the profile's credential store (the
OS keychain, or the owner-only file with `--insecure-storage`), keyed by account: it
reads the key from a prompt with no echo, `--stdin` or `--file PATH`, never from an
argument, and never prints it. `iohr runner api-key remove` deletes it. The runner reads
the key when it starts (restart it after a change) and hands it only to the `claude`
process it starts, as `ANTHROPIC_API_KEY` with `CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1`
beside it, so the tools `claude` runs do not inherit it. The key never reaches a log,
the coordinator, the config file or another child. `claude` sends its requests to
Anthropic directly; InOrbit does not proxy them.

Running on your own Claude plan instead is personal use only and off by default. It
takes both `claude_auth = "any"` or `"plan"` in the runner table (only the local file turns it on;
the server never does) and the notice accepted on this machine:
`iohr runner personal-use` shows it, `--accept` accepts it and `--withdraw` takes the
acceptance back. The acceptance is stored in `runner/personal-use.json` under the
config directory, with the notice's version and the date only, and holds for 365 days
or until the notice changes. In this mode the runner takes one turn at a time, only work
you assigned yourself, and says so when it starts. Under `api`, a turn on your own
plan is refused with a message that names `iohr runner api-key set`; under `plan`, a turn
on an API key is refused with one that names `claude`, then `/login`.

The coordinator's lease can carry a policy per provider as well; a turn runs only on a
sign-in both that and the runner's own setting allow, and a value the runner does not
know counts as `api`. `claude_auth` and `codex_auth` are read again on SIGHUP; the stored key is
not.

`iohr runner run` sends `capacity`, its version and `kinds` on every heartbeat, so the
coordinator offers that many slots within one beat, without registering again. On
SIGHUP it reads the file again: a valid change applies on the next beat, an invalid one
is refused with a note and the settings in use stay. Lowering `capacity` never stops a
running turn; new turns wait until fewer run. A coordinator older than this sends a 400
for the new fields, and the runner falls back to the old heartbeat.

With `build_volume` set, while that volume exists and has less than
`build_volume_min_free_gb` (default 100) GB free, the runner drops `build` from the kinds
it declares until the volume has room again (`none` when nothing is left, so the
coordinator offers it nothing new). With no `build_volume` there is no such pause, and
`run` says so when it starts. `iohr runner config show [--json]` prints each value in
effect, where it came from and the build volume's free space, without signing in.

A job's GitHub access comes from its lease: the token the coordinator sends for the
account's GitHub App installation. When a lease brings none, the runner uses this
machine's own `gh` sign-in only with `allow_host_git_credentials = true`; otherwise the
job fails before anything is fetched, and the reason names the setting and the GitHub
App. Turn it on only on a machine whose `gh` account may push to every repository the
runner's account sends it.

The runner keeps its job checkouts under `runner/coordinate/checkouts/` in the config
directory, one bare mirror per repository under `runner/mirrors/` and one shared build
directory per repository under `runner/target/`. While it holds no lease, at most once an
hour and never in its first 5 minutes, `iohr runner run` removes what nothing has used
for `workspace_keep_days`, and with `workspace_max_gb` set it removes the oldest unused
first until the total is under the cap. A checkout a live lease holds is never removed:
the runner holds an operating-system lock on it from before the checkout is made until
the lease's work has ended, and the removal takes that lock first. A mirror goes only
when no checkout is left on it, and nothing used in the last hour goes, even over the
cap. `iohr runner prune` does the same at once, without signing in; `--dry-run` lists
what it would remove (kind, path, days idle, size and why) and removes nothing, and
`--json` prints the same as data.

`iohr runner service install` starts the runner when you sign in to the machine and
starts it again when it stops, with no `sudo`. On macOS it writes the user agent
`~/Library/LaunchAgents/hr.inorbit.runner.plist` (label `hr.inorbit.runner`, or
`hr.inorbit.runner-<profile>` with `--profile`; log in
`~/Library/Logs/InOrbit/runner.log`) and loads it with `launchctl bootstrap gui/<uid>`.
On Linux it writes `~/.config/systemd/user/iohr-runner.service` (or
`iohr-runner-<profile>.service`; `$XDG_CONFIG_HOME` is used when set), then runs
`systemctl --user daemon-reload`, `enable` and `restart`; `loginctl enable-linger` keeps
it running after you sign out. The service runs this `iohr` by its full path, with
`HOME`, the current `PATH` and `IOHR_CONFIG_DIR` when set, `KeepAlive` or
`Restart=always`, and 10 seconds between restarts. An existing file that differs is
replaced only with `--force`. Each step is printed as it runs; `--dry-run` prints the
steps and the file and changes nothing. Other systems are refused with exit code 1.

`iohr runner service uninstall` stops and removes that service. With `--purge` it also
removes this machine's runner key and approvals run key for the account from the
credential store, the account's approvals state, and, when no other runner service is
installed for this user and no lease holds a checkout, the shared checkouts, mirrors,
build directories and `runner/last-upgrade`; otherwise nothing shared is removed and it
says why. `--purge` needs a sign-in to know the account (`--account` picks one). The
runner stays registered with the coordinator under the same name, and this machine no
longer holds its key.

`iohr runner run` keeps itself on the latest released `iohr`. About a minute after it
starts, and then every `upgrade_interval_minutes` plus up to 10 percent of jitter, it asks
for the newest complete release (the same lookup and the same verified install as
`iohr upgrade`). A release that is strictly newer by semver, prereleases ordered, starts
a drain: the heartbeats declare `none`, an offered lease is left to expire, approved runs
start nothing new, and nothing is installed until no job is leased or running. A drain
that lasts 4 hours gives up, takes work again and counts as a failure. After the install
the file's own `--version` must say the new version, then the runner restarts:

- `exec` (default): the same process becomes the new binary, with the same arguments and
  environment. The process id stays, so launchd and systemd see no stop and nothing can
  be left stopped.
- `exit`: the runner ends with code 75 (`EX_TEMPFAIL`) and the supervisor starts the new
  binary. It needs launchd with `KeepAlive` true or `SuccessfulExit` false, or systemd
  with `Restart=always` or `on-failure`. The runner finds its supervisor from
  `INVOCATION_ID` (systemd) or `XPC_SERVICE_NAME` with a parent process id of 1
  (launchd); with neither it uses `exec`. Use `exit` for a Homebrew install on Linux,
  where cleanup can remove the path the old binary ran from.

The command line's exit codes are 0 success, 1 a failed call, 2 a usage error, 3 not
signed in, 4 forbidden by scope, role or plan, and 75 (`EX_TEMPFAIL`) for a runner that
installed a newer `iohr` and stopped for its supervisor to start it (`upgrade_restart =
"exit"`); 75 prints nothing and is not a failure.

A failed look, install, version check or restart is one line in the log, never a token.
The old version keeps running and the runner waits 5 minutes, then 10, 20 and so on up to
the interval (and never over 6 hours) before it tries again. `runner/last-upgrade` in the
config directory holds the version and the time of the last install, and the same version
is not installed twice within 24 hours, so a binary that cannot start cannot loop. A copy
installed by apt is reported once per version and skipped (use `apt upgrade`). A SIGHUP
reads `auto_upgrade`, `upgrade_interval_minutes`, `upgrade_restart` and
`upgrade_sign_identity` again.

On macOS the keychain ties an "Always Allow" grant to the signature of the program it
was given to. A released `iohr` is signed ad hoc, so that signature is the binary's own
hash, and every upgrade would make macOS ask for the keychain password again. So
`iohr upgrade` and the runner sign the new binary with the `upgrade_sign_identity`
identity and the fixed identifier `hr.inorbit.iohr` before its `--version` check and
before it replaces the old file. The signature then names the identifier and the
certificate, which stay the same from one release to the next, so the grant holds: the
first signed install asks once more, the next ones do not. `auto` takes the first valid
`Developer ID Application` identity that `security find-identity -v -p codesigning`
lists, else the first `Apple Development` one; any other value names an identity as
`codesign --sign` takes it; empty or `-` signs nothing. Not set works as `auto` when the
keychain holds such an identity and signs nothing, without a note, when it holds none
(before 2026-11-29 not set meant off). `IOHR_SIGN_IDENTITY` takes the same values and
wins over both tables. Only a binary signed ad hoc or not at
all is signed; one already signed with a certificate is installed as released. A
signature that fails, takes more than 30 seconds, or leaves a binary that does not run
keeps the release as downloaded and prints one note; the upgrade never fails because of
it. `codesign` may ask once for access to the signing key. A Homebrew install is
upgraded by `brew` and keeps the signature it ships with. Other systems ignore the key.

### 4.4 The project table

`iohr project init` (alias `create`) reads `[project]`; its `--template` flag wins over it.
The coordinated template, the default, also makes the project's Planner plan; `--plan-id PLAN`
uses one you have and `--no-plan` skips the step (signed out it is skipped on its own, with
exit code 0; `cli/docs/projects.md`, "The Planner plan").
The SDK does not read it, and `iohr` never writes it: a person edits it.

| Key | Values | Default | Read by |
|---|---|---|---|
| `template` | a name from `iohr project template list` that is live | `coordinated` | `iohr project init`, `create` and the default `template list` marks |

### 4.5 The ask table

`iohr ask "..."` runs your own agent once, in the current folder, in print mode: no session
opens and nothing is kept. It draws the run in the terminal as it happens: what the agent
thinks (dim, italic, in a quiet block under a `thinking` header), each tool it uses as one row
(`⏺ Read src/x.rs`), the answer as it streams, and a short dim footer with the model, time,
turns, cost and the AI label. A spinner shows until the first event. It reads `[ask]`; the
flags win over it for one call. `iohr` never writes it, and never stores or logs the question
or the answer.
The `?` prompt of `iohr shell hook zsh` (and `--headless`, `--card` or a context flag such as
`--cwd` or `--last-command`) uses one capped, read-only `claude -p` run instead, answered once
and drawn as a card.

| Key | Values | Default | Read by |
|---|---|---|---|
| `via` | `local` (your own agent); `io` is reserved and says "not built yet" | `local` | `iohr ask` |
| `agent` | `claude` (Claude Code, `claude -p --output-format stream-json --verbose --include-partial-messages --no-session-persistence`) or `codex` (`codex exec --json --ephemeral --skip-git-repo-check --sandbox read-only`) | `claude` | `iohr ask` |
| `model` | any model name the agent knows; may not start with `-` | `haiku` for `claude`, the agent's own for `codex` | `iohr ask` |
| `allow_edits` | `true` lets the agent edit files: `--permission-mode acceptEdits` for `claude`, `--sandbox workspace-write` for `codex` | `false` | `iohr ask` |
| `permissions` | What the `?` card may run: `prompt` (the person's rules decide, then Io asks in the terminal), `rules` (the rules only; the rest is refused and listed after the answer) or `deny` (no commands at all, the earlier behaviour); `IOHR_ASK_PERMISSIONS` and `--permissions` win over it | `prompt` at a terminal, `rules` without one (and under `--json`) | `iohr ask --headless`, `--card` |
| `thinking` | `show` or `collapse` (a one-line `▸ thinking` marker) | `show` | `iohr ask` |
| `hints` | `sometimes`, `always` or `never` (the footer of the `?` card, below) | `sometimes` | `iohr ask` |
| `mode` | The mode of every answer (PRD 0197): `manual` (rules first, then Io asks before each command), `plan` (read only: Io answers with a plan, changes nothing and runs nothing) or `auto` (a command no rule decides runs without asking; a deny rule, the secret list and a command `iohr` cannot read to check them still refuse it); `IOHR_ASK_MODE` and `--mode` win over it, and it beats `permissions` | `manual` at a terminal, `rules` without one | `iohr ask`, `iohr shell hook zsh` |
| `menu_key` | The key that opens the action menu under a `?` card, on an empty line: `down` (the Down arrow), `ctrl-g`, `alt-enter` or `off`; read when `iohr shell hook zsh` prints the hook, so open a new shell after a change | `down` | `iohr shell hook zsh` |
| `read` | More folders Io may read besides the working folder, a list such as `["~/notes", "/srv/docs"]` (a leading `~/` is your home folder); at most 8 in all. `IOHR_ASK_READ` (a path list, `:` apart on Unix and `;` on Windows) and `--read FOLDER` (also `--add-dir FOLDER`, repeatable) add to it; the three sources add up and a folder named twice counts once. Each folder goes through the same check as a yes at the card: it must exist, be listable and not be a secret place (such as `~/.ssh`), else `iohr ask` stops with a usage error and starts nothing; the secret-file deny rules stay on beside every added folder. A folder that is too broad is refused too: the filesystem root, your home folder (only an explicit `--read ~` names it), every folder above your home folder and above `~/.ssh`, `~/.aws`, `~/.gnupg`, `~/.kube` or `~/Library/Keychains` (the check ignores case on macOS). `IOHR_ASK_READ` and `[ask] read` select the file-tool run the way `--read` does; `--interactive` streams without folder grants and says so on stderr. Each folder given is written to `permissions.log` (source `flag`, `env`, `config`, `trust` or `card`, and the path, never contents) and listed in `--json` `context.folders` | none | `iohr ask --headless`, `--card` |

Flags: `--agent`, `--via`, `--model`, `--mode`, `--allow-edits`, `--permissions`, `--thinking`, `--read` (repeatable, alias `--add-dir`), `--dry-run`. In the streamed
run a shell command is never allowed, with or without `--allow-edits`; the agent's default
permissions stay in force. The headless run (the `?` card) can run a command only through the
permission rules below. `--dry-run` prints the exact command line and starts nothing (with
`--json` it is one object with `dry_run`, `via`, `agent`, `found`, `program` and `args`).

#### Modes: manual, plan, auto

`--mode manual|plan|auto` (or `IOHR_ASK_MODE`, or `[ask] mode`) picks how Io treats a call no rule
decides. The flag and the environment beat the file; inside one layer `mode` beats the older
`permissions`. `--permissions` takes the same three words (and still `prompt` for manual, `rules`
and `deny`), and `--allow-edits` keeps its meaning, so nothing that worked stops working.

| Mode | On the `?` card (headless) | In the streamed run | Codex |
|---|---|---|---|
| `manual` | Rules first, then Io asks before each command at a terminal (without one it is `rules`). The default. | The agent's own permissions | default sandbox |
| `plan` | Read-only tools, `--permission-mode plan` and a brief that asks for a plan: no shell, no broker, no edits, also beside `--allow-edits` | `--permission-mode plan`, the shell and the secret reads closed | `--sandbox read-only` (Codex has no plan mode) |
| `auto` | A command no rule decides runs without asking. A deny rule and the secret list still win and are never weakened; a command that cannot be read to check them (a `$(...)`, a backtick, a redirect) is refused, and the audit log says `allowed, auto mode` or `command cannot be checked` | The same as `--allow-edits` (files only): the streamed run has no broker, so a shell command stays refused | as `--allow-edits` |

The card says the mode in its header (`manual mode`, `plan mode`, `auto mode`) and under `plan` or
`auto` the line that says what was read says what was and was not run. `--dry-run` prints the
streamed command line only: the broker's flags are added when a card run starts.

In a shell with the hook (`iohr shell hook zsh`), Shift+Tab on a line that starts with `?` (or a
bare `?`) goes to the next mode, manual to plan to auto and back to manual, and says which under
the prompt; on any other line the key does what it did before. The shell starts in the mode
`IOHR_ASK_MODE` or `[ask] mode` name (`manual` when they say nothing) and keeps the one you
chose until it ends; every question carries it as `--mode`. Read when the hook is printed, so
open a new shell after a change to the config.

#### Asking before Io runs a command

The `?` card (and `--headless`, `--card`) gives Io a Bash tool, and the person decides what it
runs. Claude Code is started with `--permission-prompt-tool` pointing at a small MCP server that
`iohr` itself serves (`iohr permission-server`, hidden), which talks to the card over a private
unix socket in a folder only you can open (removed when the card ends)
(<https://code.claude.com/docs/en/cli-reference>, <https://code.claude.com/docs/en/agent-sdk/permissions>).
Your rules decide first; a command they do not cover is asked as a small Io card on stderr,
with the AI badge in its header, the command, the folder and the same numbered action bar as the
`?` menu:

```text
╭─ ◆ Io  AI request  ─────────────────────────────────────────────── permission
│  Io (AI) wants to run
│    ls -la
│  in my-project
│
│    [1] Allow once              y  this time only
│    [2] Always in this project  a  saves a rule here
│  › [3] No                      n  Io carries on without it
╰─ ↑↓ move · 1-9 or letter pick · enter · esc
```

The arrows and Enter pick the highlighted row, `1`-`9` pick a row, `y` runs it once, `a` runs it
and saves the narrowest rule (`Bash(ls:*)`, never `Bash(*)`) to `.inorbit/permissions.toml`
(the second row is there only when such a rule can be saved), `n`, `q`, Esc, Ctrl-C or no
answer refuses it. The bar starts on No, so a stray Enter never allows anything. Once you have
answered, the question is erased and its result goes inside the answer card it led to, as one
quiet row above the footer in plain words (`✓ ls allowed in this project from now on`,
`✓ ls allowed this time`, `✗ rm not allowed`); after an always, the rule and the file it went
to sit dimmed under it (`Bash(ls:*) · .inorbit/permissions.toml`). An always is also an Undo in
the card's action row (below): it takes the rule back through the code `iohr permissions remove`
uses, and says so under the card. With no action row (no colour, no hook) the result is a plain
line on stderr instead, and for an always it ends with the command that undoes it
(`iohr permissions remove 'Bash(ls:*)'`). `--json` carries the results in `permissions`, an array
(empty when nobody was asked, which is always so under `--json`) of `{grant, subject, rules,
file, saved, not_saved}`, with `grant` one of `once`, `always` or `no`. A long command is wrapped to three lines and the card says how many characters
it left out. With `NO_COLOR`, `TERM=dumb`, a terminal under 40 columns, or no terminal, the ask
is one plain line, as it was:

```text
Io (AI) wants to run `ls -la` in my-project · y once · a always in this project · n no
```

Rules use Claude Code's
grammar (<https://code.claude.com/docs/en/permissions>) in two TOML files, the project's
`.inorbit/permissions.toml` and the user's `permissions.toml` in the iohr config folder:

```toml
allow = ["Bash(ls:*)", "Bash(git status:*)", "Read(src/**)"]
deny  = ["Bash(rm:*)"]
```

Deny beats allow, and the secret-file rules (keys, `.env`, credentials, `.ssh`, `.aws`,
`.kube`, token files, Terraform state) beat everything: no rule and no answer can allow them. A shell line with `$(...)`,
backticks or a write redirect is never allowed by a rule, and a compound line (`a && b`) is
allowed only when every part is. Every decision is appended to `.inorbit/permissions.log`
(time, tool, the rule, the outcome, who); command output and file contents are never written.
`iohr permissions list|allow|deny|remove|check [--project|--user]` edits and tests the rules
(`allow` refuses a rule that could open a secret file and a blanket `Bash(*)`; exit 2).
In `rules` mode, and where there is no terminal, a command no rule allows is refused and the
answer is followed by the rule that would allow it (`iohr permissions allow '<rule>'`).
A repository can ship its own `.inorbit/permissions.toml`: read it before you trust a clone,
because an allow rule in it runs without asking.

With no colour (stderr is not a terminal, `NO_COLOR` is set, `TERM` is unset or `dumb`) only
the answer is printed, on stdout; the thinking, tool rows, footer and spinner are not drawn.
With `--json` the agent's own event lines are passed through untouched, one per line, followed
by one `{"type":"iohr_summary",...}` line (agent, via, exit code, duration). Either way the
command exits with the agent's code, and with 1 when the agent reports a failed run.

The card asks back instead of stopping at "not known". Inside a project (a folder with `.git` or
`.inorbit` above it) iohr reads, itself and with the git command line, the branch, the last five
commits (one line each) and the `git status --porcelain` counts, and puts them in the prompt as
facts; the model has no tools and is told never to say it cannot run git while they are there.
When an answer needs something only you can tell (what the project is for), the model may add
up to two questions, each with two to four short choices; iohr validates them (a broken block is
dropped and never shown) and draws them under the answer: keys `1` to `4` pick a choice, `o` types
your own, `s` skips that question, Esc or `q` skips all, and a skip saves nothing. An answer is
kept by iohr, never the model: a note in `.inorbit/memory/` (refused when it looks like a
secret) and, for the purpose, `[project] description` in `inorbit.toml`; the answer is then
refreshed once, with the note in hand, and never asks again. With no terminal, or under `--json`,
the questions are plain lines on stderr (`Question for you: ... [1] ... [2] ...`; nothing is
saved, `iohr memory remember` keeps one) and `--json` carries them in `questions`. When the
account has open asks, one dim line under the card says how many wait and that Down then `a` opens
them (the menu's Asks entry puts `iohr asks list` on the prompt); offline or signed out it says
nothing.

The menu stays open until a letter picks an action, or Esc, `q` or Ctrl-C closes it: a terminal
resize, a stray signal or an arrow key's tail bytes (an application-mode Down sends `ESC O B`)
do not close it or pick an action. Only a real terminal error closes it, with one line on stderr.

The card's header is `Io`, with the agent, the model, the mode and the time on the right, so the AI is named on every card; a failed answer also says "no answer". Its footer is the full disclosure (what was
read, that nothing was run, that an AI model under your own subscription got the folder, and
to check the answer) on the first card ever, whenever that text changes, and about once a
day; every other card closes with one short hint, taken in turn from "`??` follows up" and
"`iohr ask --help` for flags" (the header already names the agent and the model). `INORBIT_ASK=0` in the
environment turns `?` off; the card does not say so. `hints = "always"` shows the full disclosure every time; `"never"` shows it
on the first card and when the text changes, and nothing otherwise. The one small file it
keeps for this, `ask-card.json` in the config directory (`--config-dir`, `IOHR_CONFIG_DIR`),
holds a fingerprint of the disclosure text, when it was last shown and a counter, never a
question or an answer; delete it and the next card is the first again. A pipe, `--json`,
`NO_COLOR` or a terminal that cannot draw the card print the one-line label instead, which
carries the disclosure itself.

### 4.6 The sync table

`iohr sync` sends the project's `atlas/` documents (PRDs, RFCs, ADRs and studies) to its
Decisions space. Nothing leaves the machine unless you run it, or turn the background trigger
on here. `iohr` never writes this table.

| Key | Values | Default | Read by |
|---|---|---|---|
| `background` | `true` lets a background process send the documents; `false` or absent means only `iohr sync` does | `false` | `iohr sync` |

Today the key is read and nothing else: `iohr` has no background process to hang the trigger
on, so with `background = true` `iohr sync` says so and still runs only when you run it. The
background loop is the next slice (RFC 0205).

Under a card the zsh hook draws one more line, "Run · Copy · Follow up · Explain · Open · Undo · Add folder",
with only what the answer has: Run and Copy when it suggested one command, Open when it named
an https link or a file in the folder, Undo when the run saved a permission rule that the project
file still holds; Add folder is always there: it asks for a folder (a leading `~/` is home), checks it like a yes
(it must exist, be listable, hold no secrets and not be too broad: `/`, your home folder and every folder above it are
refused with a message), keeps it under `standing` in `trusted.toml` and puts the question on the prompt again.
Only Add folder writes `standing`; those folders are read on every later ask in a folder Io may read, each checked
again and each written to `permissions.log`. Allow and Always on a card keep a yes under `folders` for the question
that names that folder only. Take either back by removing it from `trusted.toml`. The key in `menu_key` opens the menu (`iohr ask
--menu`, letters `r c f e o u d`, Esc leaves it; the hook passes the rules to `--undo`). Run executes the command at once, with no second Enter: `iohr`
prints it with a `run` marker (after a 0x1e character) and the hook hands it to the shell's accept-line, so it runs as a line
you typed (`iohr` itself never runs it). First the permission rules judge it: a command a deny rule matches is never run
(it says which rule), nothing runs while the rule file cannot be read, and a command that names a risk (`sudo`, `rm -rf`, a
download piped to a shell, a forced git change) or that iohr cannot read against the rules (a substitution, a redirect) and no
allow rule covers asks "Run it?" first (it starts on No). A plain command just runs. A command that still holds a
placeholder (`path/to/...`, `<...>`, `your-...`, `YOUR_...`, or a folder that does not exist for `cd`, `ls`, `cat`
and the like) gets Copy only, with no Run. Follow up puts a bare `?? ` on the line to finish; the other choices
(a step, Explain, Allow) are asked at once. Copy sends it to the clipboard
through OSC 52 (which no terminal confirms, so it says "sent"), `tmux load-buffer -w` inside
tmux, and `pbcopy` or `wl-copy` where they exist. Open uses the system opener and refuses an
executable, a file that runs when opened, and a path outside the folder. Undo removes the rule
and says `ls is no longer allowed in this project` under the card (it is drawn by then, so it is
not redrawn). The hook's record has four fields (answer, command, link, the saved rules) cut
by a 0x1e character. The suggested
command is the last single-line fence of the answer in a shell language; `iohr --json ask`
carries it as `command` (null when there is none). A pipe or `NO_COLOR` gets no row.

`iohr atlas init` and `iohr project init` also add a `[personalities]` table to the project's
`inorbit.toml` (`names`, the built-ins the project uses). `iohr` writes it once and never reads
anything else back from the pack files; the import is made from the catalogue in the binary.

### 4.7 The memory table

`iohr memory` keeps memories as files, so it works with no sign-in and no network. This table
chooses where it keeps them and whether it may use your InOrbit account. `iohr` never writes it.

| Key | Values | Default | Read by |
|---|---|---|---|
| `scope` | `project` (`<repo root>/.inorbit/memory/`, committed with the code), `user` (`~/.inorbit/memory/notes/`) or `account` (InOrbit's service; needs `sync = true`) | `project` | every `iohr memory` command; `--scope` overrides it per command |
| `sync` | `true` lets `iohr sync` also sync memories, `drift` ask the service, and the `account` scope work; `false` or absent keeps everything on this machine | `false` | `iohr memory`, `iohr sync` |

Outside a project the `project` default falls back to `user` with a note on stderr. With
`sync = false`, `iohr memory sync` and `iohr memory drift --remote` still run when you type them:
running the command is the explicit choice.

### 4.8 The panel table

The floating panel (`iohr`, `iohr panel`) has three settings.

| Key | Values | Default | Read by |
|---|---|---|---|
| `mouse` | `menu`: the panel takes mouse reports only while a view is open (a click on a row opens it, a click outside closes it, the wheel moves the selection) and the shell keeps normal drag-to-select the rest of the time; `always`: also at rest, where a click on the pill opens the menu and every other click goes through to the program; `off`: no mouse reports at all | `menu` | `iohr`, `iohr panel`; `IOHR_PANEL_MOUSE` overrides it |
| `chat` | `on`: the framed chat box (RFC 0212) at the bottom of the terminal, four rows reserved with a scroll region, where `?` and `??` take one Enter and the answer shows a progress row and a Stop button; `hidden`: the box starts folded to a corner chip; `off`: no box and no chip, the panel as it was | `on` | `iohr`, `iohr panel` around zsh (other shells have no box); `IOHR_PANEL_CHAT` overrides it |
| `esc_hold_ms` | how long, in milliseconds, a lone Esc waits for the key after it, so Option+h that reaches the panel in two reads (Esc, then `h`) is still Option+h and not the shell's ESC-h; like tmux's `escape-time`. A slow remote link may need more; an Esc on its own reaches the program that much later. At most 5000 | `40` | `iohr`, `iohr panel`; `IOHR_PANEL_ESC_HOLD_MS` overrides it |

The key that opens the menu is not a setting: the pill shows the one that works in your terminal
(`^G` in Terminal.app, iTerm2, VS Code, Ghostty, WezTerm and Hyper, whose default makes Option+i a
dead key; `⌥i` elsewhere), and both always work, unless `[ask] menu_key = "ctrl-g"` takes Ctrl-G
for the `?` menu.

The chat box has its own keys. `Ctrl-]` hides and shows it (also `^G` then `c` in the menu, a click on
`hide`, and a click on the corner chip while it is hidden). It is never stuck hidden: `Ctrl-]`, the
chip, the menu entry, `[panel] chat = "off"` or a new shell each bring the rows back. `Ctrl-]` is
zsh's find-character key, so the panel rebinds it only inside itself and only while the box is on.
While the box or its chip shows, the panel takes mouse reports for them (the box's buttons need
them), so drag-to-select needs Option (Terminal.app, iTerm2) or Shift; with `chat = "off"` the
`mouse` setting alone decides, as before.

### 4.9 The doctor table

`iohr doctor` checks this machine for the known problems and says how to fix each. It has one
setting.

| Key | Values | Default | Read by |
|---|---|---|---|
| `auto_fix` | `true`: the safe fixes run on their own whenever `iohr doctor` runs, and the `?` card tells you what it found and what it did; `false`: a fix is shown, never run | `false` | `iohr doctor`, `iohr ask` (`?`, `??`) |

A safe fix only restarts something that is already down (today: the MCP bridge's launchd job).
Every other fix (signing in again, freeing disk, repairing `config.toml`) is shown and never
run. `iohr doctor --fix` runs the safe fixes once without the setting. The file is read, never
written by `iohr`: you edit it.

## 5. Credentials

### 5.1 The chain

`load` looks for credentials in this order and uses the first source that has any. The
order mirrors the precedence of section 2.1: code, then the environment, then files, then
the developer's login.

| # | Source | Name | Present when | Credential |
|---|---|---|---|---|
| 1 | Code | `code` | `token_provider`, `token` or `key`/`key_id` set in code | As given |
| 2 | Environment | `env` | `INORBIT_[<P>_]TOKEN`, `_TOKEN_FILE` or `_KEY_ID` is set | Static token, token file, or client credentials with `_KEY_SECRET` or `_KEY_SECRET_FILE` |
| 3 | Workload identity | `workload` | `INORBIT_[<P>_]WEB_IDENTITY_TOKEN_FILE`, or `ACTIONS_ID_TOKEN_REQUEST_URL` with `INORBIT_[<P>_]FEDERATED_KEY_ID` | **Reserved.** The platform cannot exchange an outside identity token yet (section 5.5). The source is skipped with "not offered by the platform yet" |
| 4 | Config file | `file` | the profile's table sets `token_file` or `key_id` | Token file, or client credentials with `key_secret_file` |
| 4.5 | The stored session | `login` | the chosen profile has `kind = "person"` and the store holds an entry for it (needs the Rust `login` cargo feature) | The profile's session, refreshed by the SDK itself (section 5.6); no child process |
| 5 | The `iohr` login | `cli` | the chosen profile exists in the file with a `kind` (the command line made it) | A token from `iohr auth token` (section 5.4) |

When no source has credentials, `load` fails with a `ConfigError` that lists each source
and why it was skipped, and ends with what to do:

```
no credentials found for profile "default"; tried:
  env: INORBIT_TOKEN, INORBIT_TOKEN_FILE and INORBIT_KEY_ID are not set
  workload: not offered by the platform yet
  file: no config file at /home/ana/.config/iohr/config.toml
  login: skipped, no profile chosen
  cli: skipped, no profile chosen
Set INORBIT_KEY_ID, INORBIT_KEY_SECRET and INORBIT_SCOPES, or sign in with `iohr login`.
```

The reasons a `login` source is skipped: "no profile chosen", "profile X is not a person's
sign-in", "no stored session for profile X", "not in credential_sources", and, in a build
without the cargo feature, "needs the `login` cargo feature". It is never a panic.

Rules:

- **A source with two kinds of credential is an error, not a choice.** `INORBIT_TOKEN`
  and `INORBIT_KEY_ID` set together, or `INORBIT_KEY_SECRET` and
  `INORBIT_KEY_SECRET_FILE` together, is a `ConfigError`. A source with half a credential
  (`INORBIT_KEY_ID` without a secret, a key without `scopes`) is a `ConfigError` too; the
  chain does not move on to the next source, because a half-set source is a mistake to
  report, not an absence.
- **`credential_sources` narrows the chain.** `INORBIT_CREDENTIAL_SOURCES=env` in
  production means a developer's login on a shared host is never picked up; `cli` only
  on a laptop. The order is fixed; the setting filters it. An unknown name is a
  `ConfigError`. Code is always allowed. This is Azure's `AZURE_TOKEN_CREDENTIALS` and
  Microsoft's advice to pin the credential in production.
- **The decision is made at `load`.** Which source is used, and the credential's shape,
  is decided once. A file named by `token_file` or `key_secret_file` must exist and be
  readable at `load`; its contents are read again later (section 5.3).
- `scopes` applies to client credentials only. A token, a token file and the `cli`
  source carry their own scopes; a `scopes` setting next to them is listed in `ignored`.

### 5.2 Custom providers

The `TokenProvider` interface of `design.md` section 3 stays the extension point: one
"give me a valid token" call, and an optional "this token was refused" call. Any
provider can be placed in code (rank 1). The built-in sources are public types, so a
program can build its own chain:

| Type | Purpose |
|---|---|
| `ClientCredentials` | Key id, secret (or secret file), scopes, token URL |
| `StaticToken` | A token used as is |
| `TokenFile` | A token read from a file and re-read on change |
| `CliToken` | The `iohr auth token` source |
| `CachedToken` | Wraps any provider with the caching rules of section 5.3 |
| `ChainedCredential` | Tries providers in order; `DefaultCredential` is the chain of section 5.1 |

A provider that fetches a token from a vault or a secrets manager is a `TokenProvider`
wrapped in `CachedToken`. The SDK does not run commands from the config file (AWS's
`credential_process`); ADR 0015 explains why.

### 5.3 Caching, refresh and rotation

The rules every built-in provider follows; `CachedToken` gives them to custom ones:

- A token is cached in memory only (SR-12).
- **Refresh ahead**: a token is refreshed when less than 20 % of its lifetime is left,
  the lifetime being `expires_in` at the exchange. With the platform's 15-minute tokens
  that is three minutes early.
- **Single flight**: one refresh at a time per provider. Concurrent callers wait for the
  same result; a caller that gives up does not cancel the refresh for the others.
- **Soft expiry**: when a refresh fails and the cached token is still valid, the call
  uses it, a `warn` record is logged, and the next refresh is tried no sooner than 5 s
  later. When the token has expired and the refresh fails, the call fails with
  `AuthError`.
- **A 401 from the API** invalidates the cached token and the request is sent once more
  with a fresh one (`design.md` section 3). That extra attempt is not a retry and draws
  nothing from the retry budget.
- **Rotation without restart**:
  - `key_secret_file` is read before every token exchange, so a rotated Kubernetes Secret
    or Vault agent file is used at the next refresh.
  - `token_file` is read at first use, then again when its modification time or size
    changes (checked at most once every 60 s), and immediately after a 401. When the
    content is a JWT, its `exp` claim (read, not verified) is the token's expiry;
    otherwise the token has none.
  - A file that disappears or becomes unreadable keeps the cached token until it is
    refused, then fails with `AuthError` naming the file.
- **Static tokens** (`INORBIT_TOKEN`) are never refreshed. A 401 fails the call with an
  `AuthError` that says the token was refused and how to get a new one.

### 5.4 The `iohr` login

The `cli` source runs the command line rather than reading the keychain itself:

```
<cli_path> auth token --profile <name> --format json
→ {"access_token": "...", "expires_at": "2026-10-04T10:15:00Z", "profile": "work", "account": "acc_8d2e"}
```

- It runs without a shell, with standard input closed, a 10 s limit and the inherited
  environment. A non-zero exit is an `AuthError` carrying the first line of standard
  error (at most 200 characters); standard output is never logged.
- The token is cached by section 5.3's rules; the command runs again in the refresh
  window, which with 15-minute tokens is about four times an hour.
- `iohr auth token` (iohr 0.1.0-alpha.8 and later) refreshes the stored session with the
  command line's own rules (re-reading the store, rotation, SR-24) when less than 60 s of
  the access token is left, and prints the access token only, never the refresh token.
- Its output is one line of JSON on standard output, with exactly these fields:
  `access_token`; `expires_at`, RFC 3339 in UTC, or `null` for a token without an
  expiry (an API token may have none); `profile`, the profile's name; `account`, the
  account id the profile acts for. Standard error is empty on success.
- Exit codes are the command line's: `0` printed; `2` a usage error (a malformed profile
  name); `3` not signed in (no such profile, no credential stored, an expired API token,
  or a session the sign-in service ended: `iohr login` again); `1` anything else, such as
  the sign-in service being unreachable. On a non-zero exit standard output is empty and
  standard error carries one line saying what to do.
- `--profile` is always passed. Without it, `iohr` uses `IOHR_PROFILE`, then
  `IOHR_TOKEN` (and prints `"profile": null`), then its default profile; the SDK never
  relies on that.

Running the command line, as Azure's `AzureCliCredential` runs `az`, keeps the keychain,
refresh-token rotation and the session file format in one program instead of six. The
cost is a process start per refresh and a dependency on `iohr` being installed. ADR 0015
weighs the alternative.

### 5.5 What the platform accepts today

| Credential | Platform today | SDK |
|---|---|---|
| API key: client credentials (`ak_...` + secret, Basic auth, `audience=iohr-api`) | yes | `env`, `file`, code |
| API token (RFC 0016, a long-lived JWT) | yes | `env` (`TOKEN`, `TOKEN_FILE`), `file` (`token_file`), code |
| Person login (authorization code + PKCE or device code, client `iohr-cli`) | yes | `cli` |
| Workload identity: a Kubernetes service account token or a GitHub Actions OIDC token exchanged for an InOrbit token | **no**: Hydra has no token exchange (RFC 8693), and its RFC 7523 trust relationships hold static keys, not an issuer's rotating key set | `workload` reserved; platform follow-up 1 |
| mTLS-bound tokens (RFC 8705), DPoP | no | not designed |

Until workload identity exists, a Kubernetes workload uses a key whose secret is mounted
from a Kubernetes Secret (`INORBIT_KEY_SECRET_FILE`), and GitHub Actions uses an API
token or a key in a repository secret. [recipes.md](recipes.md) shows both.

### 5.6 Person sign-in (`login`)

**Status: built in the Rust crate (slices 3 and 4 of RFC 0231); other languages follow
the same text.** A person signs in with the SDK's own flows, and the `login` source reads
the stored session. The Rust crate offers it behind the opt-in cargo feature `login` (off
by default; a program that only uses keys compiles none of the store code). The
conformance cases for it stay `pending` for a language until its SDK has it.

**Where the build is (slice 3 of RFC 0231).** The Rust crate has the opt-in cargo feature
`login`: `inorbithr::login` holds the primitives `iohr` used to keep for itself, the
profile table (`Config`, `Profile`, `Kind`, `Storage`, `ProfileName`; one reader of the
file's `default` and command-line keys, which keeps `[sdk]`, unknown keys and comments),
PKCE, the token claims, the credential store (the OS keychain, an owner-only file, an
in-memory one) and the browser check, and now the sign-in flows themselves:

- `Provider` reads the issuer's OIDC discovery and refuses an answer whose issuer differs
  or whose endpoints are not on the issuer's origin. The default client is `iohr-cli`,
  scopes `openid offline_access iohr.api`; the client id is a setting.
- `Login::browser(&provider)` and `Login::device(&provider)` start a typestate
  `Authorization<Browser | Device>`; `.finish().await` gives `Granted`. The browser flow
  listens on loopback only, on an OS-picked port, for five minutes, answers only
  `GET /callback`, compares `state` in constant time, and its pages load nothing and send
  no referrer. The device flow follows RFC 8628 3.5 (5 s more on `slow_down`, a floor, a
  hard limit) and shows the user code and link, never the device code.
- `Session::save(granted, store, key)` keeps the session; `Session::access_token()` returns
  it, refreshing when under a minute is left, writing the rotated refresh token back, and
  on a refused refresh re-reading the store once and retrying (a second process may have
  rotated it).
- `Session::sign_out()` revokes when the provider offers it, then always deletes the
  entry. A failed revoke still deletes locally and returns `SignOut::Local { reason }`, so
  the caller can say the session may stay valid until it expires.
- `open_browser()` opens the system browser and honours `IOHR_NO_BROWSER`.
- Every answer from the sign-in service is read with the SDK's size cap (the reader the
  transport uses); a larger one is refused unread. Tokens stay `Secret`: none appears in a
  log, URL, `Debug` or error string (tested).

`iohr login`, `logout` and `auth token` call these. The command line has no second copy
of them: its `auth` module keeps only what is the command line's own (the `[runner]`,
`[ask]`, `[panel]` and other tables, and the `Credential` wrapper over the SDK's session).

**Slice 4: the chain.** `StoredSession` is a `TokenProvider` over `Session`: it does not
refresh, rotate or re-read the store itself, it asks `Session`, and it caches by the
`CachedToken` rules (a token with under a minute left is renewed; `invalidate` makes the
next call get a fresh one). The `login` source in the chain (section 5.1) uses it, so
`DefaultCredential` picks it up unchanged, and a signed-in profile works with no `iohr`
on the machine. In a build without the `login` feature the source is skipped with the
reason above. `LoadOptions::login_store` injects a store for tests. A newer, still fresh
access token that another process wrote is taken as is, not refreshed again. A failed refresh
with a still-valid token is logged as `token_refresh_failed`, like every other credential,
and names no token.

**The source.** `login` is a credential source named `login`, ranked between `file` (4)
and `cli` (5) in the chain of section 5.1, so `cli` stays last, for a machine where only
`iohr` can reach the store.

| Source | Name | Present when | Credential |
|---|---|---|---|
| 4.5 | The stored session | `login` | the chosen profile has `kind = "person"` and the store holds an entry for it | The profile's session, refreshed by the SDK itself (below); no child process |

- `credential_sources` accepts `login`. An SDK that does not know the name fails with the
  unknown-name `ConfigError` of section 5.1; name `login` only with an SDK that has it.
- A profile with `kind = "person"` and no store entry is not an error for this source:
  it is skipped, "no stored session for profile <name>", and the chain moves on to `cli`.
  A store that cannot be opened at all is skipped the same way, with the reason.
- `scopes` is listed in `ignored` for this source, as for `cli`: a person's session carries
  its own scopes.

**The profile table.** The SDK reads the table `iohr login` writes and nothing more, and
writes the same keys. The file is the one of section 4.1 and holds no secret:

```toml
default = "work"

[profiles.work]
kind = "person"
account = "acc_8d2e"
account_pinned = true               # only when the account was chosen
storage = "keyring"                 # or "file"
issuer = "https://auth.inorbit.hr"
client_id = "iohr-cli"
```

- `kind` is `person` or `token`; the `login` source applies to `person`. `account` is the
  account id the calls count against; `storage` says where the session is kept, `keyring`
  (the operating system's store) or `file` (owner-only files, chosen by
  `iohr login --insecure-storage`); `issuer` is the sign-in service the session refreshes
  with (default `https://auth.inorbit.hr`); `client_id` is the OAuth client the session
  belongs to.
- A writer changes only these keys, `default` and the `[ext]` table, and keeps every other
  key, table and comment, as `iohr` does (section 4.2).
- A secret in the table is a `ConfigError`, as in section 4.2.

**The client.** `client_id` defaults to `iohr-cli`: a public client (no secret), PKCE
required, loopback redirects on any port, refresh tokens that rotate. It can be set in
code (`client_id`), in the environment (`INORBIT_LOGIN_CLIENT_ID`) or in the profile
table, in the precedence of section 2.1 (code, then environment, then the profile).
A session belongs to the client that made it, and the profile's `client_id` names that
client: a session refreshes with the client id its profile records, so when the profile
records one it is used for the refresh and the environment value applies only to a
profile that records none (a sign-in made with code or the environment records its own
in the profile). The Rust SDK reads `INORBIT_LOGIN_CLIENT_ID` today; a setting that
disagrees with a stored session is never used to sign the person out.

**The store.** One entry per profile and account.

| Store | Where | Entry |
|---|---|---|
| `keyring` | the operating system's store (macOS Keychain, Windows Credential Manager, the Linux Secret Service), service `hr.inorbit.iohr` | user `<profile>@<account>` |
| `file` | `secrets/<profile>.<account>` in the config directory of section 4.1, mode 0600 in a directory of mode 0700 | the file's content |

- The account id is 1 to 128 ASCII letters, digits, `-` or `_`; a profile name is 1 to 64
  lower-case letters, digits, `-` or `_`, starting with a letter or digit.
- The value is one JSON object, `{"refresh_token", "access_token", "expires_at"}`, where
  `expires_at` is Unix seconds, so a new process can call without refreshing. It is a
  secret: never logged, never in an error, not `Serialize` in a language that has the
  idea, zeroed on drop where the language can.
- When the operating system's store is not available (a headless Linux host with no
  Secret Service), a profile whose `storage` is `file` still works; a profile whose
  `storage` is `keyring` is skipped with the reason. The SDK never falls back from
  `keyring` to `file` by itself: that is a choice a person makes at sign-in.

**Refresh and rotation.**

- The access token is used while more than 60 s of its life is left. With less, the SDK
  refreshes before the call: `POST` to the token endpoint with `grant_type=refresh_token`,
  the profile's `client_id` and the stored refresh token. Section 5.3's single flight
  applies: one refresh at a time per session.
- The refresh token rotates: each refresh returns a new one and the old one stops working.
  The new refresh token is written to the store **before** the new access token is used.
- Two processes (`iohr` and an app) share one entry. Before refreshing, the SDK re-reads
  the entry and takes a newer one another process wrote. When the service refuses the
  refresh (`invalid_grant`), it re-reads the entry once more and, if the refresh token
  there is not the one it sent, retries once with it. Only then is it an `AuthError`
  saying to sign in again. The SDK never signs the person out for a refresh it lost.
- **A rotated credential found in the store.** When the re-read entry holds a newer
  access token that is still fresh (more than 60 s left), the SDK takes it as it is and
  makes no refresh at all: another process already did it, and a second refresh would
  rotate the refresh token again for nothing. The case does not depend on the order
  reads happen in; it is a property of the entry's content (conformance case
  `a-refresh-refused-after-another-process-rotated`).
- A 401 from the API invalidates the cached access token (section 5.3).

**Signing in and out.**

- Browser sign-in: authorization code with PKCE `S256` only, on a listener bound to the
  loopback address, an OS-picked port, one `GET /callback`, five minutes, `state` compared
  in constant time (RFC 8252). The SDK never opens a browser unless the caller asks it
  to; the helper that does is off when `IOHR_NO_BROWSER` has any non-empty value, and the
  caller shows the URL instead.
- Device sign-in: RFC 8628. Show the user code and the verification link, never the
  device code; poll no faster than the service's interval, 5 s more after each
  `slow_down`, until the code expires.
- Sign-out revokes the refresh token at the revocation endpoint when the service has one,
  then deletes the entry; a revocation that fails still deletes locally and says so.
  Because the entry is shared, signing out of an app signs `iohr` out too.
- Discovery's issuer must equal the configured one and every endpoint must be on its
  origin; anything else is refused. Answers from the service are read with a size cap.

**Never printed.** No access token, refresh token, authorization code, device code or
store value appears in a log record, a URL, a `describe()`, a `Debug` or `toString`, or an
error, in any language.

## 6. Transport

### 6.1 Timeouts

| Timeout | Covers | Default |
|---|---|---|
| `connect_timeout` | DNS, TCP and the TLS handshake, per new connection | 10 s |
| `timeout` | one attempt: request sent, headers and the whole body read | 30 s |
| `total_timeout` | one call: every attempt, every backoff and every rate-limit wait | 120 s |
| `stream_idle_timeout` | a stream with no event, comment or ping | 45 s |
| a stream's opening | connect, then headers, by `timeout` | 30 s |
| the `cli` source | the `iohr` process | 10 s |

- A per-call timeout or cancellation replaces `timeout` and shortens `total_timeout` for
  that call; it never extends `total_timeout`.
- A retry whose delay would pass `total_timeout` is not made: the call ends with the
  last error.
- In M6 the attempt timeout covers the body in every language (Java's covered only the
  headers before M6).

### 6.2 Proxies

- **Which proxy.** `proxy` from code, then `INORBIT_PROXY`, then the file, then
  `https_proxy`, then `HTTPS_PROXY`. The lower-case standard variable wins over the
  upper-case one, as in curl and, since 2026-07, Go's `httpproxy`.
  `HTTP_PROXY` and `ALL_PROXY` are not read: every request is HTTPS except to loopback.
  `off` (in code, `INORBIT_PROXY` or the file) turns every proxy off, the standard
  variables included.
- **Scheme.** `http://` (CONNECT over plain TCP) and `https://` (CONNECT over TLS to the
  proxy) where the runtime supports it. SOCKS is out of scope; it is reachable through a
  caller-supplied HTTP client.
- **Proxy authentication.** User-info in the proxy URL is sent as Basic
  `Proxy-Authorization` on CONNECT. It is a secret (SR-10): redacted in `describe()`,
  never in a log, refused in the file.
- **Loopback.** `localhost`, `127.0.0.0/8` and `::1` never use a proxy that came from
  the standard variables. A proxy set explicitly (code, `INORBIT_PROXY`, the file)
  applies to loopback too, so it can be tested.
- **`no_proxy` grammar.** It is the same in every runtime, and is implemented by the SDK,
  not left to the language's library. The libraries disagree (the GitLab survey in ADR
  0015). Comma separated, whitespace trimmed, case-insensitive:
  - `*` alone: no proxy for any host;
  - `example.com` or `.example.com`: the host itself and every subdomain (a leading dot
    changes nothing, as in curl and Python);
  - `host:port`: only that port;
  - an IPv4 or IPv6 literal (`10.1.2.3`, `[::1]`, `::1`): that address;
  - CIDR (`10.0.0.0/8`, `fd00::/8`): hosts written as an IP literal in that range.
    Names are never resolved to check a range;
  - empty entries are skipped; an entry that fits none of these is a `ConfigError`.

  `INORBIT_NO_PROXY` wins over `no_proxy`, which wins over `NO_PROXY`. The vectors in
  `conformance/vectors/no-proxy/` are the contract.
- Streams and the `/v1/ws` socket use the same proxy as every other request. Today the
  Rust and C# sockets ignore it; that is fixed in M6.

### 6.3 Trust

- The system trust store is the default in every runtime (Rust: `rustls-platform-verifier`).
- `ca_bundle` **adds** the PEM certificates in the file to it. A TLS-inspecting proxy's
  root needs this, and keeping the public roots means the public API still verifies. This
  differs from `AWS_CA_BUNDLE`, which replaces the bundle.
- `system_trust = false` with a `ca_bundle` trusts only the bundle: a private gateway
  with its own CA. `system_trust = false` without a bundle is a `ConfigError`.
- `SSL_CERT_FILE` and `SSL_CERT_DIR` are not read by the SDK. Some runtimes read them
  themselves (OpenSSL, Go); recipes say which.
- Certificate verification cannot be turned off (SR-02).

### 6.4 Client certificates (mTLS)

- `client_cert` and `client_key` are PEM files; `client_key_password` decrypts an
  encrypted PKCS#8 key. Java and C# also accept PKCS#12 in code
  (`clientCertificate(KeyStore)`, `ClientCertificates`), and a signer hook where the TLS
  stack has one (SR-04), so the key can stay in an HSM or the OS store.
- Both files are read at `load`. A runtime that can rebuild its TLS configuration without
  dropping open connections (Rust, Go) re-reads them when their modification time
  changes, checked at most once a minute, so cert-manager rotation needs no restart.
  Others document that a new client is needed.
- The InOrbit edge does not ask for client certificates today. mTLS is for a customer's
  own egress gateway or a private endpoint.

### 6.5 Connections, HTTP/2 and compression

- Connections are kept alive and pooled per client. HTTP/2 is negotiated by ALPN where
  the runtime supports it. Pool sizes and idle timeouts are the runtime's defaults; a
  caller who needs others supplies an HTTP client.
- Answers may be compressed: the SDK sends `Accept-Encoding: gzip` where the runtime
  decodes it, and the 16 MiB cap applies to the **decoded** body, so a small compressed
  body cannot inflate past the cap. The cap is applied while the body is read: past it
  the SDK stops reading, closes the connection and raises `TooLargeError`, so an
  oversized answer, chunked or compressed, is never held whole. Request bodies are not
  compressed.
- Redirects are never followed. A `3xx` is returned as an `ApiError`, and the
  `Authorization` header is never sent to another origin. A caller-supplied client gets
  its redirect policy overridden where the language allows (Go copies the client today);
  where it does not, the SDK checks the answer and refuses a `3xx`.

### 6.6 A caller-supplied HTTP client

| Language | Type |
|---|---|
| Rust | `reqwest::Client` |
| TypeScript | `fetch` function, or an `undici` `dispatcher` passed to every `fetch` and to the socket |
| Python | `httpx.Client` / `httpx.AsyncClient` |
| Go | `*http.Client` (copied, redirects off; it sends each attempt after the pipeline), or an `http.RoundTripper` (`WithTransport`) |
| Java | `java.net.http.HttpClient` |
| C# | `HttpClient` or an `HttpMessageHandler` (`SocketsHttpHandler`) |

With a caller-supplied client the pipeline still runs in full; only the transport
changes. Proxy, trust, mTLS, pinning, `connect_timeout` and pool settings belong to the
caller's client then:

- set in **code** next to `http_client`, they are a `ConfigError` ("configure the proxy
  on your HTTP client, or leave `http_client` out");
- set in the environment or the file, they are ignored and listed in `ignored`.

The token exchange and the socket upgrade use the same client wherever the runtime
allows, so a proxy or private CA configured there applies everywhere.

## 7. The middleware pipeline

### 7.1 The model

A call goes through an ordered list of middlewares, each a function of the request and
the rest of the pipeline. A middleware can change the request, short-circuit with a
response or an error, or inspect what comes back. The list has two stages, as in Azure
Core:

- **per call**: runs once per call, outside the retry loop;
- **per retry**: runs on every attempt, inside the retry loop.

`retry` sits between them. After the last per-retry middleware comes the transport.

### 7.2 Built-ins

Outermost first:

| # | Name | Stage | Default | What it does |
|---|---|---|---|---|
| 1 | `request_id` | per call | on | Generates the call's id, `iohr-` and 16 lowercase hex digits, and sends it as `x-request-id` on every attempt of the call. Reads the server's `x-request-id` into `server_request_id` on the result or error (SR-17) |
| 2 | `user_agent` | per call | on | `inorbithr-sdk-<lang>/<version> <runtime>/<version> <os>/<arch>[ <suffix>]` (section 7.6) |
| 3 | `idempotency_key` | per call | on | Section 7.5 |
| 4 | `call_tracing` | per call | on when tracing is on | One span per call (section 7.10) |
| 5 | `deadline` | per call | on | Enforces `total_timeout` and the caller's deadline |
| | *per-call slot* | per call | | Where `add_per_call` inserts |
| 6 | `retry` | boundary | on | Section 7.4 |
| 7 | `auth` | per retry | on | `Authorization: Bearer <token>` from the credential; one fresh token after a 401 |
| 8 | `rate_limit` | per retry | `observe` | Section 7.8 |
| 9 | `attempt_tracing` | per retry | on when tracing is on | One HTTP client span per attempt; sends `traceparent` and `tracestate` |
| 10 | `logging` | per retry | on, silent until `log` is set | Section 7.9 |
| 11 | `hooks` | per retry | on | Calls today's `Hook` methods with the attempt (section 7.7) |
| | *per-retry slot* | per retry | | Where `add_per_retry` inserts |
| 12 | `timeout` | per retry | on | Enforces `timeout` on the attempt |
| | transport | | | The HTTP client |

Why this order: the request id and the idempotency key are fixed before the first
attempt, so every attempt carries the same ones. Tracing wraps the deadline, so a call
that times out still has a span. Auth is per retry because a token can expire between
attempts. Logging comes after auth and tracing, so a record carries the trace id and the
attempt's final headers (redacted). A user's per-retry middleware sees the finished
request, the `Authorization` header included, and its own time counts against the
attempt's timeout.

### 7.3 Changing the pipeline

One `Pipeline` value per client, edited by name at construction, the same operations in
every language:

| Operation | Effect |
|---|---|
| `add_per_call(m)` | Insert at the per-call slot (just before `retry`), after earlier additions |
| `add_per_retry(m)` | Insert at the per-retry slot (just before `timeout`), after earlier additions |
| `insert_before(name, m)`, `insert_after(name, m)` | Insert next to a named middleware, built-in or not |
| `replace(name, m)` | Swap a middleware, keeping its position; `m` takes the name |
| `remove(name)` | Drop a middleware |

- Names are unique. Inserting a name that exists, or naming one that does not, is a
  `ConfigError` at construction.
- `retry`, `auth` and `timeout` can be replaced but not removed: without them a client
  would retry nothing, send no credentials or wait forever, which the settings already
  say better (`max_retries = 0`). Removing them is a `ConfigError`.
- Settings switch built-ins off without touching the pipeline: `rate_limit = "off"`,
  `tracing = false`, `log = "off"`. A switched-off built-in stays in the list and does
  nothing, so positions relative to it stay valid.
- `client.config().describe()` lists the final pipeline by name.

### 7.4 Retry

`design.md` section 6 stays the rule. It is now configurable through the settings of
section 3.3, and gains:

- **Writes with an idempotency key are retried.** A `POST` or `PATCH` whose operation
  accepts `Idempotency-Key` (section 7.5) is retried on the same conditions as a `GET`.
  Any other `POST` or `PATCH` is still never retried automatically.
- **`Retry-After`** may be delay-seconds or an HTTP date (RFC 9110 section 10.2.3).
  Today only seconds are read. A `retry` detail in the error envelope is used when the
  header is absent. A value over `retry_after_max` ends the call with the error instead
  of waiting.
- **The retry budget.** A token bucket per client, after the AWS standard retry mode:
  capacity 500. A retry after a `429`, or a `503` with `Retry-After`, costs 5; any other
  retry (connection error, timeout, `503`, `504`) costs 10. When the bucket cannot pay,
  the call ends with its last error. A call that succeeds after retries returns the cost
  of its last retry; a call that succeeds on the first attempt adds 1, up to the
  capacity. The first attempt never waits on the bucket. Stream reconnects draw from the
  same bucket. Under a real outage this turns a storm of retries into fast failures,
  which is why there is no separate circuit breaker (section 7.11). In tests the capacity
  can be set in code (`retry_budget_capacity`).
- Every retry fires `on_retry` (section 7.7) and a `warn` log record with the attempt,
  the reason and the delay.

### 7.5 Idempotency keys

The platform takes `Idempotency-Key` on every public create or trigger `POST` and one
`PATCH` (RFC 0033). A repeat with the same key and the same body within 24 hours answers
what the first call did, with `Idempotency-Replayed: true`. The OpenAPI document lists
the header on exactly those operations.

- The generator marks an operation that declares the header, or says
  `x-iohr-idempotency-key: true` (`idempotency_key: true` in the shared model and in
  every target's context, `iohr-codegen` `context::Op`; the marks per fixture are in
  `cli/crates/iohr-codegen/tests/golden/<case>/expected/operations.json`). Each target
  passes it to the runtime's `Operation` the way it passes `idempotent` today, in the
  same pull request that gives the runtime the field. The runtime reads the mark from
  `Operation`.
- On such an operation the call uses the caller's `idempotency_key` (a per-call option and
  a generated parameter), or generates a random UUID v4. It is generated once per call
  and sent unchanged on every attempt. It is generated even with `max_retries = 0`, so a
  caller who repeats the call themselves can reuse it from the error.
- The key is exposed on the result and the error (`idempotency_key`), and
  `Idempotency-Replayed: true` as `idempotency_replayed`.
- A `409` (the same key still in flight) and a `422` (the same key with another body)
  are `ApiError`s and are not retried.
- On an operation without the mark, the middleware does nothing, and a caller-supplied
  key is a `ConfigError` at the call: the API would ignore it, and the caller would
  believe the call was safe to repeat.

### 7.6 User agent

`inorbithr-sdk-<lang>/<version> <runtime>/<version> <os>/<arch>`, then the suffix after a
space. Normalised in M6 so analytics on the platform side see one vocabulary:

- `<lang>`: `rust`, `typescript`, `python`, `go`, `java`, `csharp`;
- `<runtime>`: `rust`, `node`, `deno`, `bun`, `browser`, `python`, `go`, `java`, `dotnet`;
- `<os>`: `linux`, `macos`, `windows`, `freebsd`, `android`, `ios`, or `other`;
- `<arch>`: `x86_64`, `aarch64`, `x86`, `arm`, `riscv64`, or `other`.

The token exchange sends the same user agent. Today four runtimes send their HTTP
library's default there.

### 7.7 Hooks

Today's `Hook` (`on_request`, `on_response`, `on_error`, with an `Attempt`) stays as it is
and is run by the `hooks` middleware. M6 adds:

- `on_retry(attempt, reason, delay)`, called before each retry's wait;
- `attempt.idempotency_key` and `attempt.stage`.

In Go, adding a method to the `Hook` interface would break every implementation, so
`on_retry` is a separate optional interface (`RetryHook`) found by type assertion, as
`Invalidator` is today. Hooks observe; a hook that needs to change a request is a
middleware.

### 7.8 Rate limits

The edge sends `X-RateLimit-Limit`, `X-RateLimit-Remaining` and `X-RateLimit-Reset`
(seconds until the window resets), Envoy's draft-03 headers. The IETF draft's `RateLimit`
and `RateLimit-Policy` (draft 11, structured fields) are a platform follow-up. The
middleware reads both; when both are present, the IETF fields win.

- `observe` (default): every result, error and raw response carries a `rate_limit`
  snapshot (`limit`, `remaining`, `reset` as a duration, `policy` when sent), and the
  client keeps the latest one (`client.rate_limit()`). Nothing waits.
- `wait`: as `observe`, and before an attempt, when the latest snapshot says `remaining`
  is 0 and its reset has not passed, the attempt waits until the reset, plus up to 100 ms
  of jitter. A wait that would pass `total_timeout` ends the call with a `TimeoutError`
  that says it was waiting for the rate-limit window. Concurrent calls of one client
  share the snapshot.
- `off`: headers are not read.
- A `429` is retried by `retry` as today, whatever the mode.

### 7.9 Logging

Off by default (SR-13). `log` sets the level. Records go to the language's standard
facility:

| Language | Sink |
|---|---|
| Rust | `tracing` events, target `inorbithr` (behind the default feature `tracing`), or a `logger` callback |
| TypeScript | a `logger` option with `debug`, `info`, `warn` and `error` methods; `console` when only `log` is set |
| Python | `logging.getLogger("inorbithr")` |
| Go | `*slog.Logger` (`WithLogger`; `slog.Default()` when only `log` is set). `SlogHook` stays and is deprecated in favour of it |
| Java | `System.Logger` named `hr.inorbit.sdk`, which SLF4J and Log4j bridge to |
| C# | `ILoggerFactory` (`Microsoft.Extensions.Logging.Abstractions`), category `InOrbit.Sdk` |

What is logged, with these field names in every language:

| Level | Record (`event`) | Fields |
|---|---|---|
| `debug` | `request`, `response` | `operation`, `method`, `path`, `attempt`, `request_id`, `status`, `duration_ms`, `server_request_id`, `headers` (only with `log_headers`) |
| `info` | `call` (one per call) | `operation`, `status` or `error_kind` and `error_code`, `attempts`, `duration_ms`, `request_id`, `server_request_id` |
| `warn` | `retry`, `token_refresh_failed`, `rate_limit_wait` | `attempt`, `reason`, `delay_ms`, `request_id` |
| `error` | `call_failed` | `operation`, `error_kind`, `error_code`, `status`, `request_id` |

Every record also carries `profile` and, with tracing on, `trace_id` and `span_id`.

Redaction:

- **Never logged, whatever the settings:** bodies, query values (the path is logged
  without its query string), and the headers `authorization`, `proxy-authorization`,
  `cookie` and `set-cookie`. Secrets of section 3 never appear in any record.
- **Headers** are logged only with `log_headers = true`, and only from the allowlist.
  Every other header appears by name with the value `REDACTED`, so its presence is
  visible. The default allowlist:
  - request: `accept`, `content-type`, `content-length`, `user-agent`, `x-request-id`,
    `traceparent`, `idempotency-key`;
  - response: `content-type`, `content-length`, `date`, `retry-after`, `x-request-id`,
    `idempotency-replayed`, `x-ratelimit-limit`, `x-ratelimit-remaining`,
    `x-ratelimit-reset`, `ratelimit`, `ratelimit-policy`.

  `log_allow_headers` adds names; the never-logged headers cannot be added.
- **`redact`** (SR-14) sees every record, after the rules above, and returns it changed
  or drops it. It is the last step before the sink.
- The path is logged as sent. It holds only the opaque identifiers the API defines
  (SR-15).

### 7.10 Tracing and metrics

OpenTelemetry is optional and never a hard dependency of the core package
(`design.md` section 8):

| Language | Integration |
|---|---|
| Rust | feature `otel` (`opentelemetry` API crate) |
| TypeScript | `@opentelemetry/api` as an optional peer dependency, used when installed |
| Python | extra `inorbithr[otel]` (`opentelemetry-api`), used when importable |
| Go | module `github.com/inorbithr/sdk/go/otel`: `inorbitotel.Pipeline()` switches on both middlewares and the metrics |
| Java | `opentelemetry-api` as an optional Maven dependency, used when the application has it on its class path (`tracerProvider`, `meterProvider` in code) |
| C# | built in: `ActivitySource` and `Meter` named `InOrbit.Sdk` (no package; inert until a listener subscribes) |

The tracer and meter come from the global providers unless code passes
`tracer_provider` or `meter_provider`. `OTEL_SDK_DISABLED` is honoured by the
OpenTelemetry SDK itself. The SDK sends nothing anywhere itself: spans and metrics go to
the caller's pipeline (SR-16).

Spans, following the HTTP client semantic conventions (stable):

- `call_tracing`: one `INTERNAL` span per call, named for the operation
  (`radar.list_digests`), with `inorbit.operation`, `inorbit.request_id` and, on failure,
  `error.type`. Streams: the span covers opening to the end of the stream.
- `attempt_tracing`: one `CLIENT` span per attempt, a child of the call span. It is named
  `{method} {url.template}` (`GET /v1/radar/digests/{digest_id}`), or `{method}` when no
  template is known. Attributes: `http.request.method`, `server.address`, `server.port`,
  `url.full` (query values replaced by `REDACTED`), `url.template`,
  `http.response.status_code`, `error.type`, `http.request.resend_count` (from the
  second attempt on), `inorbit.server_request_id`, `inorbit.idempotency_replayed`.
- Propagation: W3C `traceparent` and `tracestate` from the attempt span. With tracing off
  or no integration installed, a `traceparent` the caller passes per call is sent
  unchanged (`design.md` section 4).

Metrics, when `metrics` is on:

| Name | Instrument | Unit | Attributes |
|---|---|---|---|
| `http.client.request.duration` | histogram, the semantic conventions' buckets | s | `http.request.method`, `server.address`, `server.port`, `http.response.status_code`, `error.type` |
| `inorbit.client.call.duration` | histogram | s | `inorbit.operation`, `error.type` |
| `inorbit.client.retries` | counter | `{retry}` | `inorbit.operation`, `inorbit.retry.reason` |
| `inorbit.client.token.exchanges` | counter | `{exchange}` | `inorbit.credential.source`, `error.type` |

No attribute holds an id, a path with identifiers, or anything from a body, so
cardinality stays bounded.

### 7.11 No circuit breaker

The SDK ships no circuit breaker. The retry budget (section 7.4) already turns sustained
failure into fast failure per client, the way AWS's retry quota and gRPC's retry
throttling do, and neither AWS nor Azure ships a breaker in its SDK core. Teams that run
a breaker already have one: Polly or `Microsoft.Extensions.Http.Resilience` (.NET),
resilience4j (Java), `failsafe-go`, cockatiel (TypeScript), `tower` (Rust). It belongs at
the per-call slot. [recipes.md](recipes.md) shows how.

### 7.12 Streams

| Middleware | Server-sent events | The `/v1/ws` socket |
|---|---|---|
| `request_id`, `user_agent` | yes, on the opening request | yes, on the upgrade |
| `idempotency_key` | not applicable (a `GET`) | not applicable |
| `call_tracing` | one span per stream | one span per stream |
| `deadline` | until the stream opens | until the upgrade answers |
| `retry` | opening only; an ended stream is not resumed (design.md section 7) | upgrade and reconnects, with the retry budget |
| `auth` | yes, and one fresh token after a 401 | yes, on every upgrade |
| `rate_limit` | yes, on the opening answer | yes, on the upgrade answer |
| `attempt_tracing` | the opening request | the upgrade |
| `logging` | opening, end and failure | upgrade, reconnects, socket-level errors |
| `hooks` | yes | where the runtime sees the upgrade (below) |
| user middleware | yes; it must not read the body | the upgrade only, where the runtime sees it |
| `timeout` | until the headers; then `stream_idle_timeout` | until the upgrade answers |

The socket upgrade goes through the pipeline in Rust and Go. TypeScript's
`WebSocket`, Python's `websockets`, Java's `java.net.http.WebSocket` and .NET's
`ClientWebSocket` cannot pass a request through a pipeline. There the built-ins set their
headers directly, user middleware does not see the upgrade, and `design.md` section 7 lists the exception. In every runtime the
upgrade sends `x-request-id` in the `iohr-` form; today TypeScript and C# send none.

### 7.13 The middleware contract

A middleware receives a `Request` and a `Next`, and returns a `Response` or an error of
the SDK's error family:

- `Request`: method, URL, headers (mutable), body as bytes (`None` when there is none;
  never a stream), and `info`.
- `info` (read only): `operation`, `idempotent` (whether `retry` may repeat it),
  `idempotency_key`, `request_id`, `attempt` (1-based; 0 in the per-call stage),
  `deadline`, `stream` (whether the answer is a stream), `profile`.
- `Response`: status, headers, and the body as bytes, or a body handle when `stream` is
  true, which a middleware must not read.
- A middleware may call `next` zero times (short-circuit), once, or more than once (a
  user retry). Each call of `next` from the per-call stage is a fresh attempt.
- A middleware must not log secrets or bodies. The built-ins hold to section 7.9; a
  user's middleware is the user's responsibility, and the docs say so.

## 8. Per-language shape

The concept is one; the idiom is each language's. Signatures are sketches for the
implementers; the doc comments in each runtime are the reference.

| Language | Middleware | Registering |
|---|---|---|
| Rust | `trait Middleware: Send + Sync + 'static { fn name(&self) -> &'static str; fn handle<'a>(&'a self, req: Request, next: Next<'a>) -> BoxFuture<'a, Result<Response, Error>>; }` with `next.run(req).await`. Own trait (no `tower` dependency); a `tower` adapter can follow behind a feature | `Client::builder().pipeline(\|p\| p.add_per_retry(Probe).remove("rate_limit")).load()?` |
| TypeScript | `interface Middleware { readonly name: string; handle(req: SdkRequest, next: (req: SdkRequest) => Promise<SdkResponse>): Promise<SdkResponse> }` | `Client.load({ pipeline: (p) => p.addPerRetry(probe).remove("rate_limit") })` |
| Python | `class Middleware(Protocol): name: str; def __call__(self, request: Request, call_next: Callable[[Request], Response]) -> Response`; `AsyncMiddleware` with `async def __call__` for `AsyncClient` | `Client.load(pipeline=lambda p: p.add_per_retry(Probe()).remove("rate_limit"))` |
| Go | `type Middleware struct { Name string; Wrap func(next http.RoundTripper) http.RoundTripper }`; `inorbit.CallInfoFrom(req.Context())` gives `info`. Existing `RoundTripper` wrappers (for example `otelhttp.NewTransport`) fit as is | `inorbit.Load(ctx, inorbit.WithPipeline(func(p *inorbit.Pipeline) { p.AddPerRetry(probe); p.Remove("rate_limit") }))` |
| Java | `interface Middleware { String name(); Response handle(Request request, Chain chain) throws InOrbitException; }` with `chain.proceed(request)` and `chain.info()` (OkHttp's interceptor shape) | `Client.builder().pipeline(p -> p.addPerRetry(probe).remove("rate_limit")).load()` |
| C# | `abstract class Middleware { public abstract string Name { get; } public abstract ValueTask<SdkResponse> SendAsync(SdkRequest request, MiddlewareNext next, CancellationToken cancellationToken); }`, plus `Middleware.FromHandler(name, DelegatingHandler)` so Polly and other `DelegatingHandler`s can sit at either slot | `Client.Load(new ClientOptions { Pipeline = p => p.AddPerRetry(new Probe()).Remove("rate_limit") })` |

Settings in code use each language's existing option style: builder methods (Rust,
Java), option object fields (TypeScript, C#), keyword arguments (Python), `With...`
functions (Go). Names are the catalogue's in the language's case: `total_timeout`,
`totalTimeout`, `WithTotalTimeout`, `TotalTimeout`.

Dependencies M6 adds, each with its reason (SR-20):

| Language | TOML | Logging | Tracing |
|---|---|---|---|
| Rust | `toml` | `tracing` (default feature) | `opentelemetry` (feature `otel`) |
| TypeScript | `smol-toml` (no dependencies of its own) | none | `@opentelemetry/api` (optional peer) |
| Python | `tomllib` (standard library, 3.11+) | `logging` (standard library) | `opentelemetry-api` (extra) |
| Go | `github.com/BurntSushi/toml` (no dependencies of its own) | `log/slog` (standard library) | submodule |
| Java | `jackson-dataformat-toml` (Jackson is already a dependency) | `System.Logger` (JDK) | optional dependency |
| C# | `Tomlyn` (no dependencies of its own) | `Microsoft.Extensions.Logging.Abstractions` | `System.Diagnostics` (in the runtime) |

## 9. Conformance

### 9.1 Cases against the replay server

New areas in `conformance/cases/`: `credentials`, `middleware`, `transport`, plus new
cases in `retries`. All are `pending` for the six languages until each passes them. The
schema additions (`conformance/case.schema.json`):

- `client`: `load: true` (build with `load`, not explicitly), `env` (the environment
  `load` sees, injected, never the process environment), `config_file` (TOML text the
  driver writes to a temporary file), `files` (name to content, written next to it;
  `{dir}` in any value is that directory), `profile`, `credential_sources`, `cli: true`
  (point `cli_path` at the replay binary's fake `iohr`), `pipeline` (probe middlewares to
  add or built-ins to remove), `log` and `log_headers` (capture records),
  `rate_limit`, `total_timeout_ms`, `retry_budget_capacity`, `tracing: true` (an
  in-memory exporter), `transport` (`https`, `mtls`, `proxy`: which replay listener and
  settings to use), `ca_bundle: false` (leave the replay CA out).
  In `env` and `config_file`, `{replay}` is the URL of the replay listener the case's
  `transport` selects (the `base_url` of the `/_case` answer) and `{dir}` the
  temporary directory.
- `action`: `options` (per-call `idempotency_key`, `traceparent`, `timeout_ms`) and
  `rewrite` (`after` N calls, files to rewrite: rotation).
- `request`: header values `"*"` (present, any value), `"$name"` (captured the first time,
  equal afterwards, as socket steps do), `"~<regex>"`; `headers_absent`; `via: proxy` or
  `direct`; `client_cert` (the subject the client presented).
- `expect`: `probes` (per probe: how many times it ran and a subset of the headers it saw
  each time), `logs` (`contains`: subsets of records; `excludes`: strings that appear in
  no record), `spans` (name, kind, attribute subsets, count), `rate_limit` (the snapshot
  on the result), `config` (a subset of `describe()`), `idempotency_key` (on the result).

Replay server features, needed before the first runtime can pass them (all built;
`conformance/README.md` describes them):

1. Header matchers `*`, `$name` and `~regex` (RE2, the whole value), and
   `headers_absent`. `$name` captures last for the session and are kept only from an
   exchange that matched as a whole.
2. A TLS listener with a CA generated at start (ECDSA P-256; `ca.pem` in a temporary
   directory) and a leaf for `127.0.0.1`, `::1` and `localhost`. HTTP/1.1 only.
3. An mTLS listener requiring a client certificate signed by that CA, with a client
   certificate (`CN=conformance-client`) and key (PKCS#8) written next to it, and
   `client_cert` matching the subject, or its common name alone.
4. A CONNECT proxy listener that tunnels to the replay's own listeners only and marks the
   requests it carried, so `via` can be matched. The `Proxy-Authorization` sent on
   `CONNECT` shows on those requests as the `proxy-authorization` header.
5. `POST /_case` answers these locations (`https_url`, `mtls_url`, `proxy_url`,
   `ca_file`, `client_cert_file`, `client_key_file`, and `http_url`) next to the case,
   with `base_url`: the listener the case's `transport` selects (`https` and `proxy`:
   `https_url`; `mtls`: `mtls_url`; otherwise `http_url`).
6. A fake `iohr`: the replay binary, run as `replay auth token --profile P --format json`,
   prints `{"access_token":"cli-<P>","expires_at":"<now + 15 min, RFC 3339 UTC>","profile":"<P>"}`
   (no `account`: the fake has none, and the SDK reads only the token and its expiry),
   and exits 1 with a one-line message on standard error for a profile named `missing`.
7. The self-test learns the new matchers, so it sends values that satisfy them instead of
   the literal patterns, and sends each request through the listener its case names.

### 9.2 Vectors

Resolution, `no_proxy` matching and header parsing are pure functions; they are tested
without a server, from `conformance/vectors/` (schema `conformance/vector.schema.json`):

| Directory | Each vector gives | The driver checks |
|---|---|---|
| `config/` | code options, environment, config file text, OS, typed profile | `describe()` subset, or the `ConfigError` problems |
| `config-path/` | OS and environment (`HOME`, `XDG_CONFIG_HOME`, `APPDATA`, `IOHR_CONFIG_DIR`, `INORBIT_CONFIG_FILE`) | the config file path chosen |
| `no-proxy/` | `no_proxy` value, URLs | proxied or not, per URL |
| `rate-limit/` | response headers | the snapshot |
| `durations/` | strings | the value or an error |

To run them, each runtime exposes resolution with injected inputs: `load` takes an
environment map, an OS name and a home directory as `load_options`
(`LoadOptions { env, os, home }`; `loadOptions`, `WithLoadOptions`, `LoadOptions`). That is public, because the same hook lets a user's
own tests resolve a configuration without touching the process environment. Each
language's driver runs every vector as a unit test next to its conformance driver.

## 10. Order of work (M6)

1. `cli/`: keep unknown keys and the `[sdk]` table when rewriting `config.toml`
   (`toml_edit`, which also keeps comments), add `iohr auth token` and
   `iohr sdk config`, and fix `IOHR_TOKEN` being ignored once a default profile exists.
   Done: `iohr auth token`, the shared file and the `IOHR_TOKEN` fix in iohr
   0.1.0-alpha.8, `iohr sdk config` in 0.1.0-alpha.9.
2. The replay server features of section 9.1; `tools/validate-cases.py` validates
   vectors. Done.
3. The generator marks operations that take `Idempotency-Key`. `a-write-is-not-retried`
   moves to an operation without the header (`events.update_endpoint`), and every driver
   learns that operation. Done; each target emits the mark with its runtime's field.
4. Rust: settings, `load`, `describe`, the credential chain, the pipeline, then
   transport (proxy, trust, mTLS), then logging and the `otel` feature.
5. TypeScript, Python, Go, Java, C#, in that order, each lifting `pending` as it passes.
6. READMEs show `load` first. `design.md` section 2 points here.
