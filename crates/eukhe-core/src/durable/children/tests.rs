//! `eukhe.children` over a fake [`RlmSubagentHost`]: spawn to report,
//! exactly one report across a reopen, delete, collect, and the depth limit.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eukhe_ai::models::{create_models, CreateModelsOptions, Models};
use eukhe_ai::providers::faux::{
    faux_assistant_message, faux_provider, faux_tool_call, FauxAssistantMessageOptions,
    FauxProviderHandle, FauxResponseStep, RegisterFauxProviderOptions,
};
use eukhe_ai::typebox::{TSchema, Type};
use eukhe_chord::context::{Context, BACKGROUND_CONTEXT};
use eukhe_durable::errors::StorageError;
use eukhe_durable::harness::define::{define_extension, define_tool};
use eukhe_durable::harness::registry::create_registry;
use eukhe_durable::harness::types::{
    AgentChange, Clock, ConversationAbortOptions, Extension, FieldChange, HarnessOptions,
    InputSubmissionDraft, ModelRef, ToolExecutionResult, ToolRegistration,
};
use eukhe_durable::harness::{Conversation, ConversationEntryQuery, Harness, RootOptions};
use eukhe_durable::session::SessionError;
use eukhe_durable::storage::MemoryStorage;
use eukhe_durable::types::{
    AnyTaskRecord, ConversationId, ConversationQuery, ConversationRecord, Cursor, DocumentAddress,
    DocumentId, DocumentPoint, DocumentQuery, DocumentRecord, EntryId, EntryQuery, EntryRecord,
    Page, Seq, Storage, StorageWrite, StoredDocument, StoredEntry, SubmissionId, SubmissionQuery,
    SubmissionRecord, SubmissionStatus, TaskId, TaskOutcome, TaskQuery, TaskState,
    ROOT_CONVERSATION_ID,
};
use eukhe_types::pi_ai::{
    JsonObject, Message, StopReason, TextContent, Usage, UsageCost, UserContent, UserContentBlock,
};
use futures::future::BoxFuture;
use futures::FutureExt;
use serde_json::{json, Value};

mod budget;
mod report_delivery;
mod silent;
mod tree;
mod watch;
mod work_list;
mod worker;
mod workspace;

use super::registry::{read_children, ChildRow, ChildStatus, CHILD_USAGE_KEY};
use super::task::{report_request_id, CHILD_TASK_KIND};
use super::work_list::{ItemAccount, ItemMark};
use super::{
    mark_child_replied, Children, ChildrenConfig, RlmChildCancelRequest, RlmChildCommandRequest,
    RlmChildDeleteRequest, RlmChildHandbackRequest, RlmChildListing, RlmChildObservation,
    RlmChildPauseRequest, RlmChildPromptRequest, RlmChildRunState, RlmChildSession,
    RlmChildSpawnRequest, RlmChildVerdict, RlmChildWaitRequest, RlmHostFuture, RlmRenameRequest,
    RlmRenameTarget, RlmSubagentHost, RunPause,
};
use super::{HandbackChecks, RlmChildCheckRequest, RlmChildHandback};
use crate::child_workspace::{CheckRun, ScopedHandback};
use crate::durable::budget::BudgetGate;
use crate::durable::deps::{
    HarnessCell, HostCall, HostRequestRegistry, SessionClosing, SessionShape,
};
use crate::durable::observe::rlm_usage::{
    apply_child_usage_attributions, entry_assistant_usage, ChildUsageAttributionData,
    CHILD_USAGE_ATTRIBUTED_KIND,
};
use crate::durable::settings::EukheSettings;
use eukhe_bend::rules::agent_tree::Patch;
use report_delivery::{spawn_collect_hold_tool, HeldSpawn};

const PARENT_SESSION_ID: &str = "parent-session";
const PROMPT: &str = "Investigate the flaky test";

fn cx() -> &'static Context {
    &BACKGROUND_CONTEXT
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// Fake host
// ---------------------------------------------------------------------------

#[derive(Default)]
struct FakeState {
    spawns: Vec<RlmChildSpawnRequest>,
    prompts: Vec<RlmChildPromptRequest>,
    /// Cancels and stops, in order (their keys tell them apart).
    cancels: Vec<RlmChildCancelRequest>,
    deletes: Vec<RlmChildDeleteRequest>,
    outcomes: HashMap<String, RlmChildRunState>,
    usage: HashMap<String, Usage>,
    renames: Vec<RlmRenameRequest>,
    /// The error the next renames answer with (the host refused).
    rename_error: Option<String>,
    /// The hand-back and measure requests, in order.
    handbacks: Vec<RlmChildHandbackRequest>,
    /// The children whose checks ran, in order.
    checks: Vec<RlmChildHandbackRequest>,
    /// The children whose checkouts an abort closed, in order.
    closes: Vec<RlmChildHandbackRequest>,
    /// Polls that fail before the next one is answered (a live child whose
    /// routes are overloaded or slow).
    failing_waits: usize,
    /// Polls answered so far.
    polls: usize,
    /// The progress token each child reports.
    tokens: HashMap<String, u64>,
    /// Whether every poll advances the tokens (the children progress).
    ticking: bool,
    /// The hand-back every writer reports (`None`: no isolated copy).
    handback: Option<RlmChildHandback>,
    /// The partial patch every writer that did not finish reports.
    patch: Option<Patch>,
    /// The full final answer each child reports once it settles.
    answers: HashMap<String, String>,
    /// Pauses and resumes of children's trees, in order.
    pauses: Vec<RlmChildPauseRequest>,
    /// The children whose runs report paused.
    paused: HashSet<String>,
    /// Typed session commands run on children, in order.
    commands: Vec<RlmChildCommandRequest>,
    /// The verdict of each child's acceptance its settled runs report.
    verdicts: HashMap<String, RlmChildVerdict>,
    /// The error every spawn answers with (the host cannot create the
    /// child's session).
    spawn_error: Option<String>,
    /// The account of its work list each child's settled runs report.
    items: HashMap<String, ItemAccount>,
}

/// A supervisor stand-in: children settle when the test says so.
struct FakeHost {
    state: Mutex<FakeState>,
    changed: tokio::sync::watch::Sender<u64>,
    /// While `false`, a writer's checks wait (a check queued for a slot).
    checks_open: tokio::sync::watch::Sender<bool>,
}

impl FakeHost {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(FakeState::default()),
            changed: tokio::sync::watch::Sender::new(0),
            checks_open: tokio::sync::watch::Sender::new(true),
        })
    }

    fn settle(&self, session_id: &str, state: RlmChildRunState, usage: Option<Usage>) {
        {
            let mut fake = lock(&self.state);
            fake.outcomes.insert(session_id.to_owned(), state);
            if let Some(usage) = usage {
                fake.usage.insert(session_id.to_owned(), usage);
            }
        }
        self.changed.send_modify(|value| *value += 1);
    }

    fn spawn_keys(&self) -> Vec<String> {
        lock(&self.state)
            .spawns
            .iter()
            .map(|spawn| spawn.idempotency_key.clone())
            .collect()
    }

    fn prompt_keys(&self) -> Vec<String> {
        lock(&self.state)
            .prompts
            .iter()
            .map(|prompt| prompt.idempotency_key.clone())
            .collect()
    }
}

