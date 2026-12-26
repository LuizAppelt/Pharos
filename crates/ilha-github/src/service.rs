use crate::actions::{
    approve_pr, checkout_pr_locally, open_in_browser_with_runner, rerun_failed_checks,
};
use crate::error::GithubError;
use crate::gh_api::{check_auth_status, fetch_repo_dashboard, fetch_user_inbox, now_epoch_ms};
use crate::git_local::{inspect_local_repo, validate_repo_slug};
use crate::models::{
    AuthStatus, GithubModuleSnapshot, LocalRepoStatus, QuickActionOutcome, RepoDashboard,
    TrackSource, TrackedWorkspace, UserInbox,
};
use crate::runner::{CommandRunner, ProcessCommandRunner};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Configurable TTL durations for local Git and remote GitHub API caches.
#[derive(Debug, Clone)]
pub struct CacheConfig {
    pub local_repo_ttl: Duration,
    pub repo_dashboard_ttl: Duration,
    pub inbox_ttl: Duration,
    pub auth_ttl: Duration,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            local_repo_ttl: Duration::from_secs(5),
            repo_dashboard_ttl: Duration::from_secs(45),
            inbox_ttl: Duration::from_secs(45),
            auth_ttl: Duration::from_secs(120),
        }
    }
}

/// Deterministic time-to-live cache with stale-entry fallback for offline mode.
#[derive(Debug, Clone)]
pub struct TtlCache<K, V> {
    entries: HashMap<K, CacheEntry<V>>,
}

#[derive(Debug, Clone)]
struct CacheEntry<V> {
    value: V,
    inserted_at: Instant,
}

impl<K, V> Default for TtlCache<K, V> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash, V: Clone> TtlCache<K, V> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns a reference to the cached value if its age at `now` is strictly less than `ttl`.
    pub fn get_fresh(&self, key: &K, ttl: Duration, now: Instant) -> Option<&V> {
        let entry = self.entries.get(key)?;
        if now.saturating_duration_since(entry.inserted_at) < ttl {
            Some(&entry.value)
        } else {
            None
        }
    }

    /// Returns a reference to the cached value even if expired (used for offline resilience).
    pub fn get_stale(&self, key: &K) -> Option<&V> {
        self.entries.get(key).map(|e| &e.value)
    }

    pub fn insert(&mut self, key: K, value: V, now: Instant) {
        self.entries.insert(
            key,
            CacheEntry {
                value,
                inserted_at: now,
            },
        );
    }

    pub fn invalidate(&mut self, key: &K) {
        self.entries.remove(key);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Registry of tracked local Git workspaces (from active AI agent sessions and user pins)
/// plus user-pinned remote GitHub `owner/repo` slugs.
#[derive(Debug, Clone, Default)]
pub struct WorkspaceRegistry {
    agent_paths: BTreeSet<PathBuf>,
    pinned_paths: BTreeSet<PathBuf>,
    pinned_repos: BTreeSet<String>,
}

impl WorkspaceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the set of active AI agent session workspace directories.
    pub fn sync_agent_workspaces(&mut self, active_paths: &[PathBuf]) {
        self.agent_paths.clear();
        for path in active_paths {
            self.agent_paths.insert(normalize_path_key(path));
        }
    }

    /// Adds a single active AI agent session workspace directory.
    pub fn add_agent_workspace(&mut self, path: impl Into<PathBuf>) {
        self.agent_paths.insert(normalize_path_key(&path.into()));
    }

    /// Removes a single AI agent session workspace directory.
    pub fn remove_agent_workspace(&mut self, path: &Path) {
        self.agent_paths.remove(&normalize_path_key(path));
    }

    /// Pins a local workspace path so it remains tracked even when no agent session is active.
    pub fn pin_workspace(&mut self, path: impl Into<PathBuf>) {
        self.pinned_paths.insert(normalize_path_key(&path.into()));
    }

    /// Unpins a local workspace path.
    pub fn unpin_workspace(&mut self, path: &Path) {
        self.pinned_paths.remove(&normalize_path_key(path));
    }

    /// Pins a GitHub `owner/repo` slug directly.
    pub fn pin_repo(&mut self, repo_slug: &str) -> Result<(), GithubError> {
        let valid = validate_repo_slug(repo_slug)?;
        self.pinned_repos.insert(valid);
        Ok(())
    }

    /// Unpins a GitHub `owner/repo` slug.
    pub fn unpin_repo(&mut self, repo_slug: &str) {
        let trimmed = repo_slug.trim();
        self.pinned_repos.remove(trimmed);
    }

    pub fn agent_workspaces(&self) -> &BTreeSet<PathBuf> {
        &self.agent_paths
    }

    pub fn pinned_workspaces(&self) -> &BTreeSet<PathBuf> {
        &self.pinned_paths
    }

    pub fn pinned_repos(&self) -> &BTreeSet<String> {
        &self.pinned_repos
    }

    /// Returns all unique tracked local paths alongside their [`TrackSource`].
    pub fn tracked_local_paths(&self) -> Vec<(PathBuf, TrackSource)> {
        let mut combined: BTreeMap<PathBuf, TrackSource> = BTreeMap::new();
        for p in &self.agent_paths {
            combined.insert(p.clone(), TrackSource::AgentSession);
        }
        for p in &self.pinned_paths {
            combined
                .entry(p.clone())
                .and_modify(|src| *src = merge_track_source(*src, TrackSource::UserPinned))
                .or_insert(TrackSource::UserPinned);
        }
        combined.into_iter().collect()
    }
}

