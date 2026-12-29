//! The command manifest.
//!
//! Each domain module under `api/` declares its commands once, in one
//! [`commands!`] block. The block expands to:
//!
//! - the `#[tauri::command]` functions, each `async` and returning
//!   `Result<T, AppError>`;
//! - `NAMES` and `invoke`, the module's slice of the app's invoke handler
//!   (`api::invoke` dispatches on the command name);
//! - `specs()`, one [`CommandSpec`] per command: its arguments and result as
//!   ts-rs types, its doc comment and the engine facade methods it reaches.
//!
//! A block that starts with `#![cfg(..)]` compiles its functions and
//! registers them only under that condition; its specs are always there.
//!
//! `codegen` turns the specs into `apps/desktop/src/api/generated/commands.ts`,
//! so the TypeScript signature of every command comes from its Rust one, and
//! `coverage` checks the facade claims against the engine's sources.
//!
//! ```ignore
//! commands! {
//!     /// Balance buckets of one wallet known so far; `null` before its state is first read.
//!     #[facade("NetworkSession::balances")]
//!     fn balance(state, wallet_id: String) -> Option<Balances> {
//!         let id = parse_wallet_id(&wallet_id)?;
//!         Ok(state.session().await?.balances(&id)?.map(Balances::from))
//!     }
//! }
//! ```
//!
//! The first parameter names the `State<AppState>` binding; the others are
//! the IPC arguments, which the renderer passes in camelCase. Every command
//! is async: Tauri runs sync commands on the main thread, and no engine call
//! may block it. Its body runs boxed, so the future Tauri's handler builds on
//! the main thread is a few words, not the engine's state machine (#2094).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use ts_rs::{Config, TS, TypeVisitor};

/// One command as the code generator and the coverage check see it.
pub struct CommandSpec {
    /// The IPC name (snake_case, as `invoke` sends it).
    pub name: &'static str,
    /// The Rust doc comment, one line per `///` line.
    pub docs: &'static [&'static str],
    /// Engine facade methods the command reaches, as `Type::method`.
    pub facade: &'static [&'static str],
    pub args: Vec<(&'static str, TypeSpec)>,
    /// The `Ok` type; every command rejects with `AppError`.
    pub ret: TypeSpec,
}

/// A Rust type crossing the IPC boundary, seen through ts-rs.
#[derive(Clone, Copy)]
pub struct TypeSpec {
    name: fn(&Config) -> String,
    export: fn(&Config, &mut Exports) -> Result<(), String>,
}

/// TypeScript identifier → file (relative to the generated directory) of
/// every named type a signature mentions.
pub type Imports = BTreeMap<String, PathBuf>;

/// What an export run has written so far.
#[derive(Default)]
pub struct Exports {
    /// The names signatures mention (`commands.ts` imports them).
    pub imports: Imports,
    /// Every named type reached, by output file, with its declaration and
    /// Rust name: ts-rs writes one file per TypeScript name, so two Rust
    /// types of one name would overwrite each other silently. (Distinct
    /// types may share a file when they declare the same thing, as ts-rs's
    /// `serde_json::Value` shadow does.)
    pub files: HashMap<PathBuf, (String, &'static str)>,
}

impl TypeSpec {
    pub fn of<T: TS + 'static>() -> Self {
        TypeSpec {
            name: T::name,
            export: export_with_imports::<T>,
        }
    }

    /// The type as written in a TypeScript signature (`Balances | null`).
    pub fn ts_name(&self, cfg: &Config) -> String {
        (self.name)(cfg)
    }

    /// Writes the type's declaration and its dependencies' into the
    /// config's directory, and records the names a signature must import.
    /// Fails when another Rust type already took one of the files.
    pub fn export(&self, cfg: &Config, exports: &mut Exports) -> Result<(), String> {
        (self.export)(cfg, exports)
    }
}