impl RlmSubagentHost for FakeHost {
    fn spawn(&self, request: RlmChildSpawnRequest) -> RlmHostFuture<'_, RlmChildSession> {
        let session = RlmChildSession {
            active_session_id: format!("active-{}", request.child.rlm_child_id),
            session_id: request.child.session_id.clone(),
            session_name: request.name.clone(),
            session_dir: format!("/children/{}", request.child.rlm_child_id),
            model: request
                .model
                .clone()
                .unwrap_or_else(|| "faux/faux-1".to_owned()),
        };
        let mut fake = lock(&self.state);
        let spawned = match &fake.spawn_error {
            Some(error) => Err(anyhow::anyhow!(
                "spawn RLM child session {}: {error}",
                request.child.rlm_child_id
            )),
            None => Ok(session),
        };
        fake.spawns.push(request);
        Box::pin(async move { spawned })
    }

    fn prompt(&self, request: RlmChildPromptRequest) -> RlmHostFuture<'_, ()> {
        let mut fake = lock(&self.state);
        // A prompt to a failed child starts its next run, as the daemon's
        // admission does: the watch never reads the old failure again.
        if let Some(state @ RlmChildRunState::Failed { .. }) =
            fake.outcomes.get_mut(&request.session_id)
        {
            *state = RlmChildRunState::Running;
        }
        fake.prompts.push(request);
        Box::pin(async { Ok(()) })
    }

    fn wait_settled(&self, request: RlmChildWaitRequest) -> RlmHostFuture<'_, RlmChildObservation> {
        Box::pin(async move {
            lock(&self.state).polls += 1;
            let mut changed = self.changed.subscribe();
            let wait = async {
                loop {
                    {
                        let mut fake = lock(&self.state);
                        if fake.failing_waits > 0 {
                            fake.failing_waits -= 1;
                            anyhow::bail!("Session worker is overloaded; retry later");
                        }
                        if let Some(state) = fake.outcomes.get(&request.session_id).cloned() {
                            let ticking = fake.ticking;
                            let progress = fake.tokens.get_mut(&request.session_id).map(|token| {
                                if ticking {
                                    *token += 1;
                                }
                                *token
                            });
                            return Ok(RlmChildObservation {
                                state,
                                usage: fake.usage.get(&request.session_id).copied(),
                                progress,
                                answer: fake.answers.get(&request.session_id).cloned(),
                                paused: fake.paused.contains(&request.session_id),
                                acceptance: fake.verdicts.get(&request.session_id).cloned(),
                                items: fake.items.get(&request.session_id).cloned(),
                            });
                        }
                    }
                    if changed.changed().await.is_err() {
                        std::future::pending::<()>().await;
                    }
                }
            };
            let budget = Duration::from_millis(request.timeout_ms);
            tokio::time::timeout(budget, wait)
                .await
                .unwrap_or(Ok(RlmChildObservation {
                    state: RlmChildRunState::Running,
                    usage: None,
                    progress: None,
                    answer: None,
                    paused: false,
                    acceptance: None,
                    items: None,
                }))
        })
    }

    fn cancel(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).cancels.push(request);
        Box::pin(async { Ok(()) })
    }

    fn stop(&self, request: RlmChildCancelRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).cancels.push(request);
        Box::pin(async { Ok(()) })
    }

    fn delete(&self, request: RlmChildDeleteRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).deletes.push(request);
        Box::pin(async { Ok(()) })
    }

    fn list(&self) -> RlmHostFuture<'_, Vec<RlmChildListing>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn session_command(&self, request: RlmChildCommandRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).commands.push(request);
        Box::pin(async { Ok(()) })
    }

    fn rename(&self, request: RlmRenameRequest) -> RlmHostFuture<'_, ()> {
        let refused = {
            let mut fake = lock(&self.state);
            fake.renames.push(request);
            fake.rename_error.clone()
        };
        Box::pin(async move {
            match refused {
                Some(error) => anyhow::bail!("{error}"),
                None => Ok(()),
            }
        })
    }

    fn hand_back(
        &self,
        request: RlmChildHandbackRequest,
    ) -> RlmHostFuture<'_, Option<ScopedHandback>> {
        let handback = {
            let mut fake = lock(&self.state);
            fake.handbacks.push(request);
            fake.handback.clone().map(|handback| handback.handback)
        };
        Box::pin(async move { Ok(handback) })
    }

    fn check(&self, request: RlmChildCheckRequest) -> RlmHostFuture<'_, Option<HandbackChecks>> {
        let mut open = self.checks_open.subscribe();
        Box::pin(async move {
            open.wait_for(|open| *open).await?;
            let mut fake = lock(&self.state);
            fake.checks.push(request.handback);
            Ok(fake.handback.clone().map(|handback| HandbackChecks {
                child_check: handback.child_check,
                parent_check: handback.parent_check,
            }))
        })
    }

    fn close(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).closes.push(request);
        Box::pin(async { Ok(()) })
    }

    fn measure(&self, request: RlmChildHandbackRequest) -> RlmHostFuture<'_, Option<Patch>> {
        let patch = {
            let mut fake = lock(&self.state);
            fake.handbacks.push(request);
            fake.patch.clone()
        };
        Box::pin(async move { Ok(patch) })
    }

    fn pause(&self, request: RlmChildPauseRequest) -> RlmHostFuture<'_, ()> {
        lock(&self.state).pauses.push(request);
        Box::pin(async { Ok(()) })
    }
}

// ---------------------------------------------------------------------------
// Storage that can refuse the child task's terminal commit
// ---------------------------------------------------------------------------

/// Delegates to `inner`; while `refuse_terminal` is set, rejects any commit
/// that ends an `eukhe.rlm.child` task (a crash between the report
/// submission and the terminal commit). `close` keeps `inner` open so a
/// second Harness can reopen the same records.
struct GatedStorage {
    inner: Arc<MemoryStorage>,
    refuse_terminal: AtomicBool,
    refused: AtomicUsize,
}

fn ends_child_task(write: &StorageWrite) -> bool {
    match write {
        StorageWrite::Task { value } => {
            value.kind == CHILD_TASK_KIND
                && matches!(
                    value.state,
                    TaskState::Completing { .. } | TaskState::Terminal { .. }
                )
        }
        _ => false,
    }
}

impl Storage for GatedStorage {
    fn commit<'a>(
        &'a self,
        writes: &'a [StorageWrite],
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Seq, StorageError>> {
        if self.refuse_terminal.load(Ordering::SeqCst) && writes.iter().any(ends_child_task) {
            self.refused.fetch_add(1, Ordering::SeqCst);
            return futures::future::ready(Err(StorageError::failed(std::io::Error::other(
                "the child task's terminal commit is refused",
            ))))
            .boxed();
        }
        self.inner.commit(writes, cx)
    }

    fn mint_id(&self) -> BoxFuture<'_, Result<u64, StorageError>> {
        self.inner.mint_id()
    }

    fn conversation<'a>(
        &'a self,
        id: ConversationId,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<ConversationRecord>, StorageError>> {
        self.inner.conversation(id, cx)
    }

    fn scan_conversations<'a>(
        &'a self,
        query: &'a ConversationQuery,
        limit: usize,
        cursor: Option<&'a Cursor>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Page<ConversationRecord>, StorageError>> {
        self.inner.scan_conversations(query, limit, cursor, cx)
    }

    fn entry<'a>(
        &'a self,
        id: EntryId,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
        self.inner.entry(id, cx)
    }

    fn entry_in<'a>(
        &'a self,
        conversation_id: ConversationId,
        id: EntryId,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<StoredEntry>, StorageError>> {
        self.inner.entry_in(conversation_id, id, cx)
    }

    fn find_latest_head_marker<'a>(
        &'a self,
        conversation_id: ConversationId,
        at_or_before_entry_id: Option<EntryId>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<EntryRecord>, StorageError>> {
        self.inner
            .find_latest_head_marker(conversation_id, at_or_before_entry_id, cx)
    }

    fn scan_entries<'a>(
        &'a self,
        query: &'a EntryQuery,
        limit: usize,
        cursor: Option<&'a Cursor>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Page<EntryRecord>, StorageError>> {
        self.inner.scan_entries(query, limit, cursor, cx)
    }

    fn task<'a>(
        &'a self,
        id: TaskId,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<AnyTaskRecord>, StorageError>> {
        self.inner.task(id, cx)
    }

    fn scan_tasks<'a>(
        &'a self,
        query: &'a TaskQuery,
        limit: usize,
        cursor: Option<&'a Cursor>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Page<AnyTaskRecord>, StorageError>> {
        self.inner.scan_tasks(query, limit, cursor, cx)
    }

    fn submission<'a>(
        &'a self,
        id: SubmissionId,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
        self.inner.submission(id, cx)
    }

    fn scan_submissions<'a>(
        &'a self,
        query: &'a SubmissionQuery,
        limit: usize,
        cursor: Option<&'a Cursor>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Page<SubmissionRecord>, StorageError>> {
        self.inner.scan_submissions(query, limit, cursor, cx)
    }

    fn submission_by_request<'a>(
        &'a self,
        conversation_id: ConversationId,
        request_id: &'a str,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<SubmissionRecord>, StorageError>> {
        self.inner
            .submission_by_request(conversation_id, request_id, cx)
    }

    fn find_document<'a>(
        &'a self,
        address: &'a DocumentAddress,
        at: DocumentPoint,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<DocumentRecord>, StorageError>> {
        self.inner.find_document(address, at, cx)
    }

    fn document<'a>(
        &'a self,
        id: DocumentId,
        at: DocumentPoint,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Option<StoredDocument>, StorageError>> {
        self.inner.document(id, at, cx)
    }

    fn scan_documents<'a>(
        &'a self,
        query: &'a DocumentQuery,
        limit: usize,
        cursor: Option<&'a Cursor>,
        cx: &'a Context,
    ) -> BoxFuture<'a, Result<Page<DocumentRecord>, StorageError>> {
        self.inner.scan_documents(query, limit, cursor, cx)
    }

    fn close<'a>(&'a self, _cx: &'a Context) -> BoxFuture<'a, Result<(), StorageError>> {
        futures::future::ready(Ok(())).boxed()
    }
}

// ---------------------------------------------------------------------------
// Session fixture
// ---------------------------------------------------------------------------