fn normalize_path_key(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        path.to_path_buf()
    } else {
        PathBuf::from(trimmed)
    }
}

fn merge_track_source(a: TrackSource, b: TrackSource) -> TrackSource {
    if a == b {
        a
    } else {
        TrackSource::Both
    }
}

/// Stateless client wrapping a [`CommandRunner`] with ergonomic methods for
/// local Git inspection, GitHub dashboard/inbox queries, and quick actions.
#[derive(Debug, Clone)]
pub struct GithubClient<R: CommandRunner = ProcessCommandRunner> {
    runner: R,
}

impl Default for GithubClient<ProcessCommandRunner> {
    fn default() -> Self {
        Self {
            runner: ProcessCommandRunner::default(),
        }
    }
}

impl<R: CommandRunner> GithubClient<R> {
    pub fn new(runner: R) -> Self {
        Self { runner }
    }

    pub fn runner(&self) -> &R {
        &self.runner
    }

    pub fn check_auth_status(&self) -> AuthStatus {
        check_auth_status(&self.runner)
    }

    pub fn inspect_local_repo(&self, path: &Path) -> Result<LocalRepoStatus, GithubError> {
        inspect_local_repo(&self.runner, path)
    }

    pub fn fetch_repo_dashboard(&self, repo_slug: &str) -> Result<RepoDashboard, GithubError> {
        fetch_repo_dashboard(&self.runner, repo_slug)
    }

    pub fn fetch_user_inbox(&self) -> Result<UserInbox, GithubError> {
        fetch_user_inbox(&self.runner)
    }

    pub fn approve_pr(
        &self,
        repo: &str,
        pr_number: u64,
        comment: Option<&str>,
    ) -> Result<(), GithubError> {
        approve_pr(&self.runner, repo, pr_number, comment)
    }

    pub fn rerun_failed_checks(&self, repo: &str, run_id: u64) -> Result<(), GithubError> {
        rerun_failed_checks(&self.runner, repo, run_id)
    }

    pub fn checkout_pr_locally(
        &self,
        repo_path: &Path,
        pr_number: u64,
    ) -> Result<(), GithubError> {
        checkout_pr_locally(&self.runner, repo_path, pr_number)
    }

    pub fn open_in_browser(&self, url: &str) -> Result<(), GithubError> {
        open_in_browser_with_runner(&self.runner, url)
    }
}

