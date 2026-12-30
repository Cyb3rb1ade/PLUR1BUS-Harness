//! The supervised engine process. Lifecycle and transport follow ADR-012 §10.
use clap::{Parser, Subcommand, ValueEnum};
use plur1bus_engine::rpc::{
    config, diagnostics,
    engine::ProcessEngine,
    host_client::RpcHost,
    layout::EngineLayout,
    lifeline::Lifeline,
    maintenance::ProcessMaintenance,
    platform, seams,
    server::{self, ServeError},
    snapshot::ProcessSnapshots,
};
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

#[derive(Parser)]
#[command(name="plur1bus-engine",version=plur1bus_engine::CRATE_VERSION,about="The PLUR1BUS memory engine process (started by the harness supervisor)",subcommand_required=true,arg_required_else_help=true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}
#[derive(Clone, Copy, ValueEnum)]
enum LifelineArg {
    Stdin,
}
#[derive(Subcommand)]
enum Command {
    /// Count memory rows without an owner in one existing physical Lance store.
    OwnerlessInventory {
        #[arg(long)]
        store: PathBuf,
    },
    /// Count the open reminders of a memory store tree that name no person and so come up nowhere.
    RemindersWithoutPerson {
        #[arg(long)]
        root: PathBuf,
    },
    /// Count the proposals that name no chat; they are held back once the origin check applies to changes.
    ProposalsWithoutChat {
        /// The configured store base, beside which the proposals lie.
        #[arg(long)]
        root: PathBuf,
    },
    /// Count where the cards of a store could be read once the origin check is applied. Reads only and
    /// prints numbers.
    OriginForecast {
        /// The configured store base, beside which the proposals and the deletion registries lie.
        #[arg(long)]
        root: PathBuf,
    },
    /// Move the copies of cards that dreams promoted into a workspace to the file of their person, where
    /// the origin check would not show the card in every chat. Without --apply it reads only and prints
    /// numbers.
    KnowledgeToPerson {
        /// The Harness home. Its agents say which workspaces there are.
        #[arg(long, required_unless_present = "root", conflicts_with = "root")]
        home: Option<PathBuf>,
        /// Only count, in the workspaces the cards of this store base name.
        #[arg(long)]
        root: Option<PathBuf>,
        /// Move them. The old files are kept below the store base.
        #[arg(long, conflicts_with = "root")]
        apply: bool,
    },
    /// Say whether Neo and the open captures can work on this store. Reads only and prints one line.
    #[command(hide = true)]
    NeoCheck {
        /// The configured store base.
        #[arg(long)]
        root: PathBuf,
        /// The Neo root, where it does not lie in the store base.
        #[arg(long)]
        neo: Option<PathBuf>,
    },
    /// Take over what a plugin store knows of deletions and private cards (called by the CLI, which
    /// holds the locks of the home); prints one JSON envelope line.
    #[command(hide = true)]
    ImportDeletions {
        /// The store of the Harness.
        #[arg(long)]
        root: PathBuf,
        /// The store the import read from.
        #[arg(long)]
        from: PathBuf,
        /// Write; otherwise only say what would be written.
        #[arg(long)]
        apply: bool,
        /// Go on although lines of the source cannot be read.
        #[arg(long)]
        skip_unreadable: bool,
    },
    /// Read-only check of a memory store tree; prints one JSON envelope line.
    VerifyStore {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        report: Option<PathBuf>,
        #[arg(long)]
        against: Option<PathBuf>,
        #[arg(long = "workspace")]
        workspaces: Vec<PathBuf>,
    },
    /// Show, set, clear, repair or check the workspace keys agents keep (called by the CLI, which
    /// holds the locks of the home); prints one JSON envelope line.
    #[command(hide = true)]
    WorkspaceKey {
        #[command(subcommand)]
        action: KeyAction,
        /// The Harness home (required).
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        /// Do what the plan with this revision says.
        #[arg(long, global = true, requires = "backup")]
        apply: Option<String>,
        /// A new directory for copies of the files that change.
        #[arg(long, global = true)]
        backup: Option<PathBuf>,
        /// Name the directories in the readable text.
        #[arg(long, global = true)]
        paths: bool,
    },
    /// Show, set or clear which bot an account name of a plugin stands for (called by the CLI, which
    /// holds the locks of the home); prints one JSON envelope line.
    #[command(hide = true)]
    ChatAccount {
        #[command(subcommand)]
        action: AccountAction,
        /// The Harness home (required).
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        /// Write; otherwise only say what would change.
        #[arg(long, global = true)]
        apply: bool,
    },
    /// Show, set or clear whose the persons of an old installation are, or count those nobody knows (called
    /// by the CLI, which holds the locks of the home and says on stdin who there is); prints one JSON
    /// envelope line.
    #[command(hide = true)]
    LinkedPerson {
        #[command(subcommand)]
        action: PersonAction,
        /// The Harness home (required).
        #[arg(long, global = true)]
        home: Option<PathBuf>,
        /// Write; otherwise only say what would change.
        #[arg(long, global = true)]
        apply: bool,
    },
    /// Serve the authenticated engine RPC endpoint for one Harness home.
    #[command(hide = true)]
    Serve {
        #[arg(long)]
        home: PathBuf,
        #[arg(long)]
        lifeline: Option<LifelineArg>,
        #[arg(long)]
        instance: Option<uuid::Uuid>,
        #[arg(long, hide = true)]
        test_internals: Option<String>,
    },
}