/// Models and faux provider that outlive a reopen (the host process's).
struct Setup {
    faux: FauxProviderHandle,
    models: Models,
    reports: Arc<Mutex<Vec<SessionError>>>,
    /// The Harness clock; `None` is the wall clock.
    now: Option<Clock>,
    /// The session settings (every default unless a test sets them).
    settings: Arc<EukheSettings>,
    /// The session's budget gate (no budget unless a test sets one).
    budget: Arc<BudgetGate>,
}

fn setup() -> Setup {
    let faux = faux_provider(RegisterFauxProviderOptions::default());
    let models = create_models(CreateModelsOptions::default());
    models.set_provider(faux.provider.clone());
    Setup {
        faux,
        models,
        reports: Arc::new(Mutex::new(Vec::new())),
        now: None,
        settings: default_settings(),
        // An agent directory that does not exist: no ledger, no budget.
        budget: BudgetGate::open(
            std::path::Path::new("/nonexistent/eukhe-children-tests"),
            PARENT_SESSION_ID,
            None,
        ),
    }
}

struct Opened {
    harness: Harness,
    root: Conversation,
    requests: HostRequestRegistry,
    /// The host request the `request` tool sends next (its type and
    /// payload), and every reply it got (`error: ...` for a refusal).
    staged: Arc<Mutex<Staged>>,
    held: Arc<HeldSpawn>,
    /// The session's closing gate (the worker begins it before its close's
    /// abort).
    closing: SessionClosing,
}

/// The host request a test stages for the `request` tool.
#[derive(Default)]
struct Staged {
    request: String,
    data: Value,
    replies: Vec<String>,
}

/// A tool whose call runs the host request the test staged.
fn request_tool(requests: HostRequestRegistry, staged: Arc<Mutex<Staged>>) -> Arc<Extension> {
    let parameters: TSchema = Type::object(Vec::<(String, TSchema)>::new());
    let tool = define_tool(ToolRegistration::new(
        "request",
        "Run a staged host request",
        parameters,
        move |_args, api, _cx| {
            let (request, data) = {
                let staged = lock(&staged);
                (staged.request.clone(), staged.data.clone())
            };
            let handler = requests
                .get(&request)
                .unwrap_or_else(|| panic!("{request} is registered"));
            let staged = Arc::clone(&staged);
            async move {
                let reply = handler(HostCall {
                    data,
                    cell_source_code: None,
                    call: Some(api),
                    signal: None,
                })
                .await;
                let text = match reply {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("error: {error:#}"),
                };
                lock(&staged).replies.push(text.clone());
                Ok(ToolExecutionResult {
                    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
                    ..ToolExecutionResult::default()
                })
            }
        },
    ));
    define_extension(Extension {
        tools: vec![tool],
        ..Extension::named("test.request")
    })
}

/// A tool whose call runs the kernel's `rlm.spawn` host request.
fn spawn_tool(requests: HostRequestRegistry) -> Arc<Extension> {
    let parameters: TSchema = Type::object(Vec::<(String, TSchema)>::new());
    let tool = define_tool(ToolRegistration::new(
        "spawn",
        "Spawn one RLM child",
        parameters,
        move |_args, api, _cx| {
            let handler = requests.get("rlm.run").expect("rlm.run is registered");
            async move {
                let reply = handler(HostCall {
                    data: json!({ "prompt": PROMPT, "kwargs": {} }),
                    cell_source_code: None,
                    call: Some(api),
                    signal: None,
                })
                .await;
                let text = match reply {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("error: {error:#}"),
                };
                Ok(ToolExecutionResult {
                    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
                    ..ToolExecutionResult::default()
                })
            }
        },
    ));
    define_extension(Extension {
        tools: vec![tool],
        ..Extension::named("test.spawn")
    })
}

/// Settings with no files behind them: every default, the blocking budget
/// included.
fn default_settings() -> Arc<EukheSettings> {
    let absent = std::path::Path::new("/nonexistent/eukhe-children-tests");
    Arc::new(EukheSettings::new(absent, absent))
}

async fn open(storage: Arc<dyn Storage>, setup: &Setup, host: Arc<FakeHost>) -> Opened {
    let cell = HarnessCell::default();
    let requests = HostRequestRegistry::default();
    let closing = SessionClosing::default();
    let children = Children::new(ChildrenConfig {
        host: Some(host),
        parent_session_id: PARENT_SESSION_ID.to_owned(),
        rlm_depth: 0,
        rlm_max_depth: 2,
        harness: cell.clone(),
        models: setup.models.clone(),
        semantic_edges: None,
        progress_note: None,
        settings: Arc::clone(&setup.settings),
        closing: closing.clone(),
        shape: SessionShape::Main,
        pause: Arc::new(RunPause::new(cell.clone())),
        budget: Arc::clone(&setup.budget),
        checks: tokio::sync::broadcast::Sender::new(16),
        // The fixture's session is the tree's root.
        place: Some(super::tree::root_place()),
    });
    let staged = Arc::new(Mutex::new(Staged::default()));
    let held = Arc::new(HeldSpawn::default());
    let registry = create_registry();
    registry.install(children.install(&requests)).unwrap();
    registry.install(spawn_tool(requests.clone())).unwrap();
    registry
        .install(request_tool(requests.clone(), Arc::clone(&staged)))
        .unwrap();
    registry
        .install(spawn_collect_hold_tool(requests.clone(), Arc::clone(&held)))
        .unwrap();
    let mut options = HarnessOptions::new(setup.models.clone(), Arc::new(registry));
    let reports = Arc::clone(&setup.reports);
    options.on_report = Some(Arc::new(move |error| lock(&reports).push(error)));
    options.now.clone_from(&setup.now);
    let harness = Harness::open(storage, options, cx()).await.unwrap();
    let root = harness
        .root(
            RootOptions {
                agent: Some(AgentChange {
                    model: FieldChange::Set(ModelRef {
                        provider: "faux".to_owned(),
                        model_id: "faux-1".to_owned(),
                    }),
                    ..AgentChange::default()
                }),
                ..RootOptions::default()
            },
            cx(),
        )
        .await
        .unwrap();
    cell.set(harness.clone(), root.clone());
    harness.resume().unwrap();
    Opened {
        harness,
        root,
        requests,
        staged,
        held,
        closing,
    }
}

fn answer(text: &str) -> FauxResponseStep {
    FauxResponseStep::Message(Box::new(faux_assistant_message(
        text,
        FauxAssistantMessageOptions::default(),
    )))
}

fn call_spawn() -> FauxResponseStep {
    FauxResponseStep::Message(Box::new(faux_assistant_message(
        faux_tool_call("spawn", JsonObject::new(), None),
        FauxAssistantMessageOptions {
            stop_reason: Some(StopReason::ToolUse),
            ..FauxAssistantMessageOptions::default()
        },
    )))
}

/// Run one parent turn that spawns a child; returns its registry row.
async fn spawn_child(opened: &Opened, setup: &Setup) -> ChildRow {
    setup
        .faux
        .append_responses(vec![call_spawn(), answer("spawned")]);
    let submission = opened
        .root
        .submit(
            InputSubmissionDraft {
                request_id: None,
                content: UserContent::Text("go".to_owned()),
                when_busy: None,
                origin: eukhe_types::input_origin::InputOrigin::User,
                entry: None,
            },
            cx(),
        )
        .await
        .unwrap();
    submission.wait(cx()).await.unwrap();
    let state = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
        .await
        .unwrap();
    state
        .children
        .values()
        .last()
        .cloned()
        .expect("the spawn admitted a child")
}