/// Stateful GitHub & local Git service combining [`WorkspaceRegistry`], [`TtlCache`],
/// and resilient unauthenticated/offline fallback.
pub struct GithubService<R: CommandRunner = ProcessCommandRunner> {
    client: GithubClient<R>,
    config: CacheConfig,
    registry: WorkspaceRegistry,
    auth_cache: TtlCache<(), AuthStatus>,
    local_repo_cache: TtlCache<PathBuf, LocalRepoStatus>,
    dashboard_cache: TtlCache<String, RepoDashboard>,
    inbox_cache: TtlCache<(), UserInbox>,
    last_snapshot: GithubModuleSnapshot,
}

impl Default for GithubService<ProcessCommandRunner> {
    fn default() -> Self {
        Self::new(ProcessCommandRunner::default())
    }
}

impl<R: CommandRunner> GithubService<R> {
    pub fn new(runner: R) -> Self {
        Self::with_config(runner, CacheConfig::default())
    }

    pub fn with_config(runner: R, config: CacheConfig) -> Self {
        Self {
            client: GithubClient::new(runner),
            config,
            registry: WorkspaceRegistry::new(),
            auth_cache: TtlCache::new(),
            local_repo_cache: TtlCache::new(),
            dashboard_cache: TtlCache::new(),
            inbox_cache: TtlCache::new(),
            last_snapshot: GithubModuleSnapshot::default(),
        }
    }

    pub fn client(&self) -> &GithubClient<R> {
        &self.client
    }

    pub fn config(&self) -> &CacheConfig {
        &self.config
    }

    pub fn registry(&self) -> &WorkspaceRegistry {
        &self.registry
    }

    pub fn registry_mut(&mut self) -> &mut WorkspaceRegistry {
        &mut self.registry
    }

    pub fn last_snapshot(&self) -> &GithubModuleSnapshot {
        &self.last_snapshot
    }

    pub fn sync_agent_workspaces(&mut self, active_paths: &[PathBuf]) {
        self.registry.sync_agent_workspaces(active_paths);
    }

    pub fn pin_repo(&mut self, repo_slug: &str) -> Result<(), GithubError> {
        self.registry.pin_repo(repo_slug)
    }

    pub fn unpin_repo(&mut self, repo_slug: &str) {
        self.registry.unpin_repo(repo_slug);
    }

    pub fn pin_workspace(&mut self, path: impl Into<PathBuf>) {
        self.registry.pin_workspace(path);
    }

    pub fn unpin_workspace(&mut self, path: &Path) {
        self.registry.unpin_workspace(path);
    }

    pub fn invalidate_all_caches(&mut self) {
        self.auth_cache.clear();
        self.local_repo_cache.clear();
        self.dashboard_cache.clear();
        self.inbox_cache.clear();
    }

    /// Approves a PR and invalidates cached dashboard/inbox data for `repo`.
    pub fn approve_pr(
        &mut self,
        repo: &str,
        pr_number: u64,
        comment: Option<&str>,
    ) -> Result<(), GithubError> {
        let valid_repo = validate_repo_slug(repo)?;
        self.client.approve_pr(&valid_repo, pr_number, comment)?;
        self.dashboard_cache.invalidate(&valid_repo);
        self.inbox_cache.clear();
        Ok(())
    }

    /// Reruns failed workflow jobs and invalidates cached dashboard data for `repo`.
    pub fn rerun_failed_checks(&mut self, repo: &str, run_id: u64) -> Result<(), GithubError> {
        let valid_repo = validate_repo_slug(repo)?;
        self.client.rerun_failed_checks(&valid_repo, run_id)?;
        self.dashboard_cache.invalidate(&valid_repo);
        Ok(())
    }

    /// Checks out a PR locally and invalidates local Git status cache entries.
    pub fn checkout_pr_locally(
        &mut self,
        repo_path: &Path,
        pr_number: u64,
    ) -> Result<(), GithubError> {
        self.client.checkout_pr_locally(repo_path, pr_number)?;
        self.local_repo_cache.clear();
        Ok(())
    }

    /// Validates `url` (`https://github.com/...`) and launches it in the browser.
    pub fn open_in_browser(&self, url: &str) -> Result<(), GithubError> {
        self.client.open_in_browser(url)
    }

    /// Refreshes all tracked local Git repos, repo dashboards, and user inbox using
    /// the current [`Instant`] and configured TTL caches. Never panics.
    pub fn refresh(&mut self) -> GithubModuleSnapshot {
        self.refresh_at(Instant::now())
    }