/// Exports `T` (and, through its generic arguments, the `X` of `Option<X>`
/// and `Vec<X>`) with all dependencies.
fn export_with_imports<T: TS + 'static>(cfg: &Config, exports: &mut Exports) -> Result<(), String> {
    struct Visit<'a> {
        cfg: &'a Config,
        exports: &'a mut Exports,
        /// Named types are recorded in `imports` only at the signature's level.
        top: bool,
        result: Result<(), String>,
    }
    impl TypeVisitor for Visit<'_> {
        fn visit<U: TS + 'static + ?Sized>(&mut self) {
            let Some(path) = U::output_path() else {
                // A wrapper (`Option`, `Vec`, `Box`): its arguments are what is named.
                U::visit_generics(self);
                return;
            };
            if self.top {
                self.exports
                    .imports
                    .insert(U::ident(self.cfg), path.clone());
            }
            let decl = U::decl(self.cfg);
            let rust = std::any::type_name::<U>();
            match self.exports.files.get(&path) {
                Some((seen, _)) if *seen == decl => return,
                Some((_, other)) => {
                    if self.result.is_ok() {
                        self.result =
                            Err(format!("{rust} and {other} are both {}", path.display()));
                    }
                    return;
                }
                None => {
                    self.exports.files.insert(path, (decl, rust));
                }
            }
            if self.result.is_ok() {
                self.result = U::export(self.cfg).map_err(|e| e.to_string());
            }
            let top = std::mem::replace(&mut self.top, false);
            U::visit_dependencies(self);
            self.top = top;
        }
    }
    let mut visit = Visit {
        cfg,
        exports,
        top: true,
        result: Ok(()),
    };
    visit.visit::<T>();
    visit.result
}

/// The size of what `f` returns.
#[cfg(test)]
pub(crate) fn output_size<A, R>(_: impl FnOnce(A) -> R) -> usize {
    std::mem::size_of::<R>()
}

/// See the module documentation.
/// How long a command's same refusal goes unlogged again: the renderer
/// polls some reads every few seconds while they fail.
pub(crate) const FAILURE_LOG_EVERY: std::time::Duration = std::time::Duration::from_secs(600);

/// Whether a failure of `command` with `code` at `now` is logged: the first,
/// one with another code, or one [`FAILURE_LOG_EVERY`] after the last logged.
pub(crate) fn failure_is_news(
    last: &mut std::collections::HashMap<&'static str, (&'static str, std::time::Instant)>,
    command: &'static str,
    code: &'static str,
    now: std::time::Instant,
) -> bool {
    let news = last
        .get(command)
        .is_none_or(|(logged, at)| *logged != code || now.duration_since(*at) >= FAILURE_LOG_EVERY);
    if news {
        last.insert(command, (code, now));
    }
    news
}

/// Whether a refusal of `command` with `code` says that a payment was being
/// written or approved, not that something failed: a form's answers while it is
/// filled in, and a passphrase mistyped or a prompt closed. What the form then
/// sends has a command of its own.
pub(crate) fn is_a_forms_answer(command: &str, code: &str) -> bool {
    const TRY_AGAIN: [&str; 10] = [
        "biometric",
        "cancelled",
        "limit_exceeded",
        "locked",
        "required",
        "stale",
        "throttled",
        "timeout",
        "wait",
        "wrong",
    ];
    if command.starts_with("authorize") {
        return TRY_AGAIN.iter().any(|w| code.contains(w));
    }
    const FORM: [&str; 4] = [
        "coin_selection_summary",
        "dashpay_tip_addresses",
        "resolve_user",
        "search_users",
    ];
    const PARTS: [&str; 7] = [
        "classify", "estimate", "max", "most", "parse", "preview", "quote",
    ];
    FORM.contains(&command)
        || command.starts_with("draft_set_")
        || command.split('_').any(|part| PARTS.contains(&part))
}

/// Logs that `command` was refused with `code`, for the log file: never
/// the message, which may quote what the user typed. Not what a form was
/// answered, nor what a locked wallet refuses ([`crate::locked`]): that never
/// ran, and its name says what the user was at.
pub(crate) fn log_failure(command: &'static str, e: &crate::error::AppError) {
    let code = e.code.as_str();
    if is_a_forms_answer(command, code) || matches!(e.data, Some(crate::error::ErrorData::LockGate))
    {
        return;
    }
    static LAST: std::sync::Mutex<
        Option<std::collections::HashMap<&'static str, (&'static str, std::time::Instant)>>,
    > = std::sync::Mutex::new(None);
    let news = failure_is_news(
        LAST.lock()
            .unwrap_or_else(|e| e.into_inner())
            .get_or_insert_default(),
        command,
        code,
        std::time::Instant::now(),
    );
    if news {
        tracing::info!(command, code, "command failed");
    }
}

