use clap::{Args, Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

/// Leaf command paths (space-joined, e.g. `"memory add"`) exempt from the `[experimental]`
/// stability mark — the only CLI surface ADR-016 §4/G14 calls stable. Every other implemented
/// leaf command's `about` starts with `[experimental] `; a stub names its milestone instead
/// (`M2`, `M3`, `M4` or `M8`) and is exempt for that reason (see the
/// `leaf_commands_are_stable_or_marked_experimental` test below).
/// Read by the `leaf_commands_are_stable_or_marked_experimental` test below and by anything else
/// (docs, a future `plur1bus <cmd> --help` footer) that needs the stable subset; the binary
/// itself has no other reason to reference it, hence the allow.
#[allow(dead_code)]
pub const STABLE_COMMANDS: &[&str] = &["memory add", "memory recall", "config get", "config set"];

#[derive(Parser, Debug)]
#[command(
    name = "plur1bus",
    bin_name = "plur1bus",
    version,
    about = "PLUR1BUS harness — self-hosted multi-agent memory harness",
    propagate_version = true
)]
pub struct Cli {
    /// State root (default: ~/.plur1bus, %LOCALAPPDATA%\PLUR1BUS, or $PLUR1BUS_HOME)
    #[arg(long, global = true, value_name = "PATH")]
    pub home: Option<PathBuf>,
    /// Machine-readable output (stable shape, see docs/cli.md)
    #[arg(long, global = true)]
    pub json: bool,
    /// When to colour output: auto (a terminal, unless `NO_COLOR` is set and non-empty), always, never
    #[arg(long, global = true, value_enum, value_name = "WHEN", default_value_t)]
    pub color: crate::output::ColorChoice,
    #[command(subcommand)]
    pub cmd: Cmd,
}

/// The full command tree: the derived definition plus an example in the long help of every command that has none
/// (see `commands::help_examples`). Completions, manpages and `--help` all use this one definition.
pub fn command() -> clap::Command {
    use clap::CommandFactory;
    crate::commands::help_examples::decorate(Cli::command())
}

/// Parses the process arguments. Like `Cli::parse()`, but `--color` is read first so it also shapes `--help` and
/// parse errors, and `NO_COLOR`/`--color` are applied to the CLI's own diagnostics.
pub fn parse() -> Cli {
    use clap::FromArgMatches;
    let choice = crate::output::color_from_args(std::env::args_os().skip(1));
    crate::output::init_color(choice);
    let clap_choice = match choice {
        crate::output::ColorChoice::Auto => clap::ColorChoice::Auto,
        crate::output::ColorChoice::Always => clap::ColorChoice::Always,
        crate::output::ColorChoice::Never => clap::ColorChoice::Never,
    };
    let mut matches = command().color(clap_choice).get_matches();
    Cli::from_arg_matches_mut(&mut matches).unwrap_or_else(|e| e.exit())
}