    /// Deterministic clock-injected refresh used by `refresh()` and unit tests.
    pub fn refresh_at(&mut self, now: Instant) -> GithubModuleSnapshot {
        let mut last_error: Option<String> = None;
        let mut using_stale_cache = false;

        // 1. Inspect tracked local workspace paths (works even offline or without `gh`!).
        let local_paths = self.registry.tracked_local_paths();
        let mut by_git_root: BTreeMap<PathBuf, (LocalRepoStatus, TrackSource)> = BTreeMap::new();

        for (path, source) in local_paths {
            let repo_status = if let Some(cached) =
                self.local_repo_cache
                    .get_fresh(&path, self.config.local_repo_ttl, now)
            {
                Some(cached.clone())
            } else {
                match self.client.inspect_local_repo(&path) {
                    Ok(status) => {
                        self.local_repo_cache.insert(path.clone(), status.clone(), now);
                        Some(status)
                    }
                    Err(GithubError::NotAGitRepository { .. }) => None,
                    Err(err) => {
                        last_error = Some(err.to_string());
                        self.local_repo_cache.get_stale(&path).cloned()
                    }
                }
            };

            if let Some(status) = repo_status {
                let root_key = status.git_root.clone();
                by_git_root
                    .entry(root_key)
                    .and_modify(|(_, existing_src)| {
                        *existing_src = merge_track_source(*existing_src, source);
                    })
                    .or_insert((status, source));
            }
        }

        let mut local_repos = Vec::with_capacity(by_git_root.len());
        let mut tracked_workspaces = Vec::new();
        let mut repo_slugs_with_source: BTreeMap<String, TrackSource> = BTreeMap::new();

        for (_, (status, mut src)) in by_git_root {
            if let Some(slug) = &status.repo_slug {
                if self.registry.pinned_repos().contains(slug) {
                    src = merge_track_source(src, TrackSource::UserPinned);
                }
                repo_slugs_with_source
                    .entry(slug.clone())
                    .and_modify(|existing| *existing = merge_track_source(*existing, src))
                    .or_insert(src);
            }
            tracked_workspaces.push(TrackedWorkspace {
                local_path: Some(status.git_root.clone()),
                repo_slug: status.repo_slug.clone(),
                source: src,
            });
            local_repos.push(status);
        }

        for pinned_slug in self.registry.pinned_repos() {
            if !repo_slugs_with_source.contains_key(pinned_slug) {
                repo_slugs_with_source.insert(pinned_slug.clone(), TrackSource::UserPinned);
                tracked_workspaces.push(TrackedWorkspace {
                    local_path: None,
                    repo_slug: Some(pinned_slug.clone()),
                    source: TrackSource::UserPinned,
                });
            }
        }

        // 2. Check GitHub authentication state (cached by `auth_ttl`).
        let mut auth_status = if let Some(cached_auth) =
            self.auth_cache.get_fresh(&(), self.config.auth_ttl, now)
        {
            cached_auth.clone()
        } else {
            let probed = self.client.check_auth_status();
            self.auth_cache.insert((), probed.clone(), now);
            probed
        };

        // 3. Fetch remote repo dashboards & user inbox when authenticated.
        let mut repo_dashboards = Vec::new();
        let mut inbox = UserInbox::default();

        if auth_status.is_authenticated() {
            for slug in repo_slugs_with_source.keys() {
                if !auth_status.is_authenticated() {
                    break;
                }

                if let Some(fresh) =
                    self.dashboard_cache
                        .get_fresh(slug, self.config.repo_dashboard_ttl, now)
                {
                    repo_dashboards.push(fresh.clone());
                    continue;
                }

                match self.client.fetch_repo_dashboard(slug) {
                    Ok(dash) => {
                        self.dashboard_cache.insert(slug.clone(), dash.clone(), now);
                        repo_dashboards.push(dash);
                    }
                    Err(GithubError::Offline { details }) => {
                        auth_status = AuthStatus::Offline;
                        self.auth_cache.insert((), AuthStatus::Offline, now);
                        last_error = Some(details);
                    }
                    Err(GithubError::Unauthenticated { details }) => {
                        auth_status = AuthStatus::Unauthenticated;
                        self.auth_cache
                            .insert((), AuthStatus::Unauthenticated, now);
                        last_error = Some(details);
                    }
                    Err(GithubError::GhMissing) => {
                        auth_status = AuthStatus::GhMissing;
                        self.auth_cache.insert((), AuthStatus::GhMissing, now);
                    }
                    Err(err) => {
                        last_error = Some(err.to_string());
                        if let Some(stale) = self.dashboard_cache.get_stale(slug) {
                            using_stale_cache = true;
                            repo_dashboards.push(stale.clone());
                        }
                    }
                }
            }

            if auth_status.is_authenticated() {
                if let Some(fresh_inbox) = self.inbox_cache.get_fresh(&(), self.config.inbox_ttl, now)
                {
                    inbox = fresh_inbox.clone();
                } else {
                    match self.client.fetch_user_inbox() {
                        Ok(fetched_inbox) => {
                            self.inbox_cache.insert((), fetched_inbox.clone(), now);
                            inbox = fetched_inbox;
                        }
                        Err(GithubError::Offline { details }) => {
                            auth_status = AuthStatus::Offline;
                            self.auth_cache.insert((), AuthStatus::Offline, now);
                            last_error = Some(details);
                        }
                        Err(GithubError::Unauthenticated { details }) => {
                            auth_status = AuthStatus::Unauthenticated;
                            self.auth_cache
                                .insert((), AuthStatus::Unauthenticated, now);
                            last_error = Some(details);
                        }
                        Err(GithubError::GhMissing) => {
                            auth_status = AuthStatus::GhMissing;
                            self.auth_cache.insert((), AuthStatus::GhMissing, now);
                        }
                        Err(err) => {
                            last_error = Some(err.to_string());
                            if let Some(stale_inbox) = self.inbox_cache.get_stale(&()) {
                                using_stale_cache = true;
                                inbox = stale_inbox.clone();
                            }
                        }
                    }
                }
            }
        }

        // 4. Offline resilience: fill missing dashboards/inbox from last known stale cache.
        if auth_status == AuthStatus::Offline {
            let mut present: BTreeSet<String> =
                repo_dashboards.iter().map(|d| d.repo.clone()).collect();
            for slug in repo_slugs_with_source.keys() {
                if !present.contains(slug) {
                    if let Some(stale) = self.dashboard_cache.get_stale(slug) {
                        using_stale_cache = true;
                        repo_dashboards.push(stale.clone());
                        present.insert(slug.clone());
                    }
                }
            }
            if inbox.notifications.is_empty() {
                if let Some(stale_inbox) = self.inbox_cache.get_stale(&()) {
                    if !stale_inbox.notifications.is_empty() {
                        using_stale_cache = true;
                    }
                    inbox = stale_inbox.clone();
                }
            }
        }

        let snapshot = GithubModuleSnapshot {
            auth_status,
            tracked_workspaces,
            local_repos,
            repo_dashboards,
            inbox,
            using_stale_cache,
            last_error,
            updated_at_ms: now_epoch_ms(),
        };
        self.last_snapshot = snapshot.clone();
        snapshot
    }
}