fn now_ms() -> Result<i64, (u8, String)> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .ok_or_else(|| (2, "the clock is not set".to_owned()))
}

#[derive(Subcommand)]
enum AccountAction {
    /// Say which names the store has and what they stand for.
    Show,
    /// Let a name stand for a bot.
    Set {
        #[arg(long)]
        name: String,
        #[arg(long)]
        bot: String,
    },
    /// Take one name back, or all.
    Clear {
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Subcommand)]
enum PersonAction {
    /// Say who is in the store and whose each is.
    Show,
    /// Say whose one is, or assign everybody whom an identity proves.
    Set {
        #[arg(long)]
        former: Option<String>,
        #[arg(long)]
        person: Option<String>,
    },
    /// Take one back, or all.
    Clear {
        #[arg(long)]
        former: Option<String>,
    },
    /// Count those nobody knows. Nothing is read from stdin.
    Check,
}

#[derive(Subcommand)]
enum KeyAction {
    /// Say what is fixed and what the store holds.
    Show {
        #[arg(long)]
        agent: Option<String>,
    },
    /// Let an agent keep a key found in the store.
    Set {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        key: String,
        #[arg(long = "share-with")]
        share_with: Vec<String>,
    },
    /// Take the key of an agent back.
    Clear {
        #[arg(long)]
        agent: String,
    },
    /// Bring the key file and the notes in line again.
    Repair {
        #[arg(long)]
        from: Option<KeySource>,
    },
    /// Say in what state the keys are, without a look at the cards.
    Check,
}

#[derive(Clone, Copy, ValueEnum)]
enum KeySource {
    File,
    Notes,
}