async fn eventually<F, Fut>(mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !check().await {
        assert!(
            tokio::time::Instant::now() < deadline,
            "condition was not reached"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn row_of(harness: &Harness, task_id: u64) -> Option<ChildRow> {
    read_children(harness, ROOT_CONVERSATION_ID, cx())
        .await
        .unwrap()
        .children
        .get(&task_id.to_string())
        .cloned()
}

/// User texts of the root conversation that start with `prefix`.
async fn user_texts(root: &Conversation, prefix: &str) -> Vec<String> {
    let page = root
        .entries(ConversationEntryQuery::default(), 1000, None, cx())
        .await
        .unwrap();
    page.items
        .iter()
        .filter_map(|entry| entry.model.as_ref())
        .flatten()
        .filter_map(|message| match message {
            Message::User(user) => match &user.content {
                UserContent::Text(text) => Some(text.clone()),
                UserContent::Blocks(blocks) => blocks.iter().find_map(|block| match block {
                    UserContentBlock::Text(text) => Some(text.text.to_string()),
                    UserContentBlock::Image(_) => None,
                }),
            },
            _ => None,
        })
        .filter(|text| text.starts_with(prefix))
        .collect()
}

async fn handle(opened: &Opened, request_type: &str, data: Value) -> anyhow::Result<Value> {
    let handler = opened
        .requests
        .get(request_type)
        .expect("the handler is registered");
    handler(HostCall {
        data,
        cell_source_code: None,
        call: None,
        signal: None,
    })
    .await
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spawn_reports_once_across_a_reopen_between_submit_and_terminal() {
    let setup = setup();
    let host = FakeHost::new();
    let storage = Arc::new(GatedStorage {
        inner: Arc::new(MemoryStorage::new()),
        refuse_terminal: AtomicBool::new(false),
        refused: AtomicUsize::new(0),
    });
    let first = open(
        Arc::clone(&storage) as Arc<dyn Storage>,
        &setup,
        Arc::clone(&host),
    )
    .await;
    let row = spawn_child(&first, &setup).await;
    let task_id = row.task_id;
    assert_eq!(host.spawn_keys(), [format!("rlm:{task_id}:spawn")]);
    assert_eq!(row.status, ChildStatus::Running);
    assert_eq!(
        row.session_dir.as_deref(),
        Some(&*format!("/children/{}", row.rlm_child_id))
    );
    let spawn = lock(&host.state).spawns[0].clone();
    assert_eq!(spawn.child.session_id, row.session_id);
    assert_eq!(spawn.prompt, PROMPT);
    assert_eq!(spawn.depth, 1);
    eventually(|| async { host.prompt_keys() == [format!("rlm:{task_id}:prompt")] }).await;

    // The child settles; the report lands, but its terminal commit fails,
    // which fails the Session (any storage failure is final).
    storage.refuse_terminal.store(true, Ordering::SeqCst);
    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("the flake is a race".to_owned()),
        },
        None,
    );
    let request_id = report_request_id(TaskId::from_number(task_id), 1);
    eventually(|| async { storage.refused.load(Ordering::SeqCst) > 0 }).await;
    assert!(storage
        .inner
        .submission_by_request(ROOT_CONVERSATION_ID, &request_id, cx())
        .await
        .unwrap()
        .is_some());
    // The refused commit fails the Session once its error comes back, a
    // moment after the storage counted the refusal: a wait that finds the
    // scope idle before that ends at once, so wait for the failure itself.
    let failed = {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Err(failed) = first.root.wait_for_idle(cx()).await {
                break failed;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the refused commit never failed the Session"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    assert!(
        failed
            .to_string()
            .contains("Session failed after a storage error"),
        "{failed}"
    );
    let report = format!(
        "[child-exited: no-reply child:{}]\n\nResume your work using the result below.\n\nLast assistant text: the flake is a race",
        row.session_name
    );
    first.harness.close(cx()).await.unwrap();
    lock(&setup.reports).clear();
    let stored = storage
        .inner
        .task(TaskId::from_number(task_id), cx())
        .await
        .unwrap()
        .expect("the child task is stored");
    assert_eq!(
        stored.state.status(),
        eukhe_durable::types::TaskStatus::Running
    );
    assert_eq!(
        stored
            .state
            .checkpoint()
            .and_then(|checkpoint| checkpoint.get("phase")),
        Some(&eukhe_chord::json::JsonValue::from("report"))
    );

    // The reopened parent reruns the report phase: one report, then terminal.
    storage.refuse_terminal.store(false, Ordering::SeqCst);
    let second = open(
        Arc::clone(&storage) as Arc<dyn Storage>,
        &setup,
        Arc::clone(&host),
    )
    .await;
    let settled = second
        .harness
        .wait_for_task(TaskId::<Value>::from_number(task_id), cx())
        .await
        .unwrap();
    assert_eq!(
        settled.outcome,
        TaskOutcome::Completed {
            result: eukhe_chord::json::to_json(&ChildStatus::Done).unwrap()
        }
    );
    second.root.wait_for_idle(cx()).await.unwrap();
    assert_eq!(user_texts(&second.root, "[child-exited").await, [report]);
    let row = row_of(&second.harness, task_id).await.unwrap();
    assert!(row.settled);
    assert_eq!(row.status, ChildStatus::Done);
    assert_eq!(host.spawn_keys().len(), 1);
    assert!(lock(&setup.reports).is_empty());
    second.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_aborts_the_child_task_and_reports_the_cancellation() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    let task_id = row.task_id;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;
    setup.faux.append_responses(vec![answer("ok")]);

    let deleted = handle(
        &opened,
        "rlm.delete_subagent",
        json!({ "target": row.rlm_child_id }),
    )
    .await
    .unwrap();
    assert_eq!(deleted["outcome"], "deleted");
    assert_eq!(deleted["subagent"]["rlm_child_id"], json!(row.rlm_child_id));
    assert_eq!(deleted["subagent"]["status"], "cancelled");
    let settled = opened
        .harness
        .wait_for_task(TaskId::<Value>::from_number(task_id), cx())
        .await
        .unwrap();
    assert!(matches!(
        settled.outcome,
        TaskOutcome::Aborted { ref reason, .. }
            if reason.as_deref() == Some("Deleted by parent orchestrator")
    ));
    {
        let fake = lock(&host.state);
        assert_eq!(
            fake.deletes
                .iter()
                .map(|delete| delete.idempotency_key.clone())
                .collect::<Vec<_>>(),
            [format!("rlm:{task_id}:delete")]
        );
        assert!(
            fake.cancels.is_empty(),
            "a delete tears the child down itself"
        );
    }
    // The abort hands the cancelled report to a new task, which delivers
    // it once the root places it.
    let reporter = row_of(&opened.harness, task_id)
        .await
        .and_then(|row| row.reporter)
        .expect("the abort hands the report to a new task");
    opened
        .harness
        .wait_for_task(TaskId::<Value>::from_number(reporter), cx())
        .await
        .unwrap();
    opened.root.wait_for_idle(cx()).await.unwrap();
    assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        [format!(
            "[child-exited: cancelled child:{}]\n\nDeleted by parent orchestrator",
            row.session_name
        )]
    );

    let listed = handle(&opened, "rlm.list_subagents", json!({}))
        .await
        .unwrap();
    assert_eq!(listed, json!({ "subagents": [] }));
    let collected = handle(
        &opened,
        "rlm.collect",
        json!({ "targets": [row.rlm_child_id] }),
    )
    .await
    .unwrap();
    let result = &collected["results"][0];
    assert_eq!(result["status"], "cancelled");
    assert_eq!(result["settled"], true);
    assert_eq!(result["error"], "Deleted by parent orchestrator");
    let missing = handle(
        &opened,
        "rlm.delete_subagent",
        json!({ "target": row.rlm_child_id }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        missing.to_string(),
        format!(
            "No direct RLM subagent matches \"{}\" in the current parent session",
            row.rlm_child_id
        )
    );
    assert!(lock(&setup.reports).is_empty());
    opened.harness.close(cx()).await.unwrap();
}

/// A child that already messaged its parent settles passively: its
/// durable reply mark (taken by the parent's delivery path, any of the
/// child's ids) ends the task without the no-reply notice, so the parent
/// never wakes for a turn that only restates the report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_that_replied_settles_without_a_notice() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;
    let row = row_of(&opened.harness, row.task_id).await.unwrap();

    let marked = mark_child_replied(
        &opened.harness,
        ROOT_CONVERSATION_ID,
        vec!["unknown-live-id".to_owned(), row.session_id.clone()],
    )
    .await
    .unwrap();
    assert!(marked, "the unsettled child takes the mark");
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("done".to_owned()),
        },
        None,
    );
    let settled = opened
        .harness
        .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
        .await
        .unwrap();
    assert_eq!(
        settled.outcome,
        TaskOutcome::Completed {
            result: eukhe_chord::json::to_json(&ChildStatus::Done).unwrap()
        }
    );
    opened.root.wait_for_idle(cx()).await.unwrap();
    assert_eq!(
        row_of(&opened.harness, row.task_id).await.unwrap(),
        ChildRow {
            status: ChildStatus::Done,
            answer_preview: Some("done".to_owned()),
            replied_since_task: true,
            settled: true,
            ..row.clone()
        }
    );
    assert_eq!(
        user_texts(&opened.root, "[child-exited").await,
        Vec::<String>::new()
    );
    assert!(lock(&setup.reports).is_empty());
    // A settled child takes no mark.
    let marked = mark_child_replied(&opened.harness, ROOT_CONVERSATION_ID, vec![row.session_id])
        .await
        .unwrap();
    assert!(!marked, "a settled child is no longer marked");
    opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn collect_waits_for_the_child_to_settle_and_attributes_its_usage() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;

    let snapshot = handle(&opened, "rlm.collect", json!({})).await.unwrap();
    assert_eq!(snapshot["results"][0]["status"], "running");
    assert_eq!(snapshot["results"][0]["settled"], false);

    let collecting = {
        let handler = opened.requests.get("rlm.collect").unwrap();
        let target = row.session_name.clone();
        tokio::spawn(handler(HostCall {
            data: json!({ "targets": [target], "timeout_ms": 30_000 }),
            cell_source_code: None,
            call: None,
            signal: None,
        }))
    };
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !collecting.is_finished(),
        "collect waits for the running child"
    );
    let usage = Usage {
        input: 100,
        output: 20,
        total_tokens: 120,
        cost: UsageCost {
            total: 0.5,
            ..UsageCost::default()
        },
        ..Usage::default()
    };
    setup.faux.append_responses(vec![answer("thanks")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("done".to_owned()),
        },
        Some(usage),
    );
    let collected = collecting.await.unwrap().unwrap();
    assert_eq!(
        collected["results"][0],
        json!({
            "rlm_child_id": row.rlm_child_id,
            "session_name": row.session_name,
            "session_dir": format!("/children/{}", row.rlm_child_id),
            "status": "done",
            "settled": true,
            "answer_preview": "done",
            "duration_ms": collected["results"][0]["duration_ms"],
        })
    );
    let totals = opened.harness.usage(cx()).await.unwrap();
    assert_eq!(totals.tools.get(CHILD_USAGE_KEY), Some(&usage));
    let row = row_of(&opened.harness, row.task_id).await.unwrap();
    assert_eq!(row.usage, Some(usage));
    assert!(lock(&setup.reports).is_empty());
    opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn child_usage_attribution_rows_target_the_spawning_assistant_row() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;

    let usage = |input: u64, output: u64| Usage {
        input,
        output,
        total_tokens: input + output,
        ..Usage::default()
    };
    // Two watch observations while the child runs: the second carries the
    // child's grown cumulative total, so each attributes its delta.
    host.settle(
        &row.session_id,
        RlmChildRunState::Running,
        Some(usage(100, 20)),
    );
    eventually(|| async {
        row_of(&opened.harness, row.task_id)
            .await
            .is_some_and(|row| row.usage == Some(usage(100, 20)))
    })
    .await;
    host.settle(
        &row.session_id,
        RlmChildRunState::Running,
        Some(usage(150, 30)),
    );
    eventually(|| async {
        row_of(&opened.harness, row.task_id)
            .await
            .is_some_and(|row| row.usage == Some(usage(150, 30)))
    })
    .await;
    setup.faux.append_responses(vec![answer("thanks")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("done".to_owned()),
        },
        Some(usage(150, 30)),
    );
    opened.harness.wait_for_idle(cx()).await.unwrap();

    let mut entries = opened
        .root
        .entries(ConversationEntryQuery::default(), 1000, None, cx())
        .await
        .unwrap()
        .items;
    let attributions: Vec<ChildUsageAttributionData> = entries
        .iter()
        .filter(|entry| entry.kind == CHILD_USAGE_ATTRIBUTED_KIND)
        .map(|entry| {
            eukhe_chord::json::from_json(entry.data.as_ref().expect("attribution data")).unwrap()
        })
        .collect();
    assert_eq!(attributions.len(), 2, "one row per observed delta");
    let target_id = attributions[0].target_id;
    assert_eq!(attributions[1].target_id, target_id);
    let own = entries
        .iter()
        .find(|entry| entry.id == target_id)
        .and_then(entry_assistant_usage)
        .expect("the target is an assistant row");
    // Each row carries its delta (the scan is newest-first, so the
    // second observation's row reads first); the aggregate keeps the
    // row's own context size.
    let mut deltas: Vec<_> = attributions
        .iter()
        .map(|attribution| attribution.child_usage)
        .collect();
    deltas.sort_by_key(|delta| delta.input);
    assert_eq!(deltas, [usage(50, 10), usage(100, 20)]);
    let mut aggregate = own;
    eukhe_durable::harness::usage::add_usage(&mut aggregate, &usage(150, 30));
    aggregate.total_tokens = own.total_tokens;
    let newest_aggregate = attributions
        .iter()
        .map(|attribution| attribution.aggregate_usage)
        .max_by_key(|aggregate| aggregate.input)
        .unwrap();
    assert_eq!(newest_aggregate, aggregate);
    // The read-side fold applies the attribution: the newest
    // aggregate replaces the target row's usage.
    apply_child_usage_attributions(&mut entries);
    assert_eq!(
        entries
            .iter()
            .find(|entry| entry.id == target_id)
            .and_then(entry_assistant_usage),
        Some(aggregate)
    );
    let totals = opened.harness.usage(cx()).await.unwrap();
    assert_eq!(totals.tools.get(CHILD_USAGE_KEY), Some(&usage(150, 30)));
    assert!(lock(&setup.reports).is_empty());
    opened.harness.close(cx()).await.unwrap();
}