enum PollerCommand {
    Refresh,
    SyncAgentWorkspaces(Vec<PathBuf>),
    PinRepo(String),
    UnpinRepo(String),
    PinWorkspace(PathBuf),
    UnpinWorkspace(PathBuf),
    ApprovePr {
        repo: String,
        pr_number: u64,
        comment: Option<String>,
    },
    RerunFailedChecks {
        repo: String,
        run_id: u64,
    },
    CheckoutPrLocally {
        repo_path: PathBuf,
        pr_number: u64,
    },
    OpenInBrowser {
        url: String,
    },
    Shutdown,
}

/// Non-blocking background thread controller for [`GithubService`].
///
/// Ensures the UI render thread can read [`GithubPoller::snapshot`] in O(1) time
/// and dispatch refresh/action commands without EVER blocking on `gh` or `git`.
pub struct GithubPoller {
    tx: Sender<PollerCommand>,
    snapshot: Arc<RwLock<GithubModuleSnapshot>>,
    outcomes: Arc<Mutex<Vec<QuickActionOutcome>>>,
    worker: Option<JoinHandle<()>>,
}

impl GithubPoller {
    /// Spawns the background polling worker thread with the given `poll_interval`.
    pub fn start<R>(mut service: GithubService<R>, poll_interval: Duration) -> Self
    where
        R: CommandRunner + 'static,
    {
        let (tx, rx) = mpsc::channel::<PollerCommand>();
        let snapshot = Arc::new(RwLock::new(service.last_snapshot().clone()));
        let outcomes = Arc::new(Mutex::new(Vec::new()));

        let snap_writer = Arc::clone(&snapshot);
        let outcomes_writer = Arc::clone(&outcomes);
        let effective_interval = if poll_interval.is_zero() {
            Duration::from_secs(30)
        } else {
            poll_interval
        };

        let handle = thread::Builder::new()
            .name("ilha-github-poller".to_string())
            .spawn(move || {
                // Perform initial refresh immediately on the background worker.
                write_snapshot(&snap_writer, service.refresh());

                loop {
                    match rx.recv_timeout(effective_interval) {
                        Ok(PollerCommand::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                            break;
                        }
                        Err(RecvTimeoutError::Timeout) => {
                            write_snapshot(&snap_writer, service.refresh());
                        }
                        Ok(cmd) => {
                            if handle_poller_command(&mut service, cmd, &outcomes_writer) {
                                break;
                            }
                            write_snapshot(&snap_writer, service.refresh());
                        }
                    }
                }
            });

        let worker = handle.ok();

        Self {
            tx,
            snapshot,
            outcomes,
            worker,
        }
    }