fn run(command: Command) -> Result<(), (u8, String)> {
    let (home, lifeline, instance, test_internals) = match command {
        Command::Serve {
            home,
            lifeline,
            instance,
            test_internals,
        } => (home, lifeline, instance, test_internals),
        Command::VerifyStore { .. }
        | Command::WorkspaceKey { .. }
        | Command::ImportDeletions { .. }
        | Command::LinkedPerson { .. }
        | Command::ChatAccount { .. } => return Err((2, "handled before".into())),
        Command::RemindersWithoutPerson { root } => {
            let count = plur1bus_engine::jobs::stranded_reminders(&root)
                .map_err(|error| (2, error.to_string()))?;
            writeln!(
                io::stdout().lock(),
                "{}",
                serde_json::json!({"remindersWithoutPerson":count})
            )
            .map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
        Command::ProposalsWithoutChat { root } => {
            let (pending, resolved) = root
                .canonicalize()
                .map_err(|error| (2, error.to_string()))
                .and_then(|root| {
                    plur1bus_engine::ops::proposals_without_chat(&root)
                        .map_err(|error| (2, error.to_string()))
                })?;
            writeln!(
                io::stdout().lock(),
                "{}",
                serde_json::json!({"pending":pending,"resolved":resolved})
            )
            .map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
        Command::NeoCheck { root, neo } => {
            let root = root
                .canonicalize()
                .map_err(|error| (2, error.to_string()))?;
            let neo = neo.unwrap_or_else(|| root.join("_neo"));
            let state = plur1bus_engine::neo::check::check(&root, &neo, now_ms()?)
                .map_err(|error| (2, error.to_string()))?;
            writeln!(io::stdout().lock(), "{state}").map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
        Command::KnowledgeToPerson { home, root, apply } => {
            use plur1bus_engine::ops::{knowledge_to_person, knowledge_to_person_forecast};
            let numbers = match (home, root) {
                (Some(home), _) => knowledge_to_person(&home, now_ms()?, apply),
                (None, Some(root)) => knowledge_to_person_forecast(&root, now_ms()?)
                    .map_err(|error| error.to_string()),
                (None, None) => Err("--home or --root is required".to_owned()),
            }
            .map_err(|error| (2, error))?;
            writeln!(io::stdout().lock(), "{numbers}").map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
        Command::OriginForecast { root } => {
            let numbers = plur1bus_engine::recall::origin::forecast(&root, now_ms()?)
                .map_err(|error| (2, error.to_string()))?;
            writeln!(io::stdout().lock(), "{numbers}").map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
        Command::OwnerlessInventory { store } => {
            use plur1bus_engine::store::{OpenMode, Store};
            let store = Store::open(&store, OpenMode::ReadOnly, None)
                .map_err(|error| (2, error.to_string()))?;
            let rows = store
                .count_ownerless_rows()
                .map_err(|error| (2, error.to_string()))?;
            writeln!(
                io::stdout().lock(),
                "{}",
                serde_json::json!({"ownerlessRows":rows})
            )
            .map_err(|error| (2, error.to_string()))?;
            return Ok(());
        }
    };
    // From here on the process serves: a panic is reported by category, never with its text.
    diagnostics::install_panic_hook();
    let allow = std::env::var_os("PLUR1BUS_ALLOW_TEST_INTERNALS").as_deref()
        == Some(std::ffi::OsStr::new("1"));
    let seam = if let Some(variant) = test_internals {
        seams::parse(&variant, allow).map(Some)
    } else {
        seams::from_env()
    }
    .map_err(|e| (2, e.to_string()))?;
    let fixture_clock =
        seams::fixture_clock(std::env::var_os("PLUR1BUS_TEST_CLOCK_MS").as_deref(), seam)
            .map_err(|e| (2, e.to_string()))?;
    let mut layout = EngineLayout::new(
        &home,
        instance.unwrap_or_else(uuid::Uuid::new_v4).to_string(),
    )
    .map_err(|_| (2, "engine home is unavailable or untrusted".into()))?;
    let (config, grace) = config::load(&layout.home).map_err(|e| (2, e.to_string()))?;
    layout.grace = grace;
    let host = Arc::new(
        RpcHost::new_at(
            layout.home.clone(),
            layout.core_address.clone(),
            layout.token().to_owned(),
            config,
        )
        .with_platform(platform::capabilities())
        .with_fixture_clock(fixture_clock),
    );
    let completions = host.clone();
    let complete: Arc<plur1bus_engine::jobs::llm::CompleteFor> =
        Arc::new(move |agent, params, cancel| completions.complete_for(agent, params, cancel));
    let engine = ProcessEngine::with_job_completion(host.clone(), seam, &complete)
        .map_err(|e| (2, e.to_string()))?;
    let engine = Arc::new(if fixture_clock.is_some() {
        engine.with_fixture_tombstone_ids()
    } else {
        engine
    });
    let weak_engine = Arc::downgrade(&engine);
    host.set_egress_invalidator(Arc::new(move || {
        if let Some(engine) = weak_engine.upgrade() {
            engine.invalidate_egress();
        }
    }));
    // RE-D170: the snapshot port reuses this engine's namespace routes and mutation gate.
    let snapshots = Arc::new(ProcessSnapshots::with_seam(
        host.clone(),
        engine.snapshot_routes(),
        seam,
    ));
    // The trusted supervisor/spawner owns process-group isolation. A hand start
    // stays in its terminal's foreground group so Ctrl-C and stdin keep working.
    server::serve_process(
        engine,
        &layout,
        if lifeline.is_some() {
            Lifeline::Stdin
        } else {
            Lifeline::None
        },
        Arc::new(ProcessMaintenance::with_seam(host.clone(), seam)),
        snapshots,
        host,
    )
    .map_err(|e| {
        let code = if matches!(e, ServeError::Locked) {
            3
        } else {
            2
        };
        (code, e.to_string())
    })
}

/// The envelope shape of the importer (`ok`, `value`, `human`, `exit`), which the CLI forwards.
fn verify_store(request: &plur1bus_engine::verify::Request) -> ExitCode {
    // A panic message of the storage library may quote a damaged file.
    std::panic::set_hook(Box::new(|_| {}));
    let (envelope, exit) = match plur1bus_engine::verify::verify(request) {
        Ok(outcome) => (
            serde_json::json!({"ok":true, "schema":plur1bus_engine::verify::SCHEMA,
                "value":outcome.value, "human":outcome.human, "exit":outcome.exit}),
            outcome.exit,
        ),
        Err(failure) => {
            let exit = if failure.error() == "E_INVALID_PARAMS" {
                2
            } else {
                1
            };
            (
                serde_json::json!({"ok":false, "error":failure.error(), "reason":failure.reason(),
                    "message":failure.message(), "exit":exit}),
                exit,
            )
        }
    };
    if writeln!(io::stdout().lock(), "{envelope}").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(exit)
}

/// The same envelope for the deletions.
fn import_deletions(request: &plur1bus_engine::ops::import_deletions::Request) -> ExitCode {
    use plur1bus_engine::ops::import_deletions::{run, SCHEMA};
    std::panic::set_hook(Box::new(|_| {}));
    let (envelope, exit) = match run(request) {
        Ok(outcome) => (
            serde_json::json!({"ok":true, "schema":SCHEMA, "value":outcome.value,
                "human":outcome.human, "exit":0}),
            0,
        ),
        Err(failure) => (
            serde_json::json!({"ok":false, "error":failure.error, "reason":failure.reason,
                "message":failure.message, "exit":1}),
            1,
        ),
    };
    if writeln!(io::stdout().lock(), "{envelope}").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(exit)
}

/// The same envelope for the account names.
fn chat_account(request: &plur1bus_engine::ops::chat_accounts::Request) -> ExitCode {
    use plur1bus_engine::ops::chat_accounts::{run, SCHEMA};
    std::panic::set_hook(Box::new(|_| {}));
    let (envelope, exit) = match run(request) {
        Ok(outcome) => (
            serde_json::json!({"ok":true, "schema":SCHEMA, "value":outcome.value,
                "human":outcome.human, "exit":0}),
            0,
        ),
        Err(failure) => (
            serde_json::json!({"ok":false, "error":failure.error, "reason":failure.reason,
                "message":failure.message, "exit":1}),
            1,
        ),
    };
    if writeln!(io::stdout().lock(), "{envelope}").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(exit)
}

/// The same envelope for the persons of an old installation.
fn linked_person(action: PersonAction, home: PathBuf, apply: bool, now_ms: i64) -> ExitCode {
    use plur1bus_engine::ops::linked_persons::{run, Action, Open, People, Request, SCHEMA};
    std::panic::set_hook(Box::new(|_| {}));
    let action = match action {
        PersonAction::Show => Action::Show,
        PersonAction::Set { former, person } => Action::Set { former, person },
        PersonAction::Clear { former } => Action::Clear { former },
        PersonAction::Check => {
            let envelope = match Open::count_in(&home) {
                Ok(open) => serde_json::json!({"ok":true, "value":open}),
                Err(failure) => serde_json::json!({"ok":false, "reason":failure.reason}),
            };
            let written = writeln!(io::stdout().lock(), "{envelope}");
            return ExitCode::from(u8::from(written.is_err()));
        }
    };
    const MOST: u64 = 16 * 1024 * 1024;
    let mut text = String::new();
    let people = io::Read::read_to_string(&mut io::Read::take(io::stdin().lock(), MOST), &mut text)
        .ok()
        .and_then(|_| serde_json::from_str::<People>(&text).ok());
    let Some(people) = people else {
        let _ = writeln!(
            io::stderr().lock(),
            "plur1bus-engine: stdin does not say who there is"
        );
        return ExitCode::from(2);
    };
    let (envelope, exit) = match run(&Request {
        home,
        action,
        people,
        apply,
        now_ms,
    }) {
        Ok(outcome) => (
            serde_json::json!({"ok":true, "schema":SCHEMA, "value":outcome.value,
                "human":outcome.human, "exit":0}),
            0,
        ),
        Err(failure) => (
            serde_json::json!({"ok":false, "error":failure.error, "reason":failure.reason,
                "message":failure.message, "exit":1}),
            1,
        ),
    };
    if writeln!(io::stdout().lock(), "{envelope}").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(exit)
}

/// The same envelope for the workspace keys.
fn workspace_key(request: &plur1bus_engine::workspace_key::Request) -> ExitCode {
    std::panic::set_hook(Box::new(|_| {}));
    let (envelope, exit) = match plur1bus_engine::workspace_key::run(request) {
        Ok(outcome) => (
            serde_json::json!({"ok":true, "schema":outcome.schema, "value":outcome.value,
                "human":outcome.human, "exit":0}),
            0,
        ),
        Err(failure) => (
            serde_json::json!({"ok":false, "error":failure.error, "reason":failure.reason,
                "message":failure.message, "exit":1}),
            1,
        ),
    };
    if writeln!(io::stdout().lock(), "{envelope}").is_err() {
        return ExitCode::from(1);
    }
    ExitCode::from(exit)
}

fn main() -> ExitCode {
    let command = match Cli::parse().command {
        Command::VerifyStore {
            root,
            report,
            against,
            workspaces,
        } => {
            return verify_store(&plur1bus_engine::verify::Request {
                root,
                report,
                against,
                workspaces,
            })
        }
        Command::ImportDeletions {
            root,
            from,
            apply,
            skip_unreadable,
        } => {
            let now_ms = match now_ms() {
                Ok(now) => now,
                Err((code, text)) => {
                    let _ = writeln!(io::stderr().lock(), "plur1bus-engine: {text}");
                    return ExitCode::from(code);
                }
            };
            return import_deletions(&plur1bus_engine::ops::import_deletions::Request {
                root,
                from,
                apply,
                skip_unreadable,
                now_ms,
            });
        }
        Command::ChatAccount {
            action,
            home,
            apply,
        } => {
            use plur1bus_engine::ops::chat_accounts::{Action, Request};
            let action = match action {
                AccountAction::Show => Action::Show,
                AccountAction::Set { name, bot } => Action::Set { name, bot },
                AccountAction::Clear { name } => Action::Clear { name },
            };
            let now = now_ms();
            let (Some(home), Ok(now_ms)) = (home, now) else {
                let _ = writeln!(
                    io::stderr().lock(),
                    "plur1bus-engine: --home is missing, or the clock is not set"
                );
                return ExitCode::from(2);
            };
            return chat_account(&Request {
                home,
                action,
                apply,
                now_ms,
            });
        }
        Command::LinkedPerson {
            action,
            home,
            apply,
        } => {
            let (Some(home), Ok(now_ms)) = (home, now_ms()) else {
                let _ = writeln!(
                    io::stderr().lock(),
                    "plur1bus-engine: --home is missing, or the clock is not set"
                );
                return ExitCode::from(2);
            };
            return linked_person(action, home, apply, now_ms);
        }
        Command::WorkspaceKey {
            action,
            home,
            apply,
            backup,
            paths,
        } => {
            use plur1bus_engine::workspace_key::{Action, Apply, Believe, Request};
            let action = match action {
                KeyAction::Show { agent } => Action::Show { agent },
                KeyAction::Set {
                    agent,
                    key,
                    share_with,
                } => Action::Set {
                    agent,
                    key,
                    share_with,
                },
                KeyAction::Clear { agent } => Action::Clear { agent },
                KeyAction::Repair { from } => Action::Repair {
                    from: from.map(|from| match from {
                        KeySource::File => Believe::File,
                        KeySource::Notes => Believe::Notes,
                    }),
                },
                KeyAction::Check => Action::Check,
            };
            let Some(home) = home else {
                let _ = writeln!(io::stderr().lock(), "plur1bus-engine: --home is missing");
                return ExitCode::from(2);
            };
            let apply = apply
                .zip(backup)
                .map(|(revision, backup)| Apply { revision, backup });
            return workspace_key(&Request {
                home,
                action,
                apply,
                paths,
            });
        }
        command => command,
    };
    match run(command) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, message)) => {
            // A refused start may have queued records; give them a short, bounded time.
            if diagnostics::initialized() {
                diagnostics::flush(std::time::Duration::from_millis(25));
            }
            // An initialized diagnostic writer may be blocked on stderr after
            // the shutdown deadline. Early startup refusals retain the human
            // fallback; runtime failures already have structured diagnostics.
            if !diagnostics::initialized() {
                let _ = writeln!(io::stderr().lock(), "plur1bus-engine: {message}");
            }
            ExitCode::from(code)
        }
    }
}