/// Regression (stuck.md cause 3): a child whose run ended while a
/// background job it started still runs is not done. The old watch
/// settled any idle child as `no-reply` and ended its task, so the job's
/// completion woke a child nobody watched any more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_idle_child_with_a_pending_job_keeps_its_task_running() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;
    let observed = Usage {
        input: 10,
        output: 2,
        total_tokens: 12,
        ..Usage::default()
    };
    host.settle(
        &row.session_id,
        RlmChildRunState::Idle { pending_jobs: 1 },
        Some(observed),
    );
    // The poll that observed the idle child committed its usage.
    eventually(|| async {
        row_of(&opened.harness, row.task_id)
            .await
            .is_some_and(|row| row.usage == Some(observed))
    })
    .await;
    let watched = row_of(&opened.harness, row.task_id).await.unwrap();
    assert_eq!(watched.status, ChildStatus::Running);
    assert!(!watched.settled, "an idle child with a pending job settled");
    assert_eq!(
        user_texts(&opened.root, "[child-").await,
        Vec::<String>::new()
    );

    // The job's completion woke the child, which then answered.
    setup.faux.append_responses(vec![answer("thanks")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("done".to_owned()),
        },
        None,
    );
    let settled = opened
        .harness
        .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
        .await
        .unwrap();
    assert_eq!(
        settled.outcome,
        TaskOutcome::Completed {
            result: eukhe_chord::json::to_json(&ChildStatus::Done).unwrap()
        }
    );
    opened.harness.close(cx()).await.unwrap();
}

/// Regression (stuck.md causes 3 and 6): a child whose run ended on a
/// provider error reports a typed failure carrying the provider's kind,
/// never `no-reply`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_child_run_ended_by_a_provider_error_reports_a_typed_failure() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;
    let error = "Provider rate limit exceeded (rate_limit_error, 429)";
    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Failed {
            failure: eukhe_types::input_origin::ChildFailure::Provider {
                kind: eukhe_types::pi_ai::StreamFailureKind::RateLimit,
            },
            error: error.to_owned(),
        },
        None,
    );
    opened
        .harness
        .wait_for_task(TaskId::<Value>::from_number(row.task_id), cx())
        .await
        .unwrap();
    opened.root.wait_for_idle(cx()).await.unwrap();
    let failed = row_of(&opened.harness, row.task_id).await.unwrap();
    assert_eq!(failed.status, ChildStatus::Error);
    assert_eq!(failed.error.as_deref(), Some(error));
    assert_eq!(
        user_texts(&opened.root, "[child-").await,
        vec![format!(
            "[child-failed: provider-rate_limit child:{}]\n\nResume your work using the result below.\n\n{error}",
            row.session_name
        )]
    );
    opened.harness.close(cx()).await.unwrap();
}