#[derive(Subcommand, Debug)]
pub enum Cmd {
    /// Private bounded-pipe SSH/SFTP transport; no command or private-key argument is accepted.
    #[command(name = "__remote-fs-worker", hide = true)]
    RemoteFsWorker,
    /// [experimental] Install the harness: Node runtime, core, config, skills, OS service, start and first check
    ///
    /// Downloads the pinned Node runtime and the core payload and verifies their SHA-256 hashes, writes the config
    /// (asking only the basic-tier questions), copies the bundled skills, registers the OS service, starts the
    /// supervisor and runs `1staid check`. Safe to run again: a step whose result is already installed is skipped.
    Setup(SetupArgs),
    /// [experimental] Install the harness on a host using a container runtime
    Install(ContainerInstallArgs),
    /// Manage the host container stack
    Container {
        #[command(subcommand)]
        sub: ContainerCmd,
    },
    /// Check and repair the installation
    #[command(name = "1staid")]
    FirstAid {
        #[command(subcommand)]
        sub: FirstAidCmd,
    },
    /// Agents (personas): list, create, remove, status
    Agent {
        #[command(subcommand)]
        sub: AgentCmd,
    },
    /// Read-only break-glass windows and affected-person notices
    Breakglass {
        #[command(subcommand)]
        sub: BreakglassCmd,
    },
    /// Pairing payload tools (does not create a device store)
    Pairing {
        #[command(subcommand)]
        sub: PairingCmd,
    },
    /// Memory: add and recall through the core
    Memory {
        #[command(subcommand)]
        sub: MemoryCmd,
    },
    /// Chat sessions: list, show, archive
    Session {
        #[command(subcommand)]
        sub: SessionCmd,
    },
    /// [experimental] Chat with an agent (one message, or a line-by-line conversation on stdin)
    Chat(ChatArgs),
    /// [experimental] Code in a bound Git worktree with streamed tools, diffs and inline approvals
    Code(crate::commands::code::CodeArgs),
    /// Agent Client Protocol (ACP): serve a harness agent to an editor over stdio
    Acp {
        #[command(subcommand)]
        sub: AcpCmd,
    },
    /// [experimental] User recurring tasks: list or create a scheduled turn
    Jobs {
        #[command(subcommand)]
        sub: JobsCmd,
    },
    /// Dreaming: phase schedules, status, run, log
    Dreams {
        #[command(subcommand)]
        sub: DreamsCmd,
    },
    /// Configuration: get, set, schema
    Config {
        #[command(subcommand)]
        sub: ConfigCmd,
    },
    /// Modules: list, graph, install, uninstall, start, stop, restart
    Module {
        #[command(subcommand)]
        sub: ModuleCmd,
    },
    /// [experimental] Admin ops through the core: Obsidian vault setup, store migration, embedding probe and serve
    Admin {
        #[command(subcommand)]
        sub: AdminCmd,
    },
    /// [experimental] Backup and restore: create, verify, restore
    Backup {
        #[command(subcommand)]
        sub: BackupCmd,
    },
    /// Supervisor control: start, stop, restart, status
    Daemon {
        #[command(subcommand)]
        sub: DaemonCmd,
    },
    /// OS service registration of the supervisor (user context, no admin rights)
    Service {
        #[command(subcommand)]
        sub: ServiceCmd,
    },
    /// Core process (internal)
    Core {
        #[command(subcommand)]
        sub: CoreCmd,
    },
    /// [experimental] Apply a signed release with snapshot, health gate and automatic rollback; `--check` shows the plan, `--rollback` undoes the last update
    ///
    /// Needs a verified release feed. Stops the daemon, snapshots the binary, `config.json`, the install manifest and the core payload (never the memory store), swaps, starts, and gates on `--version`, a ready core and `1staid check`; any failure restores the snapshot. A crashed update is settled by the next `update` or `daemon start`. A release that changes the Node runtime or the module set is refused: run `plur1bus setup`.
    Update(UpdateArgs),
    /// [experimental] Humans and their linked channel identities: list, add, pair, link, unlink
    ///
    /// One human across channels only by proof (D24, ADR-007): a one-time pairing code the owner confirms, or a link the
    /// owner makes by hand. Nothing is ever linked by a matching name.
    User {
        #[command(subcommand)]
        sub: UserCmd,
    },
    /// [experimental] Models and provider profiles: list, scan and override
    Model {
        #[command(subcommand)]
        sub: ModelCmd,
    },
    /// [experimental] Voice: language profiles, realtime features, agent overrides and licensed models
    Voice {
        #[command(subcommand)]
        sub: VoiceCmd,
    },
    /// [experimental] Budgets: usage per agent and model, soft and hard limits (L8)
    Budget {
        #[command(subcommand)]
        sub: BudgetCmd,
    },
    /// [experimental] Count tokens and list tokenizer availability in the running Rust engine
    Tokens {
        #[command(subcommand)]
        sub: TokensCmd,
    },
    /// [experimental] Audit trail: verify the hash-chained audit file (B5) and start a new era after a refused anchor
    Audit {
        #[command(subcommand)]
        sub: AuditCmd,
    },
    /// [experimental] Diagnostic logs: query and tail through the core
    Logs {
        #[command(subcommand)]
        sub: crate::commands::logs::LogsCmd,
    },
    /// [experimental] Secret store: status, set, get, rm, ls (OS keyring first, encrypted-file fallback)
    ///
    /// Values are read from stdin, never from arguments, and are printed only by `get --reveal`.
    Secret {
        #[command(subcommand)]
        sub: SecretCmd,
    },
    /// [experimental] Paired devices: list, revoke and rename (F44)
    Device {
        #[command(subcommand)]
        sub: DeviceCmd,
    },
    /// [experimental] Standing permissions: list, add and revoke grants (D109)
    ///
    /// A grant lets an agent use a capability without asking each time. Only a person creates one.
    Grant {
        #[command(subcommand)]
        sub: GrantCmd,
    },
    /// [experimental] Approval requests: the pending queue, approve, deny and verify the chain (D109)
    Approval {
        #[command(subcommand)]
        sub: ApprovalCmd,
    },
    /// [experimental] Provider sign-in: OAuth (ChatGPT) or an API key from stdin; `login status|list|logout`
    ///
    /// `login openai` signs in with ChatGPT in a browser (loopback PKCE); on a machine without one it prints the
    /// `ssh -L` command for the callback port, and `--paste` accepts the address the browser was sent to. Any other
    /// provider (or `login openai --api-key`) stores an API key read from stdin, never from an argument, as a secret and
    /// prints only its name. No token or key is ever printed.
    #[command(after_long_help = "\
Examples:
  plur1bus login openai
  plur1bus login openai --no-browser --paste
  printf %s \"$ANTHROPIC_API_KEY\" | plur1bus login anthropic
  plur1bus login status
  plur1bus login logout 3fa9c2d1")]
    Login(crate::commands::login::LoginArgs),
    /// [experimental] Channels (switchboard): list, show, enable, disable, set, test, status, link-help
    ///
    /// Generic over the channel registry and the `channels.*` config. A key ending in `Secret` takes the name of a
    /// secret, never its value (`plur1bus secret set <name>` reads the value from stdin). Writes need a running core
    /// under a supervisor; the channel's module restarts per the key's restart class.
    Channel {
        #[command(subcommand)]
        sub: crate::commands::channel::ChannelCmd,
    },
    /// [experimental] Your inbox: notices, approvals and problems addressed to you
    Inbox {
        #[command(subcommand)]
        sub: crate::commands::inbox::InboxCmd,
    },
    /// [experimental] Projects, members and agents (M5)
    Project {
        #[command(subcommand)]
        sub: crate::commands::project::ProjectCmd,
    },
    /// [experimental] Collaboration traces
    Trace {
        #[command(subcommand)]
        sub: crate::commands::project::TraceCmd,
    },
    /// [experimental] Image jobs and private outputs (MG-3)
    Media {
        #[command(subcommand)]
        sub: crate::commands::media::MediaCmd,
    },
    /// [experimental] My channel identities and pairing (Identity v2)
    Identity {
        #[command(subcommand)]
        sub: crate::commands::identity::IdentityCmd,
    },
    /// [experimental] Import from OpenClaw/Hermes: read-only --detect and the --skills import now; the full import is M7
    ///
    /// `import verify` checks the memory stores without changing them: rows by status, embedding identity, columns, deletion records and the companion data an import leaves behind. `--report` and `--against` compare the counts; a difference or an unusable store ends with exit code 1.
    ///
    /// `import deletions` comes after an import that took over a store, with the core stopped: what was forgotten there stays forgotten here, and what was judged private stays private. It shows what it would do; `--apply` does it. The old store is only read.
    Import(ImportArgs),
    /// [experimental] Remove the installation (service, daemon, binary, runtime); the data stays unless --purge
    ///
    /// Shows the plan first and asks (`--yes` skips the question); `--dry-run` shows the same plan and changes nothing. Stops the daemon, removes the service unit, the `plur1bus` binary, `runtime/`, `update/`, the install manifest and `run/`. Config, agents, stores, skills, modules and logs are kept. `--purge` removes the whole home and writes a backup next to it first (`--no-backup` skips that, `--backup-out` chooses where it goes). On Windows the running program is removed by a script right after this process exits.
    Uninstall(crate::commands::uninstall::UninstallArgs),
    /// Skills from packages, folders or archives: list, show, install, uninstall, restore, enable, disable
    Skill {
        #[command(subcommand)]
        sub: SkillCmd,
    },
    /// Plugins (modules and channels) from packages: list, show, install, uninstall, restore, enable, disable
    Plugin {
        #[command(subcommand)]
        sub: PluginCmd,
    },
    /// MCP bundle compatibility commands
    Mcp {
        #[command(subcommand)]
        sub: McpCmd,
    },
    /// Extension packages (`.p1x`): inspect, pack, verify
    Ext {
        #[command(subcommand)]
        cmd: ExtCmd,
    },
    /// Print the CLI reference as Markdown (used by scripts/gen-docs.mjs)
    #[command(hide = true, name = "__markdown")]
    Markdown,
    /// [experimental] Print a shell completion script to stdout
    ///
    /// Supported shells: bash, zsh, fish, powershell, elvish. Install it where your shell loads completions from (see
    /// the examples).
    #[command(after_long_help = "\
Examples:
  plur1bus completions bash > ~/.local/share/bash-completion/completions/plur1bus
  plur1bus completions zsh > \"${fpath[1]}/_plur1bus\"
  plur1bus completions fish > ~/.config/fish/completions/plur1bus.fish
  plur1bus completions powershell | Out-String | Invoke-Expression")]
    Completions {
        /// Shell to generate the script for
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
    /// Write one manpage per command (root and every subcommand) into a directory (used by the release pipeline)
    #[command(hide = true, name = "__manpages")]
    Manpages {
        /// Target directory (created when missing)
        #[arg(value_name = "DIR")]
        dir: PathBuf,
    },
    /// Run the supervisor in the foreground (internal: started by the OS service or `daemon start`)
    #[command(hide = true)]
    Supervise {
        /// Test seam: never spawn or adopt a core (needs PLUR1BUS_ALLOW_TEST_INTERNALS=1)
        #[arg(long, hide = true)]
        no_core: bool,
    },
}

/// `plur1bus import` (docs/import.md §8, §9). Without --detect, --skills or --rollback it answers the M7 stub.
#[derive(Args, Debug)]
#[command(
    after_help = "Examples:\n  plur1bus import ssh --key generate\n  plur1bus import ssh --ssh reader@host:22 --source /srv/source --allow-egress --probe-host-key\n  plur1bus import ssh --connection ID --trust-host-key SHA256:... --probe-id TOKEN\n  plur1bus import hermes --ssh reader@host:22 --source /srv/source --detect"
)]
pub struct ImportArgs {
    /// Source system to read (never modified)
    #[arg(value_enum)]
    pub source_type: ImportSource,
    /// Read-only report: version, agents, PLUR1BUS stores and embedding identity, reranker, skills, secret presence
    #[arg(long, conflicts_with_all = ["skills", "rollback"])]
    pub detect: bool,
    /// Import the source's skills into <home>/skills (dry-run unless --apply; imported skills land disabled)
    #[arg(long, conflicts_with = "rollback")]
    pub skills: bool,
    /// Undo one --skills --apply run from its report.json (dry-run unless --apply)
    #[arg(long, value_name = "REPORT")]
    pub rollback: Option<PathBuf>,
    /// Source root (default: $OPENCLAW_STATE_DIR / $OPENCLAW_PROFILE / ~/.openclaw, or $HERMES_HOME / ~/.hermes, %LOCALAPPDATA%\hermes on Windows); a \\wsl$\<distro>\... or \\wsl.localhost\<distro>\... path reads a WSL-hosted source
    #[arg(long, value_name = "PATH")]
    pub source: Option<PathBuf>,
    /// Map paths in the source's config that start with SOURCE to LOCAL (repeatable), for paths the importer cannot map itself
    #[arg(long = "map", value_name = "SOURCE=LOCAL", conflicts_with = "rollback", value_parser = clap::value_parser!(std::ffi::OsString))]
    pub map: Vec<std::ffi::OsString>,
    /// Hermes only: import one named profile instead of the root and every profile
    #[arg(long, value_name = "NAME")]
    pub profile: Option<String>,
    /// Write (with --skills, --rollback, or full import); without it nothing is written
    #[arg(long)]
    pub apply: bool,
    /// With --skills: enable the imported skills (default: they land disabled)
    #[arg(long)]
    pub enable: bool,
    /// What to do when an id or file already exists in the harness (skip, rename, replace)
    #[arg(
        long = "on-conflict",
        alias = "conflict",
        value_enum,
        value_name = "MODE"
    )]
    pub on_conflict: Option<OnConflict>,
    /// Refused before M2 secret store is available
    #[arg(long = "migrate-secrets")]
    pub migrate_secrets: bool,
    /// With --skills: refuse skill folders larger than this (default 8 MiB)
    #[arg(long, value_name = "BYTES")]
    pub max_skill_bytes: Option<u64>,
    /// Resume an interrupted import run by run ID
    #[arg(long, value_name = "RUN_ID")]
    pub resume: Option<String>,
    /// Force rollback: delete user-modified files created by the import instead of keeping them
    #[arg(long)]
    pub force: bool,
    /// Take over an existing PLUR1BUS store at path using stores.adopt (default: off)
    #[arg(long = "adopt-store", value_name = "PATH")]
    pub adopt_store: Option<PathBuf>,
    /// Target agent ID (required for backfill)
    #[arg(long, value_name = "AGENT")]
    pub agent: Option<String>,
    /// Store adoption strategy when identity mismatches: 'reembed' or 'import'
    #[arg(long = "adopt-strategy", value_name = "STRATEGY")]
    pub adopt_strategy: Option<String>,
    /// Allow multiple Hermes profiles to merge into the same target agent
    #[arg(long = "merge-profiles")]
    pub merge_profiles: bool,
    /// Read an SSH source through Core's read-only SFTP worker (requires an absolute --source or configured --connection)
    #[arg(long, value_name = "USER@HOST[:PORT]")]
    pub ssh: Option<String>,
    /// Use this configured SSH connection instead of its stable endpoint identifier
    #[arg(long, value_name = "ID")]
    pub connection: Option<String>,
    /// SSH identity operation; Owner-only, private key remains in Secret Store
    #[arg(long, value_enum, value_name = "ACTION")]
    pub key: Option<ImportSshKey>,
    /// Explicitly permit private-address SSH endpoints for this connection
    #[arg(long)]
    pub allow_private: bool,
    /// Owner consent: allow exactly this SSH host and TCP port in the central egress policy (SSH setup with --ssh and --source only)
    #[arg(long)]
    pub allow_egress: bool,
    /// Probe the SSH host key without authenticating; never trusts it automatically
    #[arg(long)]
    pub probe_host_key: bool,
    /// Trust the exact fingerprint from an earlier --probe-host-key result
    #[arg(long, value_name = "SHA256")]
    pub trust_host_key: Option<String>,
    /// Expiring probe identifier returned by --probe-host-key
    #[arg(long, value_name = "TOKEN", allow_hyphen_values = true)]
    pub probe_id: Option<String>,
    /// Delete the configured --connection and invalidate its active source handles
    #[arg(long)]
    pub remove_connection: bool,
    /// Read an SSH import's maintenance status, including while Core is offline
    #[arg(long, value_name = "RUN_ID")]
    pub run_status: Option<String>,
    /// Abort an SSH maintenance run through the supervisor
    #[arg(long, value_name = "RUN_ID")]
    pub abort_run: Option<String>,
    /// List supervised import runs
    #[arg(long)]
    pub runs: bool,
    /// Preflight a supervised rollback; --apply dispatches it after a fresh ticket
    #[arg(long, value_name = "RUN_ID")]
    pub rollback_run: Option<String>,
    /// `verify`, `deletions`: the store tree to check or to complete (default: <home>/state/lancedb)
    #[arg(long, value_name = "DIR")]
    pub store: Option<PathBuf>,
    /// `verify`: report.json of an applied import run, to compare the row counts with
    #[arg(long, value_name = "FILE")]
    pub report: Option<PathBuf>,
    /// The store the import read from (the plugin's baseDbPath). `verify` compares the active rows; `deletions` reads from it (default: the one of the last import)
    #[arg(long, value_name = "DIR")]
    pub against: Option<PathBuf>,
    /// `verify`: an agent workspace whose episode and learning files to list (repeatable)
    #[arg(long = "workspace", value_name = "DIR")]
    pub workspaces: Vec<PathBuf>,
    /// `deletions`: go on although lines of the old store cannot be read; they are left out and counted
    #[arg(long)]
    pub skip_unreadable: bool,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportSource {
    Openclaw,
    Hermes,
    Backfill,
    /// SSH identity, connection, host-key trust and supervised-run operations
    Ssh,
    /// Read-only check of the memory stores, with a count comparison after an import
    Verify,
    /// Take over what the old store knows of forgotten and of private cards, after an import of its tables
    Deletions,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportSshKey {
    Status,
    Generate,
    Rotate,
    Delete,
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnConflict {
    /// Keep the harness's skill (default)
    Skip,
    /// Import as <id>-<source>
    Rename,
    /// Replace it; the old folder is kept under <home>/imports/<run>/replaced
    Replace,
}

/// `plur1bus setup` (spec §6.5, HB11).
#[derive(Args, Debug)]
pub struct SetupArgs {
    /// Show the setup/profile-upgrade plan without changing files or services
    #[arg(long)]
    pub dry_run: bool,
    /// Restore a preserved interrupted profile-upgrade snapshot (daemon is stopped first)
    #[arg(long)]
    pub recover_profile: bool,
    /// Install in container mode on this host
    #[arg(long)]
    pub container: bool,
    #[command(flatten)]
    pub container_options: ContainerOptions,
    /// Never prompt: answers come from the flags and the defaults (agent `main`, use class `general`)
    #[arg(long)]
    pub non_interactive: bool,
    /// Accept a non-commercial model licence (only needed when you opt into a CC BY-NC model such as Jina; the defaults are permissive)
    #[arg(long)]
    pub accept_nc_licence: bool,
    /// Do not register the OS service (the supervisor is still started for this session)
    #[arg(long)]
    pub no_service: bool,
    /// Install the core from this directory or .tar.gz instead of the release payload
    #[arg(long, value_name = "DIR|TAR.GZ")]
    pub core_from: Option<PathBuf>,
    /// Release channel recorded in the install manifest
    #[arg(long, value_name = "CHANNEL", value_parser = ["stable", "beta"], default_value = "stable")]
    pub channel: String,
    /// Embedding use class (default: general for a new home; an existing home keeps its recorded class)
    #[arg(long, value_name = "CLASS", value_parser = ["general", "research", "commercial"])]
    pub use_class: Option<String>,
    /// The first agent's id (default: main)
    #[arg(long, value_name = "ID")]
    pub agent: Option<String>,
    /// Install profile: host (supervisor and core only, for Hermes host mode) or full (default for a new home; an existing home keeps its profile)
    #[arg(long, value_name = "PROFILE", value_parser = ["host", "full"])]
    pub profile: Option<String>,
    /// Do not set up media search (image, video, audio); it can be enabled later with `plur1bus config set memory.mediaEmbedding.enabled true`
    #[arg(long)]
    pub skip_media_search: bool,
    /// Provider of the text memory, recorded only (default: local-transformers = EmbeddingGemma 2); the text index changes through `memory reembed`
    #[arg(long, value_name = "ID")]
    pub text_provider: Option<String>,
    /// Provider of the media index: local-transformers (EmbeddingGemma 2, Apache-2.0, default), a cloud provider id, or off
    #[arg(long, value_name = "ID")]
    pub media_provider: Option<String>,
    /// Model of the media index (required for a cloud provider; default google/embeddinggemma-2)
    #[arg(long, value_name = "MODEL")]
    pub media_model: Option<String>,
    /// Vector dimensions of the media index (default 768; EmbeddingGemma 2: 768, 512, 256 or 128)
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub media_dimensions: Option<u32>,
    /// Media kinds to index, comma separated (default: image,video,audio)
    #[arg(long, value_name = "KINDS", value_delimiter = ',', value_parser = ["image", "video", "audio"])]
    pub media_modalities: Option<Vec<String>>,
    /// Automatic captions: local, cloud (the media provider), off, or a provider id (a cloud media provider has no default)
    #[arg(long, value_name = "WHERE")]
    pub caption_provider: Option<String>,
}

/// `plur1bus update` (spec §6.5, D78, HB10): apply a signed release (snapshot, swap, health gate, automatic
/// rollback), roll back to the last snapshot, or check what a release would change.
#[derive(Args, Debug)]
#[command(args_conflicts_with_subcommands = true)]
pub struct UpdateArgs {
    #[command(subcommand)]
    pub sub: Option<UpdateCmd>,
    /// Compare the installation with the release manifest and print the plan; changes nothing
    #[arg(long, conflicts_with = "rollback")]
    pub check: bool,
    /// Go back to the snapshot of the last applied update (binary, config, install manifest, core)
    #[arg(long)]
    pub rollback: bool,
    /// Apply without asking (required outside a terminal)
    #[arg(long)]
    pub yes: bool,
    /// Release manifest to compare with, a path or an https URL (default: the channel's signed release feed)
    #[arg(long, value_name = "PATH|URL")]
    pub manifest: Option<String>,
    /// Release channel (default: the installed one)
    #[arg(long, value_name = "CHANNEL", value_parser = ["stable", "beta"])]
    pub channel: Option<String>,
    /// Apply an offline bundle (.tar.zst or .zip with manifest.json, manifest.json.minisig and the artefacts) instead of the online feed
    ///
    /// Verified like the online feed: the manifest signature, then every artefact's SHA-256 and size. Same snapshot, swap, health gate and rollback.
    #[arg(long, value_name = "BUNDLE", conflicts_with_all = ["manifest", "check", "rollback"])]
    pub from: Option<PathBuf>,
    /// Print the update plan (versions, notes, breaking changes, restarts, migrations, add-ons, download size) and change nothing
    #[arg(long, conflicts_with_all = ["check", "rollback"])]
    pub plan: bool,
    /// Language of the plan: en or de (default: from LC_ALL, LC_MESSAGES, LANG; German if it starts with "de")
    #[arg(long, value_name = "LANG", value_parser = ["en", "de"])]
    pub lang: Option<String>,
    /// Accept a release older than the installed one, or older than the newest this install already accepted
    #[arg(long)]
    pub allow_downgrade: bool,
    /// Update even though a required add-on is incompatible with the new version (it is disabled)
    #[arg(long)]
    pub force: bool,
    /// Mark an installed add-on as required for updates; remembered (repeatable)
    #[arg(long = "require-addon", value_name = "NAME")]
    pub require_addon: Vec<String>,
    /// Forget that an add-on is required (repeatable)
    #[arg(long = "unrequire-addon", value_name = "NAME")]
    pub unrequire_addon: Vec<String>,
    /// PEM file of CA certificates for https downloads (a corporate CA); replaces the OS store. Env: PLUR1BUS_CA_BUNDLE
    #[arg(long, value_name = "PEM")]
    pub ca_bundle: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
pub enum UpdateCmd {
    /// [experimental] Where the last update stands: phase, outcome, whether a rollback is possible; changes nothing
    Status,
}

/// `plur1bus 1staid repair` (spec §6.6, HB16).
#[derive(Args, Debug)]
pub struct RepairArgs {
    /// Confirm every step of the plan without asking (required outside a terminal)
    #[arg(long)]
    pub yes: bool,
    /// Print the plan and change nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Plan only this step (repeatable)
    #[arg(long = "only", value_name = "STEP_ID")]
    pub only: Vec<String>,
}

/// `plur1bus 1staid bundle` (M8, logging and diagnostics spec §2.9).
#[derive(Args, Debug)]
pub struct BundleArgs {
    /// Where to write the zip: a new file, or an existing directory (default: `<home>/bundles/`)
    #[arg(long, value_name = "PATH")]
    pub out: Option<std::path::PathBuf>,
    /// Keep the last N lines of each log
    #[arg(long, value_name = "N", default_value_t = crate::firstaid_bundle::DEFAULT_LINES)]
    pub lines: usize,
}

#[derive(Subcommand, Debug)]
pub enum FirstAidCmd {
    /// [experimental] Read-only diagnostics over the installation (spec §6.6)
    Check,
    /// [experimental] Repair what `1staid check` finds: prints the plan, then applies the confirmed steps
    Repair(RepairArgs),
    /// [experimental] Write a redacted diagnostic zip (versions, check results, service status, config and the last
    /// log lines; never the audit log, payload capture, stores or secrets) and print its path
    Bundle(BundleArgs),
}
#[derive(Subcommand, Debug)]
pub enum AgentCmd {
    /// [experimental] List registered agents
    List,
    /// [experimental] Register a new agent
    Create {
        id: String,
        /// JSON settings (persona, model, memory, rights, channels); requires the current core
        #[arg(long)]
        config: Option<std::path::PathBuf>,
    },
    /// [experimental] Dry-run a JSON create payload, reporting errors by wizard step
    Validate { file: std::path::PathBuf },
    /// [experimental] Import an agent export JSON file (no credentials are imported)
    Import {
        file: std::path::PathBuf,
        #[arg(long, value_parser = ["rename", "fail"], default_value = "fail")]
        on_conflict: String,
    },
    /// [experimental] Remove an agent from the registry (data is kept)
    Remove { id: String },
    /// [experimental] Show an agent's activity and workspace
    Status { id: String },
    /// [experimental] Pause new turns and background work while retaining state
    Pause { id: String },
    /// [experimental] Resume a paused agent (unarchive first)
    Resume { id: String },
    /// [experimental] Archive an agent, retaining its data
    Archive { id: String },
    /// [experimental] Unarchive an agent, preserving its pause state
    Unarchive { id: String },
    /// [experimental] Export a signed, secret-redacted JSON bundle or obtain a deletion offer
    Export {
        id: String,
        #[arg(long)]
        offer_only: bool,
    },
    /// [experimental] Erase an archived agent via the engine API (unavailable with the current engine)
    Delete {
        id: String,
        #[arg(long)]
        confirm_name: String,
        #[arg(long)]
        export_offer: String,
    },
    /// [experimental] Assign the initial owner of an agent that has no owner
    AssignOwner { id: String, user: String },
    /// Per-person agent use/manage rights
    Rights {
        #[command(subcommand)]
        sub: RightsCmd,
    },
}
#[derive(Subcommand, Debug)]
pub enum MemoryCmd {
    /// Capture a memory through the core (stable, ADR-016 §4)
    Add {
        #[arg(long)]
        agent: String,
        /// session key; used for capture context only until the session store lands (M1b-2c)
        #[arg(long)]
        session: Option<String>,
        text: Vec<String>,
    },
    /// Recall relevant memory blocks through the core (stable, ADR-016 §4)
    Recall {
        #[arg(long)]
        agent: String,
        /// session key; used for capture context only until the session store lands (M1b-2c)
        #[arg(long)]
        session: Option<String>,
        #[arg(long)]
        joined: bool,
        query: Vec<String>,
    },
    /// [experimental] List captured memory entries
    List {
        #[arg(long)]
        agent: String,
        /// filter by topic (mutually exclusive with --since/--until)
        #[arg(long, conflicts_with_all = ["since", "until"])]
        topic: Option<String>,
        /// epoch milliseconds, or a relative `<n>m|h|d` (e.g. `7d`); defaults to all history
        #[arg(long)]
        since: Option<String>,
        /// epoch milliseconds, or a relative `<n>m|h|d`
        #[arg(long, requires = "since")]
        until: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] Show one memory entry
    Show {
        #[arg(long)]
        agent: String,
        id: String,
    },
    /// [experimental] Forget a memory entry
    Forget {
        #[arg(long)]
        agent: String,
        id: String,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Correct a memory entry
    Correct {
        #[arg(long)]
        agent: String,
        id: String,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// [experimental] Share a memory entry with another agent
    Share {
        #[arg(long)]
        agent: String,
        id: String,
        #[arg(long, value_enum)]
        to: ShareTarget,
        /// share even if the memory is marked sensitive (otherwise a TTY prompts for it)
        #[arg(long)]
        allow_sensitive: bool,
    },
    /// [experimental] Memory subsystem state
    State {
        #[arg(long)]
        agent: String,
    },
    /// [experimental] Propose a correction to a shared memory
    Propose {
        #[arg(long)]
        agent: String,
        shared_id: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(required = true)]
        text: Vec<String>,
    },
    /// [experimental] List, accept or reject shared-memory correction proposals
    Proposals {
        #[command(subcommand)]
        sub: ProposalsCmd,
    },
    /// [experimental] Human curation of memory candidates (separate from correction proposals)
    Curation {
        #[command(subcommand)]
        sub: CurationCmd,
    },
    /// [experimental] Mark sensitivity categories on a memory entry
    Mark {
        id: String,
        /// sensitivity categories (comma-separated or repeated): health, financial, credential, identity, personal
        #[arg(long, value_delimiter = ',', required = true)]
        category: Vec<String>,
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Clear sensitivity categories from a memory entry
    Unmark {
        id: String,
        /// specific sensitivity category to clear; if omitted, every mark of the entry goes, automatic ones included
        #[arg(long)]
        category: Option<String>,
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Import memories from any chat assistant export by prompt
    ImportText(MemoryImportTextArgs),
    /// [experimental] Export memories formatted for portable text import
    ExportText(MemoryExportTextArgs),
    /// [experimental] Re-embed the store into a new embedding model: plan, run, status, abort (M2)
    Reembed(ReembedArgs),
    /// [experimental] The workspace key an agent keeps when its directory changes: show, set, clear, repair (offline)
    WorkspaceKey {
        #[command(subcommand)]
        sub: WorkspaceKeyCmd,
    },
    /// [experimental] Which Telegram bot an account name from an imported store stands for: show, set, clear (offline)
    ChatAccount {
        #[command(subcommand)]
        sub: ChatAccountCmd,
    },
    /// [experimental] Whose the persons of an old installation in the store are: show, set, clear (offline)
    Person {
        #[command(subcommand)]
        sub: PersonCmd,
    },
}

/// `memory person`: reads and changes one file of the store without a core. No card is changed.
#[derive(Subcommand, Debug)]
pub enum PersonCmd {
    /// [experimental] Show the persons a plugin or the Node engine named and whose each is; changes nothing
    ///
    /// Such a person is a hash of channel, account and user id. It is compared with the identities linked in this
    /// installation (`plur1bus user ls`) and with this terminal; what none of them gives is open. Each has a short id
    /// (`fp-...`), which `set` takes. No card and no whole user id is shown.
    Show,
    /// [experimental] Say whose they are, so that people find what was shared with them and are reminded again
    ///
    /// Without `--former` everybody whom a linked identity proves. With it one, and with `--person` also one that nothing
    /// proves: then only you know that it is right, and whoever you name sees what was shared with the old person. What an
    /// identity proves cannot be said otherwise. Shows what would change; `--apply` does it and needs a stopped core.
    Set {
        /// the person of the old installation, as `show` names it
        #[arg(long, value_name = "ID")]
        former: Option<String>,
        /// the person of this installation: an id of `plur1bus user ls`, or `local-owner`
        #[arg(long, value_name = "PERSON_ID", requires = "former")]
        person: Option<String>,
        /// write it; without this only the preview
        #[arg(long)]
        apply: bool,
    },
    /// [experimental] Take it back; without `--former` for all of them, also from a damaged file
    ///
    /// Shows what would change; `--apply` does it and needs a stopped core.
    Clear {
        /// only this person of the old installation, as `show` names it
        #[arg(long, value_name = "ID")]
        former: Option<String>,
        /// write it; without this only the preview
        #[arg(long)]
        apply: bool,
    },
}

/// `memory chat-account`: reads and changes one file of the store without a core. No card is changed.
#[derive(Subcommand, Debug)]
pub enum ChatAccountCmd {
    /// [experimental] Show the account names in the direct chats of the store and what each stands for; changes nothing
    ///
    /// Prints names, bot ids and numbers, no person and no card. A bot it suggests is a hint: only you know whether the
    /// old installation used that one.
    Show,
    /// [experimental] Say that a name stands for a bot, so that the cards of its direct chats can come up there
    ///
    /// Shows what would change; `--apply` does it and needs a stopped core. Each person still sees only what came from
    /// their own direct chat. It counts where `recall.contextWeighting.recall` is `imported`.
    Set {
        /// the account name, as `show` lists it
        #[arg(long)]
        name: String,
        /// the id of the bot: the number before the colon of its token, never the token itself
        #[arg(long, value_name = "BOT_ID")]
        bot: String,
        /// write it; without this only the preview
        #[arg(long)]
        apply: bool,
    },
    /// [experimental] Take an assignment back; without `--name` all of them, also from a damaged file
    ///
    /// Shows what would change; `--apply` does it and needs a stopped core.
    Clear {
        /// only this account name
        #[arg(long)]
        name: Option<String>,
        /// write it; without this only the preview
        #[arg(long)]
        apply: bool,
    },
}

/// `memory workspace-key`: reads and changes the key file of the store without a core. `set`, `clear` and `repair` hold
/// the locks of the home, so the core has to be stopped.
#[derive(Subcommand, Debug)]
pub enum WorkspaceKeyCmd {
    /// [experimental] Show which key each agent keeps and what the store holds under which key; changes nothing
    ///
    /// Every key has a short id (`wk-...`), which `set` takes. The directory behind it is shown only on a terminal,
    /// never with `--json`. No card content is shown.
    Show {
        /// only this agent (default: all)
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Let an agent keep a key that `show` found; needs a stopped core
    ///
    /// Shows first what becomes visible and what no longer is, then asks; a script (or `--json`) needs `--yes`. No card
    /// is rewritten. Refused while captures of the agent are unfinished. If it is interrupted, run it again.
    Set {
        #[arg(long)]
        agent: String,
        /// the id of the key, as `show` names it
        #[arg(long, value_name = "ID")]
        key: String,
        /// an agent that keeps the same key and so shares the workspace (repeatable; name all of them)
        #[arg(long, value_name = "AGENT")]
        share_with: Vec<String>,
        /// only show what would change
        #[arg(long)]
        dry_run: bool,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Take the key of an agent back; needs a stopped core
    ///
    /// The agent then has the key of its directory, and at its next start the engine looks for earlier keys again.
    /// Agents that share the key keep it. Asks first; a script (or `--json`) needs `--yes`.
    Clear {
        #[arg(long)]
        agent: String,
        /// only show what would change
        #[arg(long)]
        dry_run: bool,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Put a lost or damaged key file right again; needs a stopped core
    ///
    /// The engine writes each key down twice: in the key file and in a note per agent. This rebuilds one from the other.
    /// Where the two contradict each other, `--from` says whom to believe. Shows first who keeps which key and who shares
    /// one, then asks; a script (or `--json`) needs `--yes`. If it is interrupted, run it again.
    Repair {
        /// whom to believe where the key file and the notes contradict each other
        #[arg(long, value_enum)]
        from: Option<KeySource>,
        /// only show what would change
        #[arg(long)]
        dry_run: bool,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
}

/// The two places a workspace key is written down in.
#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum KeySource {
    /// `control/workspace-keys.json`
    File,
    /// `_workspace-keys/`, one note per agent
    Notes,
}

// Separate argument builders keep the unoptimized command-tree construction
// within the Windows main-thread stack budget as the memory CLI grows.
#[derive(Args, Debug)]
pub struct MemoryImportTextArgs {
    /// path to text file or '-' for stdin (at most 512 KiB); stdin needs --yes or --dry-run
    #[arg(long, default_value = "-")]
    pub file: String,
    /// agent that receives project memories and stores user-scope ones (default: the core's first agent)
    #[arg(long)]
    pub agent: Option<String>,
    /// store preference memories at user scope (default: skipped; the core refuses it for a non-person caller)
    #[arg(long)]
    pub all_preferences_to_user: bool,
    /// preview only without applying changes
    #[arg(long, conflicts_with = "yes")]
    pub dry_run: bool,
    /// apply or roll back without asking (required without a terminal, with --json and for stdin input)
    #[arg(long)]
    pub yes: bool,
    /// print the export prompt text for the other assistant and exit
    #[arg(
        long,
        conflicts_with_all = [
            "file", "agent", "all_preferences_to_user", "dry_run", "yes", "rollback"
        ]
    )]
    pub show_prompt: bool,
    /// roll back a previous prompt import run (needs --yes or a terminal confirmation)
    #[arg(
        long,
        conflicts_with_all = [
            "file", "agent", "all_preferences_to_user", "dry_run", "show_prompt"
        ]
    )]
    pub rollback: Option<String>,
}

#[derive(Args, Debug)]
pub struct MemoryExportTextArgs {
    /// include agent-private memories of this agent
    #[arg(long)]
    pub agent: Option<String>,
    /// output path or '-' for stdout (default: '-'); a file is written atomically with mode 0600
    #[arg(long, default_value = "-")]
    pub output: String,
    /// overwrite an existing --output file without asking (required without a terminal)
    #[arg(long)]
    pub yes: bool,
}

/// `memory reembed`: exactly one of `--plan`, `--run`, `--status`, `--abort`. The migration covers the whole installation
/// (the engine copies every agent's tables into one new generation) and keeps the old generation.
#[derive(clap::Args, Debug)]
#[command(group(clap::ArgGroup::new("action").required(true).multiple(false).args(["plan", "run", "status", "abort"])))]
pub struct ReembedArgs {
    /// Compare the store with --model and show what a migration would do; copies nothing
    #[arg(long)]
    pub plan: bool,
    /// Copy the planned migration into a new generation in throttled batches, validate it and switch
    #[arg(long)]
    pub run: bool,
    /// Show the migration's phase and progress
    #[arg(long)]
    pub status: bool,
    /// Stop at the next batch boundary; --run continues the same migration
    #[arg(long)]
    pub abort: bool,
    /// Target model: a pinned local embedding model id such as intfloat/multilingual-e5-small, or the remote provider's model id with --provider (required with --plan)
    #[arg(long, conflicts_with_all = ["run", "status", "abort"], required_if_eq("plan", "true"))]
    pub model: Option<String>,
    /// Target provider, e.g. openai, openrouter, jina or ollama (default local-transformers); every direction between local and cloud is possible
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub provider: Option<String>,
    /// OpenAI-compatible endpoint of a remote target (openai may leave it out)
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub base_url: Option<String>,
    /// Name of the environment variable that holds the remote target's key (the key itself is never passed)
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub api_key_env: Option<String>,
    /// Acknowledge now that every memory text goes to this remote target (needed when memory.embedding.privacyAck does not already admit it)
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub acknowledge_privacy: bool,
    /// Target vector dimensions, when the model supports more than one
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub dimensions: Option<u32>,
    /// Query prefix of the target model
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub query_prefix: Option<String>,
    /// Passage prefix of the target model
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub passage_prefix: Option<String>,
    /// Milliseconds to pause between batches (default 250)
    #[arg(long, conflicts_with_all = ["run", "status", "abort"])]
    pub throttle_ms: Option<u32>,
    /// With --run: copy and validate, but do not switch to the new generation
    #[arg(long, conflicts_with_all = ["plan", "status", "abort"])]
    pub no_switch: bool,
    /// With --run: return as soon as the run has started instead of following it
    #[arg(long, conflicts_with_all = ["plan", "status", "abort"])]
    pub no_wait: bool,
    /// With --run: do not ask for confirmation (required outside a terminal)
    #[arg(long, conflicts_with_all = ["plan", "status", "abort"])]
    pub yes: bool,
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub enum ShareTarget {
    Workspace,
    User,
}

#[derive(clap::ValueEnum, Clone, Debug)]
pub enum ProposalStatus {
    Pending,
    Accepted,
    Rejected,
    Stale,
}

#[derive(Subcommand, Debug)]
pub enum ProposalsCmd {
    /// [experimental] List shared-memory correction proposals
    List {
        #[arg(long)]
        agent: String,
        #[arg(long, value_enum)]
        status: Option<ProposalStatus>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] Accept a proposal
    Accept {
        #[arg(long)]
        agent: String,
        proposal_id: String,
    },
    /// [experimental] Reject a proposal
    Reject {
        #[arg(long)]
        agent: String,
        proposal_id: String,
        #[arg(long)]
        note: Option<String>,
    },
}
#[derive(Subcommand, Debug)]
pub enum CurationCmd {
    /// [experimental] List the human curation queue
    List {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] Keep a curation record
    Keep {
        #[arg(long)]
        agent: String,
        id: String,
    },
    /// [experimental] Drop a curation record
    Drop {
        #[arg(long)]
        agent: String,
        id: String,
    },
}
#[derive(clap::Args, Debug)]
pub struct DreamsLearnTarget {
    #[arg(long)]
    pub agent: String,
    #[arg(long, conflicts_with = "installation")]
    pub project: Option<String>,
    #[arg(long)]
    pub installation: bool,
}
#[derive(Subcommand, Debug)]
pub enum DreamsLearnCmd {
    /// [experimental] Run the current learning window
    Run(DreamsLearnTarget),
    /// [experimental] Last run, next run and breaker
    Status(DreamsLearnTarget),
    /// [experimental] List review findings
    List(DreamsLearnTarget),
    /// [experimental] Inspect a finding and authorized live evidence
    Show { id: String },
    /// [experimental] Apply a reviewed finding through public MemoryOps
    Accept {
        id: String,
        #[arg(long)]
        hash: String,
        #[arg(long, value_parser = ["correct", "forget"])]
        stale_action: Option<String>,
    },
    /// [experimental] Reject the reviewed finding
    Reject {
        id: String,
        #[arg(long)]
        hash: String,
    },
    /// [experimental] Roll back an imported finding
    Rollback { id: String },
    /// [experimental] Show measured shadow precision and closed gates
    Calibration(DreamsLearnTarget),
}
#[derive(Subcommand, Debug)]
pub enum DreamsCmd {
    /// [experimental] Shadow learning runs and human review
    Learn {
        #[command(subcommand)]
        sub: DreamsLearnCmd,
    },
    /// [experimental] Dreaming status: the three phase schedules, last runs, breaker and importance, plus the engine jobs
    Status {
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Run a dreaming phase (light, rem or deep) now under every guard but the cron gate; an engine job name still runs that job
    Run {
        /// light, rem or deep (a phase), or an engine job name such as gc-run
        target: String,
        #[arg(long)]
        agent: String,
        /// evaluate the guards and print what would happen, without a ledger row or an engine call (phases only)
        #[arg(long)]
        dry_run: bool,
    },
    /// [experimental] Dreaming run history; with --run, one run and its log
    Log {
        #[arg(long, required_unless_present = "run")]
        agent: Option<String>,
        #[arg(long, conflicts_with = "phase")]
        job: Option<String>,
        /// show the phase ledger (light, rem or deep) instead of the engine job history
        #[arg(long, value_enum)]
        phase: Option<PhaseArg>,
        /// one phase run by id, with its per-run log
        #[arg(long, conflicts_with_all = ["job", "phase"])]
        run: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// [experimental] Phase schedules: get, set
    Schedule {
        #[command(subcommand)]
        sub: DreamsScheduleCmd,
    },
    /// [experimental] Enable one phase's schedule
    Enable {
        #[arg(value_enum)]
        phase: PhaseArg,
        #[arg(long)]
        agent: String,
    },
    /// [experimental] Disable one phase's schedule (run now still works)
    Disable {
        #[arg(value_enum)]
        phase: PhaseArg,
        #[arg(long)]
        agent: String,
    },
    /// [experimental] Read the private dreaming diary of an agent
    Diary {
        #[arg(long)]
        agent: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DreamsScheduleCmd {
    /// [experimental] The three phase schedules of an agent
    Get {
        #[arg(long)]
        agent: String,
    },
    /// [experimental] Change one phase's cron (5 fields), IANA timezone or enabled switch
    Set {
        #[arg(value_enum)]
        phase: PhaseArg,
        #[arg(long)]
        agent: String,
        #[arg(long)]
        cron: Option<String>,
        #[arg(long)]
        timezone: Option<String>,
        #[arg(long)]
        enabled: Option<bool>,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhaseArg {
    Light,
    Rem,
    Deep,
}

impl PhaseArg {
    pub fn as_str(self) -> &'static str {
        match self {
            PhaseArg::Light => "light",
            PhaseArg::Rem => "rem",
            PhaseArg::Deep => "deep",
        }
    }
}
#[derive(Subcommand, Debug)]
pub enum ConfigCmd {
    /// Get a config value (stable, ADR-016 §4)
    Get {
        #[arg(conflicts_with = "tier")]
        key: Option<String>,
        /// print only the keys in this tier (D29); mutually exclusive with KEY
        #[arg(long, value_enum, conflicts_with = "key")]
        tier: Option<TierArg>,
    },
    /// Set a config value (stable, ADR-016 §4)
    ///
    /// A change to the memory engine's models (engine.embedding, engine.reranker, engine.modelPreparation, embedding.*) is
    /// checked by the running core first: a model the engine could not load is refused. One that moves a memory store with
    /// data to another embedding model runs the re-embedding migration instead of writing the value: in the foreground,
    /// until its switch writes the new embedding, or in the core's background with --background.
    Set {
        key: String,
        value: String,
        #[arg(long)]
        yes: bool,
        #[arg(long)]
        dry_run: bool,
        /// When the change moves the memory store to another embedding model: start the re-embedding and return instead of following it
        #[arg(long)]
        background: bool,
    },
    /// [experimental] Print the config JSON Schema
    Schema {
        /// filter the schema to one tier (D29)
        #[arg(long, value_enum, default_value = "all")]
        tier: TierFilter,
    },
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum TierArg {
    Basic,
    Advanced,
}

impl From<TierArg> for plur1bus_config::Tier {
    fn from(t: TierArg) -> Self {
        match t {
            TierArg::Basic => plur1bus_config::Tier::Basic,
            TierArg::Advanced => plur1bus_config::Tier::Advanced,
        }
    }
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
pub enum TierFilter {
    All,
    Basic,
    Advanced,
}
#[derive(Subcommand, Debug)]
pub enum ServiceCmd {
    /// [experimental] Register the supervisor with the OS service manager and start it
    Install {
        /// register only; the service starts at the next login
        #[arg(long)]
        no_start: bool,
        /// Extra environment for the service, KEY=VALUE (internal; not supported on Windows)
        #[arg(long = "env", hide = true, value_name = "KEY=VALUE")]
        env: Vec<String>,
    },
    /// [experimental] Stop and unregister the supervisor's OS service
    Uninstall,
    /// [experimental] Show whether the OS service is registered and running
    Status,
}

#[derive(Subcommand, Debug)]
pub enum ModuleCmd {
    /// [experimental] List the installed modules and their state
    ///
    /// One line per module under `modules/`: name, version, priority and band, scope, whether
    /// `modules.<name>.enabled` lets it run, its supervised state (while a supervisor runs) and why it cannot start.
    List,
    /// [experimental] Show the module dependency graph
    ///
    /// The modules as a tree by priority band (needs and consumes edges under each), then the needs-cycles and what
    /// does not resolve.
    Graph,
    /// [experimental] Install a module from a directory (copied into modules/<name>)
    ///
    /// Refused, with nothing copied, when the directory holds a symlink, the manifest is invalid, names a reserved
    /// module (core, supervisor) or has an entry outside the directory. A running module of that name is restarted.
    Install { path: PathBuf },
    /// [experimental] Stop and remove an installed module (its config section stays)
    Uninstall {
        name: String,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Start a module (needs a running supervisor)
    Start { name: String },
    /// [experimental] Stop a module until `module start` or a supervisor restart (needs a running supervisor)
    ///
    /// A runtime stop only: `config set modules.<name>.enabled false` is the persistent switch.
    Stop { name: String },
    /// [experimental] Restart a module (needs a running supervisor)
    Restart { name: String },
}

#[derive(Subcommand, Debug)]
pub enum BackupCmd {
    /// [experimental] Create a consistent, checksummed archive of this installation (needs a running core)
    ///
    /// The core stages the memory store through the engine's snapshot and every SQLite database through the SQLite
    /// backup API; config, agents, skills, modules, extensions, catalog, the capture journal, the system-job ledger, the
    /// private dream diaries, the record of what was forgotten and `media` (images, videos and attachments from
    /// channels, without the generation jobs) are copied, and `data/ext`, what extensions keep for themselves. An
    /// extension can keep tokens there that nobody recognizes, and the archive is not encrypted: `--no-extension-data`
    /// leaves it out. The output says how much of both is in the archive and which places with data of yours are not:
    /// `mcp` (installed MCP packages), among others. Extensions go on working; a file of theirs that keeps changing is
    /// left out and named by its extension. Media that the core removes meanwhile are no error. The core removes every medium 30 days after it
    /// was made, a restored one as well. With media the archive has format 3, with data of extensions format 4, which an earlier version refuses to read.
    /// The archive is private to the user. The secret store is never read: API keys stay in the OS keyring and
    /// `run/` (tokens) is never archived, and a webhook secret kept in `config.json` is replaced by a placeholder. The API
    /// account database (`state/api/accounts.db`) is excluded unless `--include-api-accounts` is supplied; including it
    /// archives password hashes, TOTP seeds and token hashes. Checksums detect corruption;
    /// the archive is not signed or encrypted.
    Create {
        /// where to write the archive (default: `<home>/backups/plur1bus-backup-<UTC>.tar.gz`); an existing file is never overwritten
        #[arg(long)]
        out: Option<PathBuf>,
        /// list what would be archived and where, without touching the core or writing anything
        #[arg(long)]
        dry_run: bool,
        /// include the API account database with password hashes, TOTP seeds and token hashes
        /// in the unencrypted archive
        #[arg(long)]
        include_api_accounts: bool,
        /// leave images, videos and attachments (`media`, at most 1 GiB) out of the archive
        #[arg(long)]
        no_media: bool,
        /// leave what extensions keep for themselves (`data/ext`) out of the archive
        #[arg(long)]
        no_extension_data: bool,
    },
    /// [experimental] Check an archive: manifest, every entry against its SHA-256, nothing extra, nothing missing
    ///
    /// Exits 2 (`E_INVALID_PARAMS`) with a `reason` (archive-corrupt, truncated, manifest-invalid, unsupported-format, unexpected-entry,
    /// checksum-mismatch, missing-entry, tombstones-damaged) for an archive a restore would refuse.
    Verify {
        /// the archive
        file: PathBuf,
    },
    /// [experimental] Restore an archive into this home (stop the daemon or `core run` first)
    ///
    /// Verifies first, extracts into a staging directory, then swaps each unit in by rename. Whatever is replaced is kept in
    /// `<home>/backups/pre-restore-<id>/`; a failure puts the old state back. The record of what was forgotten is never
    /// replaced: what the archive has on record is added to it, so nothing forgotten comes back. An archive without
    /// `media` or `data/ext` leaves those of this home as they are, and stderr says so. If the archive has memories of another
    /// directory and does not say that their agent keeps them (Rust engine, older archives), stderr names the
    /// `memory workspace-key set` command to run before the first start of the core; nothing is set by itself. An archive of an earlier
    /// version has no such record, and the command warns if this home has none either. Defaults to a read-only plan.
    /// Applying requires `--confirm` (`--yes` is an alias). `--force` never confirms a restore or breaks writer locks.
    /// Stop the daemon (`plur1bus daemon stop`) or the `core run` process first and start no core until the restore
    /// has finished: it refuses while a supervisor or a core answers or a legacy core still holds
    /// `run/core-legacy.lock`, and it holds the writer locks until it returns.
    ///
    /// The pre-restore copies stay for good unless `--keep N` is given: after a restore that went through completely,
    /// only the N newest `pre-restore-<UTC>-<id>` directories stay (the one just made counts and is never removed);
    /// symlinks, files, archives and other names in `backups/` are never touched. If `backups/` is missing or is a symlink,
    /// the command warns and skips retention. A restore that replaces nothing makes no copy; then the N newest existing
    /// ones stay. Nothing is deleted while an earlier
    /// restore's `state/.restore-reapply-tombstones` marker is still there (a warning on stderr says so), after a
    /// failed or rolled-back restore, or on `--dry-run`. A copy that cannot be removed is a warning on stderr; the
    /// restore still succeeded.
    Restore {
        /// the archive
        file: PathBuf,
        /// print what would be replaced, created and removed, without changing anything
        #[arg(long)]
        dry_run: bool,
        /// explicitly apply the verified restore plan
        #[arg(long, visible_alias = "yes")]
        confirm: bool,
        /// bypass endpoint liveness probes with a warning; held writer locks still refuse
        #[arg(long)]
        force: bool,
        /// after a complete restore, keep only the N newest pre-restore copies (1 to 999,999,999; default: keep all)
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=999_999_999))]
        keep: Option<u32>,
    },
}

#[derive(Subcommand, Debug)]
pub enum AdminCmd {
    /// [experimental] Obsidian vault setup for an agent: detect, prepare, confirm
    Obsidian {
        #[command(subcommand)]
        sub: ObsidianCmd,
    },
    /// [experimental] Migrate the memory store's schema (needs a running core)
    ///
    /// Asks first on a terminal; a script (or `--json`) needs `--yes`. Refused unless FROM is the store's current
    /// version; applying FROM = TO changes nothing. The engine offers no dry run.
    Migrate {
        /// the store's current schema version (decimal, at most 9 digits)
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..=999_999_999))]
        from: u32,
        /// the schema version to migrate to (decimal, at most 9 digits)
        #[arg(long, value_parser = clap::value_parser!(u32).range(0..=999_999_999))]
        to: u32,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Embedding provider: probe, serve
    Embedding {
        #[command(subcommand)]
        sub: EmbeddingCmd,
    },
}

#[derive(Subcommand, Debug)]
pub enum AcpCmd {
    /// [experimental] Serve ACP (schema v1) on stdin/stdout for an editor such as Zed
    ///
    /// stdout carries only ACP JSON-RPC lines; diagnostics go to stderr and never contain prompts, model output or
    /// credentials. Each ACP session becomes one harness session of kind `acp`. Needs a running core
    /// (`plur1bus daemon start`). Not affected by `--json`.
    Serve {
        /// The agent the editor talks to (default: the only registered agent)
        #[arg(long)]
        agent: Option<String>,
        /// Initial ACP session mode; coding binds the granted editor worktree
        #[arg(long, value_parser = ["chat", "coding"], default_value = "chat")]
        profile: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum SessionCmd {
    /// [experimental] List your chat sessions (pinned first, then by last turn)
    List {
        /// Owner principal filter (operator metadata view)
        #[arg(long)]
        owner: Option<String>,
        /// Include all owners' metadata; transcripts remain protected
        #[arg(long)]
        all_owners: bool,
        #[arg(long)]
        agent: Option<String>,
        /// direct, card, project, channel or acp
        #[arg(long, value_parser = ["direct", "card", "project", "channel", "acp"])]
        kind: Option<String>,
        /// Show archived sessions: `only` or `any` (default: none)
        #[arg(long, value_parser = ["only", "any"])]
        archived: Option<String>,
        /// Full-text search over titles and messages
        #[arg(long)]
        search: Option<String>,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] Show one session and its last messages
    Show {
        id: String,
        /// How many of the last messages to show
        #[arg(long, default_value_t = 20)]
        messages: u32,
        /// Also show the tool outputs hidden from the context view, with their originals
        #[arg(long)]
        include_hidden: bool,
    },
    /// [experimental] Read or change this session's model and reasoning level
    Model {
        #[command(subcommand)]
        command: SessionModelCmd,
    },
    /// [experimental] Archive a session (nothing is deleted)
    Archive { id: String },
}

#[derive(Subcommand, Debug)]
pub enum SessionModelCmd {
    /// [experimental] Read the model profile, default and reasoning level
    Get { session: String },
    /// [experimental] Preview and confirm a model or reasoning change
    #[command(group(clap::ArgGroup::new("selection").args(["model", "reasoning"]).required(true).multiple(true)))]
    Set {
        session: String,
        #[arg(long, value_name = "PROFILE")]
        model: Option<String>,
        #[arg(long, value_parser = ["default", "off", "minimal", "low", "medium", "high", "xhigh"])]
        reasoning: Option<String>,
        /// Confirm the cache and cost warning for scripts
        #[arg(long)]
        yes: bool,
    },
}

#[derive(clap::Args, Debug)]
pub struct ChatArgs {
    /// Reasoning level for this session (default leaves control to the provider)
    #[arg(long, value_parser = ["default", "off", "minimal", "low", "medium", "high", "xhigh"])]
    pub reasoning: Option<String>,
    /// Configured model profile for this session; warns and asks before switching
    #[arg(long, value_name = "PROFILE")]
    pub model: Option<String>,
    /// Confirm the model switch for scripts (including --json)
    #[arg(long)]
    pub yes: bool,
    /// The agent to talk to (default: the only registered agent)
    #[arg(long)]
    pub agent: Option<String>,
    /// Continue this session instead of starting a new one
    #[arg(long)]
    pub session: Option<String>,
    /// Start the chat incognito: nothing of it is remembered
    #[arg(long)]
    pub no_memory: bool,
    /// One message to send; without it, lines are read from stdin until EOF
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AuditPin {
    pub seq: u64,
    pub hash: String,
}

fn parse_audit_pin(text: &str) -> Result<AuditPin, String> {
    const ERROR: &str =
        "expected positive safe sequence and 64 lowercase hexadecimal hash (SEQ:HASH)";
    let (sequence, hash) = text.split_once(':').ok_or(ERROR)?;
    let seq: u64 = sequence.parse().map_err(|_| ERROR)?;
    if !sequence.bytes().all(|c| c.is_ascii_digit())
        || seq == 0
        || seq > 9_007_199_254_740_991
        || hash.len() != 64
        || !hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return Err(ERROR.into());
    }
    Ok(AuditPin {
        seq,
        hash: hash.into(),
    })
}

#[derive(Subcommand, Debug)]
pub enum AuditCmd {
    /// [experimental] Verify the audit chain and its anchor (read-only; exits 1 when anything is wrong)
    ///
    /// Every line of the chained audit file must carry the SHA-256 of the line before it, sequence numbers must
    /// be gapless across rotated files, and the anchor file must match the newest line. Asks the core
    /// (`audit.verify`, Owner and Admin only); the CLI does not read the files itself. After a `reanchor` the result
    /// also names the era boundary and checks the set-aside chain up to its first deviation. `--pin SEQ:HASH` also
    /// checks a sequence/hash pair recorded outside this host (rotated files included).
    Verify {
        /// Check an externally recorded sequence/hash pair, including older rotated files (no external transmission)
        #[arg(long, value_name = "SEQ:HASH", value_parser = parse_audit_pin)]
        pin: Option<AuditPin>,
    },
    /// [experimental] Start a new era of the audit chain when writers refuse the old one (owner only; keeps every old file)
    ///
    /// Writers refuse to append when the anchor is missing or invalid, when the chain is shorter than the anchor,
    /// when its end does not match the anchor, or when its last line is not a chain line. This command repairs that
    /// state under the same lock the writers use, also while the core is stopped: the chain files and the anchor are
    /// renamed to `<name>.pre-reanchor-<ms>` (never deleted), and a new chain begins with an `audit.chain.reanchored`
    /// event that records the old anchor, the old end, your reason (secrets redacted), the actor and the set-aside
    /// files. It refuses with "nothing to repair" when writers accept the chain. Run it as the user that owns the home.
    /// `--dry-run` shows the finding and changes nothing.
    Reanchor {
        /// Why the chain is repaired; recorded in the first event of the new chain (secrets are redacted)
        #[arg(long, value_name = "TEXT", required_unless_present = "dry_run")]
        reason: Option<String>,
        /// Show what is wrong and what would be set aside; change nothing
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum JobsCmd {
    /// [experimental] List scheduled tasks (defaults to user jobs)
    List {
        #[arg(long, default_value = "user", value_parser = ["user", "system", "agent", "all"])]
        kind: String,
    },
    /// [experimental] Create a recurring task under the authenticated person's identity
    Create {
        #[arg(long)]
        name: String,
        #[arg(long)]
        agent: String,
        #[arg(long)]
        prompt: String,
        /// Five-field cron expression
        #[arg(long)]
        cron: String,
        /// IANA timezone (never implicitly the host timezone)
        #[arg(long)]
        timezone: String,
        #[arg(long)]
        disabled: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum TokensCmd {
    /// [experimental] Count the items in a JSON request read from a file or standard input
    Count {
        /// File containing engine.tokens.count parameters. Use - to read standard input.
        #[arg(value_name = "FILE", default_value = "-")]
        request: std::path::PathBuf,
    },
    /// [experimental] List tokenizer families, counting methods, and artifact states
    Families,
}

#[derive(Subcommand, Debug)]
pub enum BudgetCmd {
    /// [experimental] Show usage for the current day and month and every limit with its state
    Status {
        /// only this agent's usage (and the global limits plus its own)
        #[arg(long, value_name = "ID")]
        agent: Option<String>,
    },
    /// [experimental] Set or clear a limit, or the time zone budget periods follow
    ///
    /// A limit needs `--global` or `--agent`, `--period`, and at least one of `--soft`, `--hard`,
    /// `--clear-soft`, `--clear-hard`. Values are whole numbers in the metric: input + output tokens
    /// (output includes reported reasoning tokens), generated images, or seconds of generated video.
    /// A bound left out stays as it is.
    Set {
        /// the limit covers all agents together
        #[arg(long, conflicts_with = "agent")]
        global: bool,
        /// the limit covers this agent
        #[arg(long, value_name = "ID")]
        agent: Option<String>,
        /// the period the limit resets on (local calendar day or month)
        #[arg(long, value_parser = ["day", "month"])]
        period: Option<String>,
        /// what is counted: input + output tokens (the default), generated images, or seconds of generated video
        #[arg(long, value_parser = ["tokens", "images", "video-seconds"])]
        metric: Option<String>,
        /// warn (once per period) above this value
        #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
        soft: Option<String>,
        /// refuse calls that would exceed this value
        #[arg(long, value_name = "VALUE", allow_hyphen_values = true)]
        hard: Option<String>,
        /// remove the soft bound
        #[arg(long, conflicts_with = "soft")]
        clear_soft: bool,
        /// remove the hard bound
        #[arg(long, conflicts_with = "hard")]
        clear_hard: bool,
        /// an IANA time zone name the periods follow (default UTC)
        #[arg(long, value_name = "ZONE")]
        timezone: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModelCmd {
    /// [experimental] List the model catalog (reads the file read-only when the core is down)
    List {
        #[arg(long)]
        provider: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long)]
        status: Option<String>,
        #[arg(long)]
        new: bool,
        #[arg(long, requires = "new")]
        ack: bool,
    },
    /// [experimental] Scan configured providers for their current models (non-zero exit when a selected provider failed)
    Scan {
        #[arg(long)]
        provider: Option<String>,
    },
    /// [experimental] Set or clear a person's values on a model, create or remove a manual entry
    Override {
        provider: String,
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, value_name = "N")]
        context_window: Option<u64>,
        #[arg(long = "capability")]
        capability: Vec<String>,
        #[arg(long = "alias")]
        alias: Vec<String>,
        #[arg(long = "clear")]
        clear: Vec<String>,
        #[arg(long)]
        clear_all: bool,
        #[arg(long, conflicts_with = "remove")]
        create: bool,
        #[arg(long)]
        remove: bool,
    },
}

/// How long a grant added with `grant add` lasts (`once` exists only as an answer to a request).
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantScopeArg {
    Task,
    Session,
    Always,
}

impl GrantScopeArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Task => "task",
            Self::Session => "session",
            Self::Always => "always",
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantAccessArg {
    Read,
    Write,
}

impl GrantAccessArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantStateArg {
    Active,
    Revoked,
    Consumed,
    Suspended,
}

impl GrantStateArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Revoked => "revoked",
            Self::Consumed => "consumed",
            Self::Suspended => "suspended",
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalStatusArg {
    Pending,
    Approved,
    Denied,
    Used,
    Expired,
    Cancelled,
}

impl ApprovalStatusArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Approved => "approved",
            Self::Denied => "denied",
            Self::Used => "used",
            Self::Expired => "expired",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecideScopeArg {
    Once,
    Task,
    Session,
    Always,
}

impl DecideScopeArg {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Task => "task",
            Self::Session => "session",
            Self::Always => "always",
        }
    }
}

#[derive(Args, Debug, Clone)]
pub struct GrantAddArgs {
    /// the capability to grant, e.g. `fs.write` (some capabilities can never be granted)
    pub capability: String,
    /// the agent that receives the grant
    #[arg(long)]
    pub agent: String,
    /// how long it lasts: the task, the session, or until revoked (auto-expires after 90 days unused)
    #[arg(long, value_enum)]
    pub scope: GrantScopeArg,
    /// the task the grant is bound to (required for `--scope task`)
    #[arg(long, value_name = "ID")]
    pub task_id: Option<String>,
    /// the session the grant is bound to (required for `--scope session`)
    #[arg(long, value_name = "ID")]
    pub session_id: Option<String>,
    /// the job this standing grant covers, e.g. `engine:embedding-drain`, or `engine:*` for the entire built-in catalogue
    #[arg(long, value_name = "ID")]
    pub job_id: Option<String>,
    /// limit the grant to this path (default: the whole capability)
    #[arg(long, value_name = "PATH")]
    pub path: Option<String>,
    /// read or write access on `--path` (write implies read)
    #[arg(long, value_enum, requires = "path")]
    pub access: Option<GrantAccessArg>,
    /// the path grant covers everything below `--path`, not only its direct children
    #[arg(long, requires = "path")]
    pub recursive: bool,
    /// end the grant at a time: `30m`, `12h`, `7d`, or an RFC 3339 UTC time such as 2026-12-31T23:59:59Z
    #[arg(long, value_name = "WHEN")]
    pub expires: Option<String>,
    /// let the agent pass this grant on to the helpers it starts
    #[arg(long)]
    pub delegable: bool,
}

#[derive(Subcommand, Debug)]
pub enum GrantCmd {
    /// [experimental] List grants, newest first (owner/admin only)
    List {
        /// only this agent's grants
        #[arg(long)]
        agent: Option<String>,
        /// only this capability
        #[arg(long)]
        capability: Option<String>,
        /// only grants in this state
        #[arg(long, value_enum)]
        state: Option<GrantStateArg>,
        /// at most this many (1-500, default 100)
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] Show one grant of the calling person
    Show {
        /// the grant id (grt_...)
        id: String,
    },
    /// [experimental] Give an agent a standing permission (scope task, session or always)
    ///
    /// `once` grants exist only as the answer to a request: use `plur1bus approval approve`.
    Add(GrantAddArgs),
    /// [experimental] Revoke a grant now; revoking a revoked grant changes nothing
    Revoke {
        /// the grant id (grt_...)
        id: String,
        /// a note shown in this command's output; `grant.revoke` takes only an id, so the core never receives it
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Subcommand, Debug)]
pub enum ApprovalCmd {
    /// [experimental] List approval requests, newest first
    List {
        #[arg(long, value_enum)]
        status: Option<ApprovalStatusArg>,
        /// only this agent's requests
        #[arg(long)]
        agent: Option<String>,
        /// at most this many (1-500, default 100)
        #[arg(long)]
        limit: Option<u32>,
    },
    /// [experimental] The pending queue: requests waiting for a person (approval list --status pending)
    Pending,
    /// [experimental] Show one approval request
    Show {
        /// the request id (apr_...)
        id: String,
    },
    /// [experimental] Approve a pending request after showing exactly what it asks for
    ///
    /// The request (command line or diff summary, targets, risk) is printed first. In a terminal you confirm with
    /// `y`; outside a terminal `--yes` is required, so nothing is approved silently.
    ///
    /// A request above low risk needs one more thing on a plain local connection: a fresh confirmation by the operating
    /// system itself (Touch ID, Windows Hello or the consent prompt, polkit). The core asks for it and the dialog appears
    /// on this machine; it covers this one approval and expires after 60 s. Without it the request stays pending.
    Approve {
        /// the request id (apr_...)
        id: String,
        /// how long the permission lasts; default: the narrowest option the request offers
        #[arg(long, value_enum)]
        scope: Option<DecideScopeArg>,
        /// let the agent pass the permission on to the helpers it starts
        #[arg(long)]
        delegable: bool,
        /// do not ask for confirmation (required outside a terminal); the request is still printed
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Deny a pending request
    Deny {
        /// the request id (apr_...)
        id: String,
    },
    /// [experimental] Verify the HMAC chain of the approval store; exit 1 and the first broken position if it breaks
    Verify,
    /// [experimental] Redacted approval-related HMAC-chain entries of the calling person
    Audit {
        /// at most this many (1-500, default 100)
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..=500))]
        limit: Option<u32>,
    },
}

#[derive(Subcommand, Debug)]
pub enum SecretCmd {
    /// [experimental] Which backend holds the secrets (keyring or encrypted file), why, and how many
    Status,
    /// [experimental] Store a secret; the value is read from stdin (pipe it), never from an argument
    ///
    /// One trailing newline is removed. Replacing a secret revokes the leases on the old value.
    Set {
        /// the secret's name: letters, digits and . _ : / @ - (at most 128, first a letter or digit)
        name: String,
        /// what the secret is for (one line, at most 200 characters, never the value); the agent sees it in `secret_names`. Omitted, a replacement keeps the stored text; an empty text removes it
        #[arg(long)]
        description: Option<String>,
        /// refused: a value never goes in an argument (kept only so the refusal does not echo it)
        #[arg(hide = true, num_args = 0.., allow_hyphen_values = true)]
        rest: Vec<String>,
    },
    /// [experimental] Change only a secret's description (owner only); never reads its value back to the caller
    Describe {
        name: String,
        /// new description, one line of at most 200 characters
        #[arg(required_unless_present = "clear", conflicts_with = "clear")]
        text: Option<String>,
        /// remove the description
        #[arg(long)]
        clear: bool,
    },
    /// [experimental] Show a secret's metadata; `--reveal` prints its value (audited, owner only)
    Get {
        name: String,
        /// print the value itself (it is the only command that does)
        #[arg(long)]
        reveal: bool,
    },
    /// [experimental] Delete a secret from every available backend
    Rm {
        name: String,
        /// skip the confirmation prompt (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] List secret names (never values)
    Ls,
}

#[derive(Subcommand, Debug)]
pub enum ObsidianCmd {
    /// [experimental] List the Obsidian vaults the agent may use and whether each is confirmed
    ///
    /// The configured vaults, the agent's workspace and every `--candidate` (at most 20). Read-only.
    Detect {
        #[arg(long)]
        agent: String,
        /// a directory to check as a vault (repeatable)
        #[arg(long = "candidate", value_name = "PATH")]
        candidates: Vec<PathBuf>,
    },
    /// [experimental] Start the one-time confirmation of a vault: prints a nonce valid for 10 minutes
    ///
    /// Writes nothing; `admin obsidian confirm` with the nonce records the confirmation.
    Prepare {
        #[arg(long)]
        agent: String,
        vault: PathBuf,
    },
    /// [experimental] Confirm a vault with the nonce `admin obsidian prepare` printed
    Confirm {
        #[arg(long)]
        agent: String,
        nonce: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum EmbeddingCmd {
    /// [experimental] Check that the embedding provider answers (exit 1 when it does not)
    Probe {
        /// call the provider again instead of answering the last successful probe
        #[arg(long)]
        refresh: bool,
    },
    /// [experimental] Serve the core's embeddings over the scoped IPC endpoint (platform default address)
    ///
    /// Serving lasts only as long as this core process: it ends when the core stops or is restarted (by the
    /// supervisor after a crash or a core-class configuration change); run it again after a restart.
    Serve {
        /// stop serving instead
        #[arg(long)]
        stop: bool,
    },
}

#[derive(Subcommand, Debug)]
pub enum DaemonCmd {
    /// [experimental] Start the supervisor (and its core) if it is not already running
    ///
    /// Waits for the core. With the Rust engine it then waits up to 10 s for the engine; if that is not ready by then
    /// the command still succeeds, says that memory is still loading and has `engineReady: false` in `--json`.
    Start {
        /// return as soon as the supervisor's endpoint answers, without waiting for the core to become ready
        #[arg(long)]
        no_wait: bool,
    },
    /// [experimental] Stop the supervisor (and its core)
    ///
    /// Says `not running` only when nobody holds the supervisor's lock (without a lock file: and no process lives for
    /// its pid file). A supervisor that is there but does not answer is asked again until the stop budget is over; the command then
    /// fails with `E_LOCKED` (exit 3, reason `supervisor-unresponsive`) and never ends the process itself.
    Stop {
        /// milliseconds the core gets to shut down before the supervisor kills it (default: 10000)
        #[arg(long)]
        budget_ms: Option<u64>,
    },
    /// [experimental] Stop then start the supervisor
    Restart,
    /// [experimental] Supervisor and core status
    ///
    /// Prints `supervisor: <state>`, `core: <state>[: reason][; restart in N ms]` and the OS service registration.
    /// With `--json` (`daemon.status/1`), `supervisor` is always the supervisor's own entry (`process.state`, plus
    /// `instanceId`, `pid` and `uptimeMs` while it answers; `stopped` when nothing runs, `degraded` with reason
    /// `unresponsive` when it does not answer), `children` the supervised children beside it (empty unless it
    /// answers), `service` the registration, and `sharedMemory` the core's shared-memory support when the core
    /// answers.
    Status,
}

/// `--state` of `skill list` and `plugin list`.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExtState {
    Installed,
    Enabled,
}

/// `--kind` of `plugin list`.
#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginKind {
    Module,
    Channel,
    McpServer,
    Bundle,
}

/// The install flags `skill install` and `plugin install` share.
#[derive(Args, Debug, Clone)]
pub struct InstallFlags {
    /// Select a bundle member (repeatable); every nonoptional member is required. Omit to install all members
    #[arg(long = "member", value_name = "NAME")]
    pub members: Vec<String>,
    /// Acknowledge that the package is not signed (with --yes; a terminal asks instead)
    #[arg(long)]
    pub allow_unsigned: bool,
    /// Acknowledge that the package is signed by a key this harness does not trust (with --yes; a terminal asks)
    #[arg(long)]
    pub allow_unknown_signer: bool,
    /// Acknowledge that the package is a lower version than the installed one (with --yes; a terminal asks)
    #[arg(long)]
    pub allow_downgrade: bool,
    /// Only inspect: print the disclosure (`ext.inspect/1` with --json) and install nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Do not ask (required outside a terminal); acknowledges the capabilities, but never a trust tier or a downgrade:
    /// those need their --allow-* flag
    #[arg(long)]
    pub yes: bool,
}

/// Compatibility entry point for importing an MCP bundle through plugin installation (M-A9).
#[derive(Subcommand, Debug)]
pub enum McpCmd {
    /// [experimental] Alias for `plugin install`: inspect and install an MCP bundle
    Import {
        /// `.mcpb`, `.dxt`, `.p1x`, or `-` for a `.p1x` on stdin
        path: String,
        #[command(flatten)]
        flags: InstallFlags,
    },
    /// [experimental] Serve the harness MCP server on stdin/stdout for foreign hosts (M6-A)
    ///
    /// stdout carries only MCP JSON-RPC lines; diagnostics go to stderr. Reads agent-bound
    /// token from PLUR1BUS_MCP_TOKEN. Not affected by `--json`.
    Serve {
        /// The agent to expose on the MCP server (default: the only registered agent)
        #[arg(long)]
        agent: Option<String>,
    },
}

/// `plur1bus skill` (spec §10.1).
#[derive(Subcommand, Debug)]
pub enum SkillCmd {
    /// [experimental] List the installed skills: version, state, source, trust and the agents that have each
    List {
        /// Only the skills this agent has
        #[arg(long, value_name = "ID")]
        agent: Option<String>,
        /// Only the skills from this source (file, bundled, local, or an import source)
        #[arg(long, value_name = "SOURCE")]
        source: Option<String>,
        #[arg(long, value_enum)]
        state: Option<ExtState>,
    },
    /// [experimental] Show one skill: its package, trust, capabilities, scripts, files and trash entries
    Show { name: String },
    /// [experimental] Install a skill; first-party packages activate for all agents, other packages stay disabled
    ///
    /// Inspects the package first and prints the disclosure: trust tier and why, signer key, id, version, publisher,
    /// licence, every capability, every script with its size and first line, the runtime, the secrets and what it
    /// replaces. A terminal asks once; with --yes the matching --allow-* flag acknowledges an unsigned, unknown-signer
    /// or downgrade package. A folder, `.zip` or `.skill` becomes an unsigned package. For other trust tiers,
    /// `--enable` activates it in the same step (for the listed agents only, with `--enable=bernd,anna`). First-party
    /// installations always activate for all agents; a later enable can narrow them.
    Install {
        /// `.p1x`, `.skill`, `.zip`, a skill folder, or `-` for a `.p1x` on stdin
        path: String,
        /// Enable it right away, for every agent or (with `=<agent,…>`) only for those
        #[arg(long, num_args = 0..=1, require_equals = true, value_delimiter = ',', value_name = "AGENT")]
        enable: Option<Vec<String>>,
        #[command(flatten)]
        flags: InstallFlags,
    },
    /// [experimental] Uninstall a skill into the trash (a bundled skill is hidden instead)
    Uninstall {
        name: String,
        /// Also trash its data/configuration and irreversibly delete declared secret slots (asks separately)
        #[arg(long)]
        purge: bool,
        /// Disable the enabled extensions that need it first, instead of refusing
        #[arg(long)]
        cascade: bool,
        /// Do not ask (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Restore a skill from the trash (disabled)
    Restore {
        #[arg(value_name = "TRASH_ID")]
        trash_id: String,
    },
    /// [experimental] Enable a skill, for every agent or only the listed ones (prints its capabilities first)
    Enable {
        name: String,
        /// Only for this agent (repeatable); every other configured agent has it blocked
        #[arg(long = "agent", value_name = "ID")]
        agents: Vec<String>,
        /// Acknowledge the capabilities without asking (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Disable a skill, everywhere or only for the listed agents
    Disable {
        name: String,
        /// Only for this agent (repeatable)
        #[arg(long = "agent", value_name = "ID")]
        agents: Vec<String>,
        /// Do not ask (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
}

/// `plur1bus plugin` (spec §10.1): modules and channels from packages.
#[derive(Subcommand, Debug)]
pub enum PluginCmd {
    /// [experimental] List the installed modules and channels: version, state, source, trust and overlays
    List {
        #[arg(long, value_enum)]
        kind: Option<PluginKind>,
        #[arg(long, value_enum)]
        state: Option<ExtState>,
    },
    /// [experimental] Show one module or channel: its package, trust, capabilities, files, dependents and trash entries
    Show { name: String },
    /// [experimental] Install a module, channel or MCP server; first-party packages activate for all agents
    ///
    /// Inspects the package first and prints the disclosure (see `skill install`). A module runs with the full
    /// authority of a harness process. A terminal asks once; with --yes the matching --allow-* flag acknowledges an
    /// unsigned, unknown-signer or downgrade package. For other trust tiers, `--enable` activates it in the same step;
    /// `--enable=bernd,anna` limits an MCP server to those agents. First-party installations always activate for all
    /// agents; a later enable can narrow them.
    Install {
        /// `.p1x`, or `-` for one on stdin
        path: String,
        /// Enable it right away, for every agent or (for MCP servers, with `=<agent,…>`) only for those
        #[arg(long, num_args = 0..=1, require_equals = true, value_delimiter = ',', value_name = "AGENT")]
        enable: Option<Vec<String>>,
        #[command(flatten)]
        flags: InstallFlags,
    },
    /// [experimental] Stop and uninstall a module or channel into the trash
    Uninstall {
        name: String,
        /// Also trash its data/configuration and irreversibly delete declared secret slots (asks separately)
        #[arg(long)]
        purge: bool,
        /// Disable the enabled modules that need it first, instead of refusing
        #[arg(long)]
        cascade: bool,
        /// Do not ask (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Restore a module or channel from the trash (disabled)
    Restore {
        #[arg(value_name = "TRASH_ID")]
        trash_id: String,
    },
    /// [experimental] Enable a plugin: MCP servers can be limited to selected agents
    Enable {
        name: String,
        /// Only for this agent (repeatable; MCP servers only)
        #[arg(long = "agent", value_name = "ID")]
        agents: Vec<String>,
        /// Acknowledge the capabilities without asking (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
    /// [experimental] Disable a plugin, or remove selected agents from an MCP server
    Disable {
        name: String,
        /// Only for this agent (repeatable; MCP servers only)
        #[arg(long = "agent", value_name = "ID")]
        agents: Vec<String>,
        /// Do not ask (required outside a terminal)
        #[arg(long)]
        yes: bool,
    },
}

/// `plur1bus ext`.
#[derive(Subcommand, Debug)]
pub enum ExtCmd {
    /// [experimental] Inspect a package (`.p1x`, skill folder, `.zip`, `.skill`, or `-`) and print the disclosure
    Inspect {
        /// `.p1x`, `.skill`, `.zip`, a skill folder, or `-` for a `.p1x` on stdin
        path: String,
    },
    /// [experimental] Build a `.p1x` from a directory holding p1x.template.json and payload/ (or a skill folder)
    ///
    /// Fills `files`, `scripts` and `created`, and writes the package deterministically. A directory with a SKILL.md
    /// and no template is normalised into an unsigned skill package. Needs no home. Signing is a separate step.
    Pack {
        dir: PathBuf,
        /// Where to write the package (default: ./<name>-<version>.p1x)
        #[arg(short = 'o', long = "output", value_name = "FILE")]
        output: Option<PathBuf>,
    },
    /// [experimental] Verify a `.p1x` without a home: layout, hashes, signature, manifest and compatibility
    ///
    /// Trusts only the pinned keys, checks no revocations and no installed names. Exit 2 with the reason when the
    /// package is refused.
    Verify { file: PathBuf },
    /// Package worker (internal: the supervisor's child for inspect and stage, X1-R2)
    #[command(name = "__worker", hide = true)]
    Worker {
        #[command(subcommand)]
        op: crate::ext::stage::WorkerArgs,
    },
}

#[derive(Subcommand, Debug)]
pub enum CoreCmd {
    /// [experimental] Run the core in the foreground (the supervisor's spawn target)
    ///
    /// With the Node engine (the default) this execs the core as it always did, but refuses to start (`E_CORE_UNAVAILABLE`, reason `engine-lock-held`) while a Rust engine still holds `run/engine.process.lock`. With `engine.implementation: "rust"` it stays as a wrapper: it starts `plur1bus-engine` (`PLUR1BUS_ENGINE_BIN`, else beside this executable) without waiting for it, then the core; it forwards SIGTERM and SIGHUP to the core (Ctrl-C reaches the core from the terminal, not the engine); when the core has ended it stops the engine (`engine.shutdown`, then SIGTERM, killed after 5 s) and exits with the core's exit code. A missing engine binary or an engine that ends early costs one line on stderr; the core keeps running and reports `engine-unavailable`, and nothing restarts the engine. The engine lives exactly as long as the core: a changed configuration reaches it at the next `core run`.
    Run,
    /// Inspect the already-connected pipe inherited as stdin, before Node sends any credentials.
    #[command(name = "__pipe-server-pid", hide = true)]
    PipeServerPid,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// Milestone tags a stub command's `about` names (gen-docs.mjs's cli.md intro; G1).
    const STUB_MILESTONES: &[&str] = &["M2", "M3", "M4", "M8"];

    fn collect_leaves(cmd: &clap::Command, prefix: &str, out: &mut Vec<(String, Option<String>)>) {
        let path = if prefix.is_empty() {
            cmd.get_name().to_string()
        } else {
            format!("{prefix} {}", cmd.get_name())
        };
        let children: Vec<&clap::Command> =
            cmd.get_subcommands().filter(|s| !s.is_hide_set()).collect();
        if children.is_empty() {
            out.push((path, cmd.get_about().map(|s| s.to_string())));
        } else {
            for c in children {
                collect_leaves(c, &path, out);
            }
        }
    }

    /// Every visible leaf command is either in `STABLE_COMMANDS`, a milestone stub (its `about`
    /// names the milestone that delivers it), or explicitly marked `[experimental]` (ADR-016 §4).
    #[test]
    fn leaf_commands_are_stable_or_marked_experimental() {
        let root = Cli::command();
        let mut leaves = Vec::new();
        for top in root.get_subcommands().filter(|s| !s.is_hide_set()) {
            collect_leaves(top, "", &mut leaves);
        }
        assert!(leaves.len() > 10, "sanity: expected many leaf commands");
        for (path, about) in leaves {
            let about = about.unwrap_or_default();
            let stable = STABLE_COMMANDS.contains(&path.as_str());
            let experimental = about.starts_with("[experimental]");
            let stub = STUB_MILESTONES.iter().any(|m| about.contains(m));
            assert!(
                stable || experimental || stub,
                "leaf `{path}` is neither stable, marked [experimental], nor a milestone stub (about: {about:?})"
            );
        }
    }

    #[test]
    fn help_uses_the_public_binary_name_even_when_argv_zero_has_an_exe_suffix() {
        for path in [vec![], vec!["1staid"], vec!["agent", "create"]] {
            let args: Vec<&str> = std::iter::once("plur1bus.exe")
                .chain(path.iter().copied())
                .chain(std::iter::once("--help"))
                .collect();
            let error = command().try_get_matches_from(args).unwrap_err();
            assert_eq!(error.kind(), clap::error::ErrorKind::DisplayHelp);
            let help = error.to_string();
            let usage = help
                .lines()
                .find(|line| line.starts_with("Usage:"))
                .unwrap();
            let public_name = std::iter::once("plur1bus")
                .chain(path.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(
                usage.starts_with(&format!("Usage: {public_name}")),
                "{usage}"
            );
            assert!(!help.contains("plur1bus.exe"), "{help}");
        }
    }

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("plur1bus").chain(args.iter().copied()))
            .unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    #[test]
    fn acp_accepts_chat_and_coding_profiles_and_refuses_unknown_values() {
        for profile in ["chat", "coding"] {
            assert!(
                Cli::try_parse_from(["plur1bus", "acp", "serve", "--profile", profile]).is_ok()
            );
        }
        assert!(
            Cli::try_parse_from(["plur1bus", "acp", "serve", "--profile", "automatic"]).is_err()
        );
    }

    #[test]
    fn session_and_chat_parse_their_flags() {
        match parse(&[
            "session",
            "list",
            "--kind",
            "card",
            "--archived",
            "any",
            "--search",
            "boiler",
            "--limit",
            "5",
        ])
        .cmd
        {
            Cmd::Session {
                sub:
                    SessionCmd::List {
                        kind,
                        archived,
                        search,
                        limit,
                        agent,
                        ..
                    },
            } => {
                assert_eq!(
                    (kind.as_deref(), archived.as_deref(), search.as_deref()),
                    (Some("card"), Some("any"), Some("boiler"))
                );
                assert_eq!((limit, agent), (Some(5), None));
            }
            other => panic!("{other:?}"),
        }
        match parse(&["acp", "serve", "--agent", "bernd"]).cmd {
            Cmd::Acp {
                sub: AcpCmd::Serve { agent, profile },
            } => assert_eq!(
                (agent.as_deref(), profile.as_str()),
                (Some("bernd"), "chat")
            ),
            other => panic!("{other:?}"),
        }
        match parse(&["mcp", "serve", "--agent", "bernd"]).cmd {
            Cmd::Mcp {
                sub: McpCmd::Serve { agent },
            } => assert_eq!(agent.as_deref(), Some("bernd")),
            other => panic!("{other:?}"),
        }
        match parse(&["session", "show", "ses_1"]).cmd {
            Cmd::Session {
                sub:
                    SessionCmd::Show {
                        id,
                        messages,
                        include_hidden,
                    },
            } => assert_eq!(
                (id.as_str(), messages, include_hidden),
                ("ses_1", 20, false)
            ),
            other => panic!("{other:?}"),
        }
        match parse(&["session", "show", "ses_1", "--include-hidden"]).cmd {
            Cmd::Session {
                sub: SessionCmd::Show { include_hidden, .. },
            } => assert!(include_hidden),
            other => panic!("{other:?}"),
        }
        match parse(&["chat", "--agent", "bernd", "--no-memory", "hello"]).cmd {
            Cmd::Chat(a) => {
                assert_eq!(
                    (
                        a.agent.as_deref(),
                        a.session,
                        a.no_memory,
                        a.message.as_deref()
                    ),
                    (Some("bernd"), None, true, Some("hello"))
                );
            }
            other => panic!("{other:?}"),
        }
        assert!(Cli::try_parse_from(["plur1bus", "session", "list", "--kind", "bogus"]).is_err());
        assert!(
            Cli::try_parse_from(["plur1bus", "session", "list", "--archived", "exclude"]).is_err()
        );
    }

    #[test]
    fn setup_update_repair_parse_their_flags() {
        match parse(&["setup"]).cmd {
            Cmd::Setup(a) => {
                assert!(!a.non_interactive && !a.accept_nc_licence && !a.no_service);
                assert_eq!(a.channel, "stable");
                assert_eq!((a.core_from, a.use_class, a.agent), (None, None, None));
            }
            other => panic!("{other:?}"),
        }
        match parse(&[
            "setup",
            "--non-interactive",
            "--accept-nc-licence",
            "--no-service",
            "--core-from",
            "/tmp/p1b A/core",
            "--channel",
            "beta",
            "--use-class",
            "research",
            "--agent",
            "bernd",
        ])
        .cmd
        {
            Cmd::Setup(a) => {
                assert!(a.non_interactive && a.accept_nc_licence && a.no_service);
                assert_eq!(a.core_from, Some(PathBuf::from("/tmp/p1b A/core")));
                assert_eq!(a.channel, "beta");
                assert_eq!(a.use_class.as_deref(), Some("research"));
                assert_eq!(a.agent.as_deref(), Some("bernd"));
            }
            other => panic!("{other:?}"),
        }
        assert!(Cli::try_parse_from(["plur1bus", "setup", "--use-class", "hobby"]).is_err());
        assert!(Cli::try_parse_from(["plur1bus", "setup", "--channel", "nightly"]).is_err());
        // HM2-R9: `--profile host|full`, absent by default (an existing home keeps its profile).
        for (args, want) in [
            (&["setup"][..], None),
            (&["setup", "--profile", "host"][..], Some("host")),
            (&["setup", "--profile", "full"][..], Some("full")),
        ] {
            match parse(args).cmd {
                Cmd::Setup(a) => assert_eq!(a.profile.as_deref(), want, "{args:?}"),
                other => panic!("{other:?}"),
            }
        }
        assert!(Cli::try_parse_from(["plur1bus", "setup", "--profile", "minimal"]).is_err());

        match parse(&["update"]).cmd {
            Cmd::Update(a) => assert!(!a.check && a.manifest.is_none() && a.channel.is_none()),
            other => panic!("{other:?}"),
        }
        match parse(&[
            "update",
            "--check",
            "--manifest",
            "https://example.invalid/stable.json",
            "--channel",
            "beta",
        ])
        .cmd
        {
            Cmd::Update(a) => {
                assert!(a.check);
                assert_eq!(
                    a.manifest.as_deref(),
                    Some("https://example.invalid/stable.json")
                );
                assert_eq!(a.channel.as_deref(), Some("beta"));
            }
            other => panic!("{other:?}"),
        }
        assert!(Cli::try_parse_from(["plur1bus", "update", "check"]).is_err());

        match parse(&[
            "1staid",
            "repair",
            "--yes",
            "--dry-run",
            "--only",
            "run.permissions.fix",
            "--only",
            "config.restore",
        ])
        .cmd
        {
            Cmd::FirstAid {
                sub: FirstAidCmd::Repair(a),
            } => {
                assert!(a.yes && a.dry_run);
                assert_eq!(a.only, ["run.permissions.fix", "config.restore"]);
            }
            other => panic!("{other:?}"),
        }
        match parse(&["1staid", "repair"]).cmd {
            Cmd::FirstAid {
                sub: FirstAidCmd::Repair(a),
            } => {
                assert!(!a.yes && !a.dry_run && a.only.is_empty());
            }
            other => panic!("{other:?}"),
        }
    }
}

#[derive(Subcommand, Debug)]
pub enum UserCmd {
    /// [experimental] List people and role presets
    List,
    /// [experimental] Assign a role preset (last Owner protected)
    Role {
        user: String,
        #[arg(value_parser=["owner","admin","operator","member","viewer"])]
        role: String,
    },
    /// One-time invitations through the existing identity pairing path
    Invite {
        #[command(subcommand)]
        sub: InviteCmd,
    },
    /// [experimental] List humans with their linked identities and the pairings still waiting
    Ls {
        /// Include revoked links
        #[arg(long)]
        all: bool,
    },
    /// [experimental] Create a human (an opaque id; prints it)
    Add { name: String },
    /// [experimental] One-time pairing codes: start, claim (what a channel adapter relays) and confirm
    Pair {
        #[command(subcommand)]
        sub: PairCmd,
    },
    /// [experimental] Link a channel identity to a human by hand, with no code (audited; never inferred)
    Link {
        /// The human's id (see `user ls`)
        human: String,
        #[arg(long)]
        channel: String,
        #[arg(long)]
        account: String,
        #[arg(long = "user-id")]
        user_id: String,
        /// A label for people to read; never matched on
        #[arg(long)]
        display_name: Option<String>,
    },
    /// [experimental] Revoke a link at once (the record stays for the audit trail)
    Unlink {
        /// The link's id (see `user ls`)
        link: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum PairCmd {
    /// [experimental] Mint a one-time code for a human on a channel (shown once, valid 10 minutes, single use)
    Start {
        /// The human's id (see `user ls`)
        human: String,
        #[arg(long)]
        channel: String,
    },
    /// [experimental] Present a code from a channel identity, as the channel adapter does; links nothing until confirmed
    Claim {
        code: String,
        #[arg(long)]
        channel: String,
        #[arg(long)]
        account: String,
        #[arg(long = "user-id")]
        user_id: String,
        #[arg(long)]
        display_name: Option<String>,
    },
    /// [experimental] Approve (or with --reject, decline) a claimed pairing: approving links the identity
    Confirm {
        pairing: String,
        #[arg(long)]
        reject: bool,
    },
}

#[derive(Args, Debug)]
pub struct ContainerInstallArgs {
    /// Signed release channel for the container image
    #[arg(long, value_parser = ["stable", "beta"], default_value = "stable")]
    pub channel: String,
    /// Select container distribution
    #[arg(long, required = true)]
    pub container: bool,
    #[command(flatten)]
    pub options: ContainerOptions,
    /// Apply without prompting (runtime download still requires separate consent)
    #[arg(long)]
    pub non_interactive: bool,
}
#[derive(Args, Debug, Default)]
pub struct ContainerOptions {
    /// Signed release manifest path or HTTPS URL (default: the channel feed); used when no image is supplied
    #[arg(long = "container-manifest")]
    pub manifest: Option<String>,
    /// Container runtime; automatic selection prefers Apple on macOS ARM
    #[arg(long, value_parser = ["auto", "apple", "docker"])]
    pub runtime: Option<String>,
    /// Image reference (production: registry/repository@sha256:digest)
    #[arg(long)]
    pub image: Option<String>,
    /// Load an offline OCI/Docker image archive
    #[arg(long)]
    pub image_from: Option<PathBuf>,
    /// Sidecar selection, repeatable: ID=bundled, ID=off, or ID=http(s)://HOST:PORT
    #[arg(long = "sidecar")]
    pub sidecars: Vec<String>,
    /// Display detection and installation plan without changes
    #[arg(long = "container-plan")]
    pub plan: bool,
    /// Consent to downloading the official runtime installer after viewing its licence
    #[arg(long)]
    pub accept_runtime_download: bool,
}
#[derive(Subcommand, Debug)]
pub enum ContainerCmd {
    /// [experimental] Diagnose runtime and show container stack status
    Status,
    /// [experimental] Start the configured stack and check its health
    Up,
    /// [experimental] Stop and remove owned containers, retain state volumes
    Down,
    /// [experimental] Stream one service's logs (JSON lines with --json)
    Logs {
        #[arg(default_value = "plur1bus-harness")]
        service: String,
    },
}
#[derive(Subcommand, Debug)]
pub enum RightsCmd {
    /// [experimental] List explicit agent rights
    Get { id: String },
    /// [experimental] Set use/manage, or none to revoke the explicit right
    Set {
        id: String,
        user: String,
        #[arg(value_parser=["use","manage","none"])]
        right: String,
    },
}
#[derive(Subcommand, Debug)]
pub enum InviteCmd {
    /// [experimental] Create a fixed-role pairing invitation; code is returned once
    Create {
        name: String,
        #[arg(long,value_parser=["admin","operator","member","viewer"])]
        role: String,
        #[arg(long)]
        channel: String,
        #[arg(long,default_value_t=60,value_parser=clap::value_parser!(u32).range(1..=60))]
        minutes: u32,
    },
    /// [experimental] List invitation metadata without codes
    List,
    /// [experimental] Revoke an unconfirmed invitation
    Revoke { id: String },
}
#[derive(Subcommand, Debug)]
pub enum BreakglassCmd {
    /// [experimental] Request a read-only access window for another person
    Request {
        user: String,
        #[arg(long)]
        reason: String,
        #[arg(long,default_value_t=15,value_parser=clap::value_parser!(u32).range(1..=60))]
        minutes: u32,
    },
    /// [experimental] List your live read-only grants
    List,
    /// [experimental] Revoke a grant
    Revoke { id: String },
    /// [experimental] Read notices affecting your own account
    Notices,
}
#[derive(Subcommand, Debug)]
pub enum PairingCmd {
    /// [experimental] Get QR byte payload for an existing pairing deep link; never mints a code
    Qr {
        #[arg(long)]
        link: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum DeviceCmd {
    /// [experimental] Issue a person-bound desktop attach code valid for ten minutes
    Pair {
        #[arg(long, value_parser = ["desktop"])]
        kind: String,
        /// Explicitly grant extension reading and management (Owner/Admin only)
        #[arg(long)]
        extensions: bool,
        /// Explicitly grant source import reading and management (Owner/Admin only)
        #[arg(long)]
        imports: bool,
    },
    /// [experimental] List your devices (Owner/Admin: all), including revoked devices
    List,
    /// [experimental] Revoke a device and close its connections immediately
    Revoke { id: String },
    /// [experimental] Rename a device you own
    Rename { id: String, name: String },
}

#[derive(Debug, Subcommand)]
pub enum VoiceCmd {
    /// [experimental] Read voice availability and session count
    Status,
    /// [experimental] Read or select a language and fast/quality profile
    Profile {
        #[command(subcommand)]
        sub: VoiceProfileCmd,
    },
    /// [experimental] Read or set the realtime profile and its eight feature budgets
    Features {
        #[command(subcommand)]
        sub: VoiceFeaturesCmd,
    },
    /// [experimental] Read, replace or clear a sparse per-agent voice override
    Override {
        #[command(subcommand)]
        sub: VoiceOverrideCmd,
    },
    /// [experimental] List models or install one after licence confirmation
    Models {
        #[command(subcommand)]
        sub: VoiceModelsCmd,
    },
}
#[derive(Debug, Subcommand)]
pub enum VoiceProfileCmd {
    /// [experimental] List languages and profile models
    List,
    /// [experimental] Read the selected language/profile
    Get {
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Select a language/profile, installing the verified model packages
    Set {
        #[arg(long, value_parser = ["de", "en"])]
        language: String,
        #[arg(long, value_parser = ["fast", "quality"])]
        profile: String,
        #[arg(long)]
        agent: Option<String>,
        /// [experimental] Confirm exactly MODEL_ID@LICENCE_ID; repeatable
        #[arg(long)]
        accept_licence: Vec<String>,
    },
}
#[derive(Debug, Subcommand)]
pub enum VoiceFeaturesCmd {
    /// [experimental] Read the effective realtime profile
    Get {
        #[arg(long)]
        agent: Option<String>,
    },
    /// [experimental] Set the realtime profile (JSON object: enabled, endpointingMs, speculative, ackSound, features)
    Set {
        #[arg(long)]
        value: String,
        #[arg(long)]
        agent: Option<String>,
    },
}
#[derive(Debug, Subcommand)]
pub enum VoiceOverrideCmd {
    /// [experimental] Read the agent override and effective profile
    Get { agent: String },
    /// [experimental] Replace the sparse agent override with a JSON object; absent keys inherit
    Set {
        agent: String,
        #[arg(long)]
        value: String,
    },
    /// [experimental] Clear the agent override
    Clear { agent: String },
}
#[derive(Debug, Subcommand)]
pub enum VoiceModelsCmd {
    /// [experimental] List model licences and installation state
    List,
    /// [experimental] Install a verified model package
    Install {
        model: String,
        /// [experimental] Explicitly accept this model's current licence (required for research-only/unconfirmed licences)
        #[arg(long)]
        license_accepted: bool,
    },
}