    /// Reads the latest cached [`GithubModuleSnapshot`] without blocking on any CLI process.
    pub fn snapshot(&self) -> GithubModuleSnapshot {
        match self.snapshot.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Drains any completed quick-action results accumulated since the last call.
    pub fn drain_action_outcomes(&self) -> Vec<QuickActionOutcome> {
        match self.outcomes.lock() {
            Ok(mut guard) => std::mem::take(&mut *guard),
            Err(poisoned) => std::mem::take(&mut *poisoned.into_inner()),
        }
    }

    /// Triggers an immediate asynchronous refresh on the background worker.
    pub fn request_refresh(&self) {
        let _ = self.tx.send(PollerCommand::Refresh);
    }

    /// Updates the set of active AI agent workspace directories and refreshes asynchronously.
    pub fn sync_agent_workspaces(&self, active_paths: Vec<PathBuf>) {
        let _ = self
            .tx
            .send(PollerCommand::SyncAgentWorkspaces(active_paths));
    }

    pub fn pin_repo(&self, repo_slug: impl Into<String>) {
        let _ = self.tx.send(PollerCommand::PinRepo(repo_slug.into()));
    }

    pub fn unpin_repo(&self, repo_slug: impl Into<String>) {
        let _ = self.tx.send(PollerCommand::UnpinRepo(repo_slug.into()));
    }

    pub fn pin_workspace(&self, path: impl Into<PathBuf>) {
        let _ = self.tx.send(PollerCommand::PinWorkspace(path.into()));
    }

    pub fn unpin_workspace(&self, path: impl Into<PathBuf>) {
        let _ = self.tx.send(PollerCommand::UnpinWorkspace(path.into()));
    }

    pub fn approve_pr(&self, repo: impl Into<String>, pr_number: u64, comment: Option<String>) {
        let _ = self.tx.send(PollerCommand::ApprovePr {
            repo: repo.into(),
            pr_number,
            comment,
        });
    }

    pub fn rerun_failed_checks(&self, repo: impl Into<String>, run_id: u64) {
        let _ = self.tx.send(PollerCommand::RerunFailedChecks {
            repo: repo.into(),
            run_id,
        });
    }

    pub fn checkout_pr_locally(&self, repo_path: impl Into<PathBuf>, pr_number: u64) {
        let _ = self.tx.send(PollerCommand::CheckoutPrLocally {
            repo_path: repo_path.into(),
            pr_number,
        });
    }

    pub fn open_in_browser(&self, url: impl Into<String>) {
        let _ = self
            .tx
            .send(PollerCommand::OpenInBrowser { url: url.into() });
    }

    /// Signals the background worker to stop and waits for clean shutdown.
    pub fn stop(&mut self) {
        let _ = self.tx.send(PollerCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GithubPoller {
    fn drop(&mut self) {
        self.stop();
    }
}

fn write_snapshot(slot: &Arc<RwLock<GithubModuleSnapshot>>, next: GithubModuleSnapshot) {
    match slot.write() {
        Ok(mut guard) => *guard = next,
        Err(poisoned) => *poisoned.into_inner() = next,
    }
}

fn push_outcome(slot: &Arc<Mutex<Vec<QuickActionOutcome>>>, outcome: QuickActionOutcome) {
    match slot.lock() {
        Ok(mut guard) => guard.push(outcome),
        Err(poisoned) => poisoned.into_inner().push(outcome),
    }
}

/// Processes a single command; returns `true` if the worker should shut down.
fn handle_poller_command<R: CommandRunner>(
    service: &mut GithubService<R>,
    cmd: PollerCommand,
    outcomes: &Arc<Mutex<Vec<QuickActionOutcome>>>,
) -> bool {
    match cmd {
        PollerCommand::Shutdown => return true,
        PollerCommand::Refresh => {}
        PollerCommand::SyncAgentWorkspaces(paths) => {
            service.sync_agent_workspaces(&paths);
        }
        PollerCommand::PinRepo(slug) => {
            if let Err(err) = service.pin_repo(&slug) {
                push_outcome(
                    outcomes,
                    QuickActionOutcome {
                        action: format!("pin_repo:{slug}"),
                        success: false,
                        message: err.to_string(),
                    },
                );
            }
        }
        PollerCommand::UnpinRepo(slug) => {
            service.unpin_repo(&slug);
        }
        PollerCommand::PinWorkspace(path) => {
            service.pin_workspace(path);
        }
        PollerCommand::UnpinWorkspace(path) => {
            service.unpin_workspace(&path);
        }
        PollerCommand::ApprovePr {
            repo,
            pr_number,
            comment,
        } => {
            let res = service.approve_pr(&repo, pr_number, comment.as_deref());
            push_outcome(
                outcomes,
                 result_to_outcome(
                    format!("approve_pr:{repo}#{pr_number}"),
                    res,
                    format!("Approved PR #{pr_number} in {repo}"),
                ),
            );
        }
        PollerCommand::RerunFailedChecks { repo, run_id } => {
            let res = service.rerun_failed_checks(&repo, run_id);
            push_outcome(
                outcomes,
                result_to_outcome(
                    format!("rerun_failed_checks:{repo}:{run_id}"),
                    res,
                    format!("Triggered rerun of failed checks for run {run_id}"),
                ),
            );
        }
        PollerCommand::CheckoutPrLocally {
            repo_path,
            pr_number,
        } => {
            let res = service.checkout_pr_locally(&repo_path, pr_number);
            push_outcome(
                outcomes,
                result_to_outcome(
                    format!("checkout_pr_locally:#{pr_number}"),
                    res,
                    format!("Checked out PR #{pr_number} in {}", repo_path.display()),
                ),
            );
        }
        PollerCommand::OpenInBrowser { url } => {
            let res = service.open_in_browser(&url);
            push_outcome(
                outcomes,
                result_to_outcome(
                    "open_in_browser".to_string(),
                    res,
                    format!("Opened {url}"),
                ),
            );
        }
    }
    false
}

fn result_to_outcome(
    action: String,
    res: Result<(), GithubError>,
    ok_msg: String,
) -> QuickActionOutcome {
    match res {
        Ok(()) => QuickActionOutcome {
            action,
            success: true,
            message: ok_msg,
        },
        Err(err) => QuickActionOutcome {
            action,
            success: false,
            message: err.to_string(),
        },
    }
}