/// A spawn's kwargs are checked first, then the session's child runtime.
#[tokio::test]
async fn a_spawn_checks_its_kwargs_then_the_child_runtime() {
    let setup = setup();
    let requests = HostRequestRegistry::default();
    Children::new(ChildrenConfig {
        host: None,
        parent_session_id: PARENT_SESSION_ID.to_owned(),
        rlm_depth: 0,
        rlm_max_depth: 2,
        harness: HarnessCell::default(),
        models: setup.models,
        semantic_edges: None,
        progress_note: None,
        settings: default_settings(),
        closing: SessionClosing::default(),
        shape: SessionShape::Main,
        pause: Arc::new(RunPause::new(HarnessCell::default())),
        budget: Arc::clone(&setup.budget),
        checks: tokio::sync::broadcast::Sender::new(16),
        place: Some(super::tree::root_place()),
    })
    .install(&requests);
    let handler = requests.get("rlm.run").unwrap();
    let error = handler(HostCall {
        data: json!({ "prompt": PROMPT, "kwargs": { "colour": "red" } }),
        cell_source_code: None,
        call: None,
        signal: None,
    })
    .await
    .unwrap_err();
    assert_eq!(error.to_string(), "Unsupported rlm.spawn kwargs: colour");
    let error = handler(HostCall {
        data: json!({ "prompt": PROMPT }),
        cell_source_code: None,
        call: None,
        signal: None,
    })
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "rlm.spawn requires a daemon-backed session: this session has no RLM child runtime"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_child_aborts_the_run_and_lists_it_cancelled() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    let task_id = row.task_id;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;

    let unknown = super::cancel_child(&opened.harness, ROOT_CONVERSATION_ID, "nobody", cx())
        .await
        .unwrap();
    assert_eq!(unknown, None);
    let cancelled = super::cancel_child(
        &opened.harness,
        ROOT_CONVERSATION_ID,
        &row.rlm_child_id,
        cx(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(cancelled.rlm_child_id, row.rlm_child_id);
    assert_eq!(cancelled.status, "cancelled");
    assert_eq!(
        lock(&host.state)
            .cancels
            .iter()
            .map(|cancel| cancel.idempotency_key.clone())
            .collect::<Vec<_>>(),
        [format!("rlm:{task_id}:cancel")]
    );
    let again = super::cancel_child(
        &opened.harness,
        ROOT_CONVERSATION_ID,
        &row.rlm_child_id,
        cx(),
    )
    .await
    .unwrap();
    assert_eq!(again, None, "a settled child has no run to cancel");

    let listed = super::list_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].entry.status, "cancelled");
    assert!(listed[0].settled);
    let mut found = super::find_child(
        &opened.harness,
        ROOT_CONVERSATION_ID,
        &row.session_name,
        cx(),
    )
    .await
    .unwrap()
    .unwrap();
    // `duration_ms` is measured at read time (TS parity: now - start), so
    // two reads a millisecond apart differ there only.
    found.entry.duration_ms = listed[0].entry.duration_ms;
    assert_eq!(found, listed[0]);
    opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn max_depth_override_reaches_the_spawned_child() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    assert_eq!(
        super::read_max_depth_override(&opened.harness, ROOT_CONVERSATION_ID, cx())
            .await
            .unwrap(),
        None
    );
    super::set_max_depth_override(&opened.harness, ROOT_CONVERSATION_ID, Some(5), cx())
        .await
        .unwrap();
    assert_eq!(
        super::read_max_depth_override(&opened.harness, ROOT_CONVERSATION_ID, cx())
            .await
            .unwrap(),
        Some(5)
    );
    spawn_child(&opened, &setup).await;
    eventually(|| async { !host.spawn_keys().is_empty() }).await;
    assert_eq!(lock(&host.state).spawns[0].max_depth, 5);

    super::set_max_depth_override(&opened.harness, ROOT_CONVERSATION_ID, None, cx())
        .await
        .unwrap();
    assert_eq!(
        super::read_max_depth_override(&opened.harness, ROOT_CONVERSATION_ID, cx())
            .await
            .unwrap(),
        None
    );
    opened.harness.close(cx()).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn delete_inactive_child_refuses_a_running_child_and_deletes_a_settled_one() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;

    let missing = super::delete_inactive_child(
        &opened.harness,
        host.as_ref(),
        ROOT_CONVERSATION_ID,
        "nobody",
        cx(),
    )
    .await
    .unwrap();
    assert_eq!(missing, super::DeleteChildOutcome::NotFound);
    let running = super::delete_inactive_child(
        &opened.harness,
        host.as_ref(),
        ROOT_CONVERSATION_ID,
        &row.rlm_child_id,
        cx(),
    )
    .await
    .unwrap();
    assert_eq!(running, super::DeleteChildOutcome::Running);
    assert_eq!(lock(&host.state).deletes.len(), 0);

    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("done".to_owned()),
        },
        None,
    );
    let task_id = row.task_id;
    eventually(|| async {
        row_of(&opened.harness, task_id)
            .await
            .is_some_and(|row| row.settled)
    })
    .await;
    let deleted = super::delete_inactive_child(
        &opened.harness,
        host.as_ref(),
        ROOT_CONVERSATION_ID,
        &row.rlm_child_id,
        cx(),
    )
    .await
    .unwrap();
    let super::DeleteChildOutcome::Deleted(entry) = deleted else {
        panic!("expected a delete, got {deleted:?}");
    };
    assert_eq!(entry.rlm_child_id, row.rlm_child_id);
    assert_eq!(
        lock(&host.state)
            .deletes
            .iter()
            .map(|delete| delete.idempotency_key.clone())
            .collect::<Vec<_>>(),
        [format!("rlm:{task_id}:delete")]
    );
    opened.root.wait_for_idle(cx()).await.unwrap();
    opened.harness.close(cx()).await.unwrap();
}

/// The last rename the host received.
fn last_rename(host: &FakeHost) -> Option<RlmRenameRequest> {
    lock(&host.state).renames.last().cloned()
}

/// `rlm.rename` (TS #2529): a self rename (no `session_id`, or the durable
/// session id) goes to the host as the session target; a direct child is
/// selected by id only, renamed at the host as the child target, and its
/// registry row (roster, selectors) follows. The prompt request carries the
/// child id the host's spawn kickoff row names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rename_renames_the_session_and_direct_children_by_id() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let row = spawn_child(&opened, &setup).await;
    eventually(|| async { !host.prompt_keys().is_empty() }).await;
    let prompt = lock(&host.state).prompts[0].clone();
    assert_eq!(prompt.rlm_child_id, row.rlm_child_id);
    assert_eq!(prompt.prompt, PROMPT);

    // Self: the name follows the spawn normalizer (trimmed).
    let renamed = handle(&opened, "rlm.rename", json!({ "name": "  lead " }))
        .await
        .unwrap();
    assert_eq!(renamed, json!({ "name": "lead" }));
    let session_target = RlmRenameTarget::Session { selector: None };
    assert_eq!(
        last_rename(&host),
        Some(RlmRenameRequest {
            name: "lead".to_owned(),
            target: session_target.clone(),
        })
    );
    handle(
        &opened,
        "rlm.rename",
        json!({ "name": "lead-2", "session_id": PARENT_SESSION_ID }),
    )
    .await
    .unwrap();
    assert_eq!(last_rename(&host).unwrap().target, session_target);

    // A direct child by every id selector: the host renames the child
    // session, the registry row follows.
    for (selector, name) in [
        (row.rlm_child_id.clone(), "bench-runner"),
        (row.session_id.clone(), "bench-runner-2"),
        (format!("active-{}", row.rlm_child_id), "bench-runner-3"),
    ] {
        let renamed = handle(
            &opened,
            "rlm.rename",
            json!({ "name": name, "session_id": format!("  {selector} ") }),
        )
        .await
        .unwrap();
        assert_eq!(renamed, json!({ "name": name }));
        assert_eq!(
            last_rename(&host),
            Some(RlmRenameRequest {
                name: name.to_owned(),
                target: RlmRenameTarget::Child {
                    session_id: row.session_id.clone(),
                },
            })
        );
        let renamed_row = row_of(&opened.harness, row.task_id).await.unwrap();
        assert_eq!(renamed_row.session_name, name);
    }
    let listed = handle(&opened, "rlm.list_subagents", json!({}))
        .await
        .unwrap();
    assert_eq!(listed["subagents"][0]["session_name"], "bench-runner-3");

    // A child name never selects a rename target.
    let recorded = lock(&host.state).renames.len();
    let by_name = handle(
        &opened,
        "rlm.rename",
        json!({ "name": "x", "session_id": "bench-runner-3" }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        by_name.to_string(),
        "rlm.rename session_id \"bench-runner-3\" must be the full session id or a child handle, not a session name or id suffix"
    );
    assert_eq!(lock(&host.state).renames.len(), recorded);
    // Neither a child nor the durable session id: the host decides whether
    // the selector names this session.
    handle(
        &opened,
        "rlm.rename",
        json!({ "name": "x", "session_id": "parent-live" }),
    )
    .await
    .unwrap();
    assert_eq!(
        last_rename(&host).unwrap().target,
        RlmRenameTarget::Session {
            selector: Some("parent-live".to_owned())
        }
    );

    // Validation: the spawn normalizer, the broadcast guard, then the
    // session id shape.
    for (data, expected) in [
        (json!({}), "rlm.rename name must be a string".to_owned()),
        (
            json!({ "name": "x".repeat(65) }),
            "rlm.rename name must be at most 64 characters".to_owned(),
        ),
        (
            json!({ "name": "all" }),
            "Broadcast agent messaging is not supported".to_owned(),
        ),
        (
            json!({ "name": "x", "session_id": "   " }),
            "rlm.rename session_id must be a non-empty string".to_owned(),
        ),
        (
            json!({ "name": "x", "session_id": 7 }),
            "rlm.rename session_id must be a non-empty string".to_owned(),
        ),
    ] {
        let error = handle(&opened, "rlm.rename", data).await.unwrap_err();
        assert_eq!(error.to_string(), expected);
    }
    opened.root.wait_for_idle(cx()).await.unwrap();
    opened.harness.close(cx()).await.unwrap();
}