macro_rules! commands {
    // `#![cfg(..)]` first in the block compiles the functions and registers
    // them only under that condition (the self-test's, E0-13 D17). The specs
    // stay, so the generated bindings are the same in every build.
    (#![cfg($cfg:meta)] $($commands:tt)*) => {
        $crate::ipc::commands!(@cfg($cfg) $($commands)*);
    };
    (@cfg($cfg:meta) $(
        $(#[doc = $doc:literal])*
        #[facade($($facade:literal),* $(,)?)]
        fn $name:ident($state:ident $(, $arg:ident : $ty:ty)* $(,)?) -> $ret:ty $body:block
    )*) => {
        $(
            $(#[doc = $doc])*
            #[cfg($cfg)]
            #[tauri::command]
            // The state handle counts too: a command of seven arguments has eight.
            #[allow(clippy::too_many_arguments)]
            pub async fn $name(
                $state: ::tauri::State<'_, $crate::state::AppState>,
                $($arg: $ty),*
            ) -> ::std::result::Result<$ret, $crate::error::AppError> {
                #[allow(clippy::too_many_arguments)]
                async fn command_body(
                    $state: ::tauri::State<'_, $crate::state::AppState>,
                    $($arg: $ty),*
                ) -> ::std::result::Result<$ret, $crate::error::AppError> {
                    let _ = &$state;
                    $body
                }
                // On the heap: Tauri's handler builds this future and moves
                // it into the async runtime on the thread that received the
                // request, Windows' 1 MiB main thread (#2094).
                let app: &$crate::state::AppState = $state.inner();
                let body = command_body($state, $($arg),*);
                let result =
                    ::std::boxed::Box::pin($crate::locked::run(app, stringify!($name), body)).await;
                // For the log file: which command was refused and its code.
                // Never the message, which may quote what the user typed.
                if let Err(e) = &result {
                    $crate::ipc::log_failure(stringify!($name), e);
                }
                result
            }
        )*

        /// The commands this module declares.
        pub(crate) const NAMES: &[&str] = &[$(stringify!($name)),*];

        /// The size of each command's future, which Tauri's handler builds
        /// and moves on the thread that received the request.
        #[cfg(all(test, $cfg))]
        pub(crate) fn future_sizes() -> Vec<(&'static str, usize)> {
            vec![$((
                stringify!($name),
                $crate::ipc::output_size(
                    |($state, $($arg,)*): (
                        ::tauri::State<'static, $crate::state::AppState>,
                        $($ty,)*
                    )| $name($state, $($arg),*),
                ),
            )),*]
        }

        /// Without the condition no command is compiled.
        #[cfg(all(test, not($cfg)))]
        pub(crate) fn future_sizes() -> Vec<(&'static str, usize)> {
            Vec::new()
        }

        /// Runs one of [`NAMES`]; `false` for any other command.
        #[cfg($cfg)]
        pub(crate) fn invoke<R: ::tauri::Runtime>(invoke: ::tauri::ipc::Invoke<R>) -> bool {
            let handler: fn(::tauri::ipc::Invoke<R>) -> bool =
                ::tauri::generate_handler![$($name),*];
            handler(invoke)
        }

        /// Without the condition none of [`NAMES`] is registered: `false`,
        /// Tauri's "command not found".
        #[cfg(not($cfg))]
        pub(crate) fn invoke<R: ::tauri::Runtime>(_: ::tauri::ipc::Invoke<R>) -> bool {
            false
        }

        /// What `codegen` and `coverage` read.
        pub(crate) fn specs() -> Vec<$crate::ipc::CommandSpec> {
            vec![$(
                $crate::ipc::CommandSpec {
                    name: stringify!($name),
                    docs: &[$($doc),*],
                    facade: &[$($facade),*],
                    args: vec![$((stringify!($arg), $crate::ipc::TypeSpec::of::<$ty>())),*],
                    ret: $crate::ipc::TypeSpec::of::<$ret>(),
                }
            ),*]
        }
    };
    ($($commands:tt)*) => {
        $crate::ipc::commands!(@cfg(all()) $($commands)*);
    };
}

pub(crate) use commands;