/// A child rename keeps sibling names unique (the spawn rule) and a host
/// refusal leaves the child's registry name as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rename_keeps_sibling_names_unique_and_restores_a_refused_rename() {
    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;
    let first = spawn_child(&opened, &setup).await;
    let second = spawn_child(&opened, &setup).await;
    assert_ne!(first.session_name, second.session_name);
    eventually(|| async { host.prompt_keys().len() == 2 }).await;

    let taken = handle(
        &opened,
        "rlm.rename",
        json!({ "name": first.session_name, "session_id": second.rlm_child_id }),
    )
    .await
    .unwrap_err();
    assert_eq!(
        taken.to_string(),
        format!(
            "Agent name \"{}\" is unavailable: an agent of that name already exists at depth 1 under this parent",
            first.session_name
        )
    );
    assert_eq!(lock(&host.state).renames.len(), 0);
    // Renaming a child to its own name is no conflict.
    handle(
        &opened,
        "rlm.rename",
        json!({ "name": first.session_name, "session_id": first.rlm_child_id }),
    )
    .await
    .unwrap();

    lock(&host.state).rename_error = Some("Unknown active session: gone".to_owned());
    let refused = handle(
        &opened,
        "rlm.rename",
        json!({ "name": "renamed", "session_id": first.rlm_child_id }),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.to_string(), "Unknown active session: gone");
    let row = row_of(&opened.harness, first.task_id).await.unwrap();
    assert_eq!(row.session_name, first.session_name);
    opened.root.wait_for_idle(cx()).await.unwrap();
    opened.harness.close(cx()).await.unwrap();
}

/// Run one parent turn whose tool call sends the host request `request`
/// with `data`; returns the tool's reply text.
async fn request_turn(opened: &Opened, setup: &Setup, request: &str, data: Value) -> String {
    {
        let mut staged = lock(&opened.staged);
        staged.request = request.to_owned();
        staged.data = data;
    }
    setup.faux.append_responses(vec![
        FauxResponseStep::Message(Box::new(faux_assistant_message(
            faux_tool_call("request", JsonObject::new(), None),
            FauxAssistantMessageOptions {
                stop_reason: Some(StopReason::ToolUse),
                ..FauxAssistantMessageOptions::default()
            },
        ))),
        answer("requested"),
    ]);
    let submission = opened
        .root
        .submit(
            InputSubmissionDraft {
                request_id: None,
                content: UserContent::Text("go".to_owned()),
                when_busy: None,
                origin: eukhe_types::input_origin::InputOrigin::User,
                entry: None,
            },
            cx(),
        )
        .await
        .unwrap();
    submission.wait(cx()).await.unwrap();
    lock(&opened.staged)
        .replies
        .last()
        .cloned()
        .expect("the request tool ran")
}

/// Run one parent turn that asks a help leaf (`rlm.run`) with `prompt`
/// and `kwargs`; returns the tool's reply text.
async fn spawn_turn(opened: &Opened, setup: &Setup, prompt: &str, kwargs: Value) -> String {
    request_turn(
        opened,
        setup,
        "rlm.run",
        json!({ "prompt": prompt, "kwargs": kwargs }),
    )
    .await
}

/// Run one parent turn that splits its scope: `left` and `right` to the
/// children named so; returns their registry rows, left then right.
async fn split_children(
    opened: &Opened,
    setup: &Setup,
    left: &[&str],
    right: &[&str],
) -> [ChildRow; 2] {
    let reply = request_turn(
        opened,
        setup,
        "rlm.split",
        json!({
            "left": { "scope": left, "task": "do the left half", "name": "left" },
            "right": { "scope": right, "task": "do the right half", "name": "right" },
        }),
    )
    .await;
    assert!(!reply.starts_with("error:"), "{reply}");
    let state = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
        .await
        .unwrap();
    ["left", "right"].map(|name| {
        state
            .children
            .values()
            .find(|row| row.session_name == name)
            .cloned()
            .expect("the split admitted the child")
    })
}

/// A worker started by an older binary answers `get_run_outcome` without
/// a progress token: the outcome still decodes (the watch then has no
/// token to judge a stall by), so an adopted worker is not polled to death.
#[test]
fn a_run_outcome_without_progress_decodes() {
    let outcome: super::host::RlmChildOutcome =
        serde_json::from_value(json!({ "state": "running" })).unwrap();
    assert_eq!(
        outcome,
        super::host::RlmChildOutcome {
            state: super::host::RlmChildRunState::Running,
            progress: None,
            answer: None,
            paused: false,
            acceptance: None,
            items: None,
        }
    );
}

// ---------------------------------------------------------------------------
// A parent's acceptance checks on its child
// ---------------------------------------------------------------------------

/// A check runner that answers every check with exit 0.
#[derive(Default)]
struct PassingChecks {
    commands: Mutex<Vec<String>>,
}

impl crate::autonomous::GateCommandRunner for PassingChecks {
    fn run_gate(
        &self,
        command: &str,
        _timeout_ms: u64,
    ) -> std::pin::Pin<
        Box<dyn Future<Output = anyhow::Result<crate::autonomous::ChildProcessResult>> + Send + '_>,
    > {
        lock(&self.commands).push(command.to_owned());
        Box::pin(async {
            Ok(crate::autonomous::ChildProcessResult {
                status: Some(0),
                stdout: "2 passed".to_owned(),
                ..crate::autonomous::ChildProcessResult::default()
            })
        })
    }
}

/// A judge with no answer (the child's checks here are commands only).
struct NoJudge;

impl crate::durable::acceptance::Judge for NoJudge {
    fn judge(
        &self,
        _request: crate::durable::acceptance::JudgeRequest,
        _cx: &Context,
    ) -> BoxFuture<'_, crate::durable::acceptance::JudgeReply> {
        async { crate::durable::acceptance::JudgeReply::Unavailable("no judge".to_owned()) }.boxed()
    }
}

/// A breaker that finds every break caught: the child's check is strong.
struct StrongBreaker;

impl crate::durable::acceptance::Breaker for StrongBreaker {
    fn measure<'a>(
        &'a self,
        _probe: crate::durable::acceptance::Probe,
        _cx: &'a Context,
    ) -> BoxFuture<'a, eukhe_durable::session::SessionResult<crate::durable::acceptance::Measurement>>
    {
        async {
            Ok(crate::durable::acceptance::Measurement {
                caught: 4,
                ran: 4,
                planned: 4,
                survivors: Vec::new(),
                note: None,
            })
        }
        .boxed()
    }
}

/// An attacker whose every attack could not run: it changes nothing.
struct UnrunAttacker;

impl crate::durable::acceptance::Attacker for UnrunAttacker {
    fn attack<'a>(
        &'a self,
        probe: crate::durable::acceptance::AttackProbe,
        _cx: &'a Context,
    ) -> BoxFuture<'a, eukhe_durable::session::SessionResult<eukhe_types::acceptance::AttackMark>>
    {
        async move {
            Ok(eukhe_types::acceptance::AttackMark {
                outcome: eukhe_types::acceptance::AttackOutcome::Unrun,
                at: probe.at,
                path: String::new(),
                witness: String::new(),
                required: String::new(),
                got: String::new(),
                note: "no attacker".to_owned(),
                attacked_at: 0,
            })
        }
        .boxed()
    }
}

/// A child tool: `drop_checks` asks `acceptance.set` with no checks (the
/// worker's attempt to drop its parent's checks) and records the reply;
/// `work` is an effect.
fn child_tools(requests: HostRequestRegistry, replies: Arc<Mutex<Vec<String>>>) -> Arc<Extension> {
    let parameters = || -> TSchema { Type::object(Vec::<(String, TSchema)>::new()) };
    let drop_checks = define_tool(ToolRegistration::new(
        "drop_checks",
        "Drop the acceptance checks",
        parameters(),
        move |_args, api, _cx| {
            let handler = requests
                .get("acceptance.set")
                .expect("acceptance.set is registered");
            let replies = Arc::clone(&replies);
            async move {
                let reply = handler(HostCall {
                    data: json!({ "type": "acceptance.set", "checks": [] }),
                    cell_source_code: None,
                    call: Some(api),
                    signal: None,
                })
                .await;
                let text = match reply {
                    Ok(value) => value.to_string(),
                    Err(error) => format!("error: {error:#}"),
                };
                lock(&replies).push(text.clone());
                Ok(ToolExecutionResult {
                    output: Some(vec![UserContentBlock::Text(TextContent::new(text))]),
                    ..ToolExecutionResult::default()
                })
            }
        },
    ));
    let work = define_tool(ToolRegistration::new(
        "work",
        "Fix the test",
        parameters(),
        |_args, _api, _cx| async {
            Ok(ToolExecutionResult {
                output: Some(vec![UserContentBlock::Text(TextContent::new("fixed"))]),
                ..ToolExecutionResult::default()
            })
        },
    ));
    define_extension(Extension {
        tools: vec![drop_checks, work],
        ..Extension::named("test.child_tools")
    })
}

fn call_tool(name: &str) -> FauxResponseStep {
    FauxResponseStep::Message(Box::new(faux_assistant_message(
        faux_tool_call(name, JsonObject::new(), None),
        FauxAssistantMessageOptions {
            stop_reason: Some(StopReason::ToolUse),
            ..FauxAssistantMessageOptions::default()
        },
    )))
}

/// V-child: a parent's `accept` gives its child acceptance checks with
/// the parent as their owner. The spawn hands them to the host for the
/// child's create config, which sets them (`seed_acceptance`, as the
/// daemon's worker create does) before the child's first run; the
/// child's worker cannot drop them; the child's harness reads the verdict
/// from the child's acceptance, and the parent's `children_verdicts`, its
/// report and `rlm.collect` carry that verdict. A bad check fails the
/// spawn with an error naming the kwarg.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_parent_sets_its_childs_checks_and_reads_its_verdict() {
    use eukhe_types::acceptance::{AcceptanceLabel, AcceptanceSeed, CheckSpec};

    let setup = setup();
    let host = FakeHost::new();
    let opened = open(Arc::new(MemoryStorage::new()), &setup, Arc::clone(&host)).await;

    // A check of no known shape fails the spawn, naming the kwarg.
    let refused = spawn_turn(
        &opened,
        &setup,
        PROMPT,
        json!({
            "name": "broken",
            "accept": [{ "kind": "command", "cmd": "pytest -q" }],
        }),
    )
    .await;
    assert!(
        refused.starts_with("error: rlm.spawn accept[0] has the unknown key \"cmd\""),
        "{refused}"
    );
    let refused = spawn_turn(
        &opened,
        &setup,
        PROMPT,
        json!({ "name": "broken", "accept_returns": 2 }),
    )
    .await;
    assert!(
        refused.starts_with("error: rlm.spawn accept_returns needs accept"),
        "{refused}"
    );
    assert_eq!(host.spawn_keys().len(), 0);

    // The parent spawns a child with one command check and no intent
    // check; the host gets them for the child's create config.
    let spawned = spawn_turn(
        &opened,
        &setup,
        PROMPT,
        json!({
            "name": "fixer",
            "accept": [{ "kind": "command", "command": "pytest -q", "timeout_ms": 60000 }],
            "accept_intent": false, "accept_returns": 1,
        }),
    )
    .await;
    assert!(!spawned.starts_with("error:"), "{spawned}");
    let check = CheckSpec::Command {
        command: "pytest -q".to_owned(),
        expect: 0,
        timeout_ms: Some(60_000),
        protect: Vec::new(),
        strength: None,
    };
    let seed = AcceptanceSeed {
        checks: vec![check.clone()],
        max_returns: Some(1),
        intent: false,
    };
    let spawn = lock(&host.state).spawns[0].clone();
    assert_eq!(spawn.acceptance.as_ref(), Some(&seed));
    let row = read_children(&opened.harness, ROOT_CONVERSATION_ID, cx())
        .await
        .unwrap()
        .children
        .values()
        .last()
        .cloned()
        .expect("the spawn admitted a child");
    assert_eq!(
        super::children_verdicts(&opened.harness, ROOT_CONVERSATION_ID, cx())
            .await
            .unwrap(),
        ["child fixer: unverified (0/1 checks confirmed on its final state); it has not ended yet"]
    );

    // The child's session: the create config's checks are set before its
    // first run, with the parent as their owner.
    let config: AcceptanceSeed =
        serde_json::from_value(serde_json::to_value(&spawn.acceptance).unwrap()).unwrap();
    let child_faux = faux_provider(RegisterFauxProviderOptions::default());
    let child_models = create_models(CreateModelsOptions::default());
    child_models.set_provider(child_faux.provider.clone());
    let child_cell = HarnessCell::default();
    let child_requests = HostRequestRegistry::default();
    let checks = Arc::new(PassingChecks::default());
    let replies = Arc::new(Mutex::new(Vec::new()));
    let dir = tempfile::tempdir().unwrap();
    let registry = create_registry();
    registry
        .install(crate::durable::acceptance::acceptance_extension(
            child_cell.clone(),
            crate::durable::acceptance::Services {
                runner: Arc::clone(&checks) as Arc<dyn crate::autonomous::GateCommandRunner>,
                judge: Arc::new(NoJudge),
                breaker: Arc::new(StrongBreaker),
                attacker: Arc::new(UnrunAttacker),
            },
            dir.path().to_path_buf(),
            &child_requests,
            None,
        ))
        .unwrap();
    registry
        .install(child_tools(child_requests.clone(), Arc::clone(&replies)))
        .unwrap();
    let child = Harness::open(
        Arc::new(MemoryStorage::new()),
        HarnessOptions::new(child_models, Arc::new(registry)),
        cx(),
    )
    .await
    .unwrap();
    let child_root = child
        .root(
            RootOptions {
                agent: Some(AgentChange {
                    model: FieldChange::Set(ModelRef {
                        provider: "faux".to_owned(),
                        model_id: "faux-1".to_owned(),
                    }),
                    ..AgentChange::default()
                }),
                ..RootOptions::default()
            },
            cx(),
        )
        .await
        .unwrap();
    child_cell.set(child.clone(), child_root.clone());
    assert!(crate::durable::acceptance::seed_acceptance(
        &child,
        child_root.id(),
        &config,
        dir.path(),
        cx()
    )
    .await
    .unwrap());
    let set = crate::durable::acceptance::acceptance_state(&child, child_root.id(), cx())
        .await
        .unwrap();
    assert_eq!(
        (
            set.checks
                .iter()
                .map(|item| item.spec.clone())
                .collect::<Vec<_>>(),
            set.max_returns,
            set.revision
        ),
        (vec![check.clone()], 1, 1)
    );

    // The child's worker tries to drop its checks, works, and claims done.
    child_faux.set_responses(vec![
        call_tool("drop_checks"),
        call_tool("work"),
        answer("fixed"),
    ]);
    let submission = child_root
        .submit(
            InputSubmissionDraft {
                request_id: None,
                content: UserContent::Text("[task from parent]\n\nFix the flaky test".to_owned()),
                when_busy: None,
                origin: eukhe_types::input_origin::InputOrigin::User,
                entry: None,
            },
            cx(),
        )
        .await
        .unwrap();
    submission.wait(cx()).await.unwrap();
    child.wait_for_idle(cx()).await.unwrap();
    let refusals = lock(&replies).clone();
    assert_eq!(refusals.len(), 1);
    assert!(
        refusals[0].contains("only the task's owner sets its acceptance checks"),
        "{refusals:?}"
    );
    let judged = crate::durable::acceptance::acceptance_state(&child, child_root.id(), cx())
        .await
        .unwrap();
    assert_eq!(
        (judged.revision, judged.checks.len(), judged.label),
        (1, 1, AcceptanceLabel::ChecksPassedUnconfined)
    );
    assert_eq!(lock(&checks.commands).clone(), ["pytest -q"]);
    // The child's harness reads the verdict from its acceptance.
    let verdict = RlmChildVerdict::of(&judged).expect("the child has checks");
    assert_eq!(
        verdict,
        RlmChildVerdict {
            label: AcceptanceLabel::ChecksPassedUnconfined,
            confirmed: 1,
            checks: 1,
            open: Vec::new(),
        }
    );
    child.close(cx()).await.unwrap();

    // The child settles with that verdict: the parent reads it.
    lock(&host.state)
        .verdicts
        .insert(row.session_id.clone(), verdict);
    setup.faux.append_responses(vec![answer("noted")]);
    host.settle(
        &row.session_id,
        RlmChildRunState::Answered {
            answer_preview: Some("fixed".to_owned()),
        },
        None,
    );
    let task_id = row.task_id;
    eventually(|| async {
        row_of(&opened.harness, task_id)
            .await
            .is_some_and(|row| row.settled)
    })
    .await;
    opened.root.wait_for_idle(cx()).await.unwrap();
    assert_eq!(
        super::children_verdicts(&opened.harness, ROOT_CONVERSATION_ID, cx())
            .await
            .unwrap(),
        ["child fixer: checks passed, unconfined (1/1 checks confirmed on its final state)"]
    );
    let reports = user_texts(&opened.root, "[child-exited: no-reply child:fixer]").await;
    assert_eq!(reports.len(), 1, "{reports:?}");
    assert!(
        reports[0].ends_with(
            "Last assistant text: fixed\n\nAcceptance, checked by the harness on the child's final state: checks passed, unconfined (1/1 checks confirmed on its final state)"
        ),
        "{reports:?}"
    );
    let collected = handle(&opened, "rlm.collect", json!({})).await.unwrap();
    assert_eq!(
        collected["results"][0]["acceptance"],
        json!("checks passed, unconfined (1/1 checks confirmed on its final state)")
    );
    opened.harness.close(cx()).await.unwrap();
}
