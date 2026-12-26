//! Offline stand-in for the package services a retained transaction calls.
//! It records every call with its effect class, replays scripted solver output and
//! injects one interruption. It decides no package policy and never touches a
//! package database, daemon, process or the system clock.

pub mod effects;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub type Outcome<T> = Result<T, Failure>;

/// Independent, manually advanced seconds. Nothing in the double waits.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Clock(pub u64);

impl Clock {
    /// Moves only this clock and returns the new reading.
    pub fn advance(&mut self, seconds: u64) -> u64 { self.0 += seconds; self.0 }
}

/// Reads are counted apart from App stops, starting a tracked child and the
/// durable write itself.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Effect { Query, Stop, Dispatch, Write }

/// The service a call went to.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Part { Apt, Dpkg, Flatpak, Snapshot, Controller }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Call {
    pub part: Part,
    pub effect: Effect,
    pub tick: u64,
    pub detail: String,
}

/// One interruption at the first call labelled by the payload.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault { Before(&'static str), After(&'static str) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Failure { Interrupted(Fault), Refused(String) }

/// What the package database reports. A version it does not know stays unknown.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Installed {
    pub version: Option<String>,
}

/// The subset of a resolver `Action` the double carries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Action {
    pub package: String,
    pub old_version: Option<String>,
    pub version: Option<String>,
    pub purge: bool,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Scope { User, System }

/// One installed snapshot receipt. `serial` tells apart two receipts of the same
/// version and bytes; their content alone cannot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub serial: u64,
    pub app_id: String,
    pub package: String,
    pub release_version: String,
    pub content_digest: String,
    pub synced_files: Vec<String>,
    pub installed_at: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Channel { Public, GuiPrivate }

/// A synthetic requester. Only the channel that took the call supplies it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Context {
    pub owner: u32,
    pub session: String,
    pub grant: String,
    pub invocation: String,
}

/// Durable state, comparable before and after any sequence.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct State {
    pub installed: BTreeMap<String, Installed>,
    pub stopped: BTreeSet<String>,
    pub receipts: BTreeMap<String, Receipt>,
    pub flatpaks: BTreeMap<(Scope, String), String>,
}

#[derive(Debug, Default)]
pub struct Service {
    pub clock: Clock,
    scripts: BTreeMap<String, VecDeque<Vec<String>>>,
    state: State,
    log: Vec<Call>,
    bindings: BTreeMap<String, (Channel, Context)>,
    fault: Option<Fault>,
    serial: u64,
}

impl Service {
    /// Read-only views: durable state, the call log, an installed version, an App's receipt.
    pub fn state(&self) -> State { self.state.clone() }
    pub fn calls(&self) -> &[Call] { &self.log }
    pub fn status(&self, package: &str) -> Option<&Installed> { self.state.installed.get(package) }
    pub fn receipt(&self, app_id: &str) -> Option<&Receipt> { self.state.receipts.get(app_id) }

    /// Calls of one service in one effect class.
    pub fn count(&self, part: Part, effect: Effect) -> usize {
        self.log.iter().filter(|call| call.part == part && call.effect == effect).count()
    }

    /// Arranges an installed package. A version nobody reported stays unknown.
    pub fn install(&mut self, package: &str, version: Option<&str>) {
        self.state.installed.insert(package.into(), Installed { version: version.map(str::to_string) });
    }

    pub fn fault(&mut self, fault: Fault) { self.fault = Some(fault) }

    /// The old double is gone. Durable effects and their log stay; nothing runs again.
    pub fn restart(mut self) -> Self { self.fault = None; self }

    fn record(&mut self, part: Part, effect: Effect, detail: impl Into<String>) {
        self.log.push(Call { part, effect, tick: self.clock.0, detail: detail.into() });
    }

    /// Consumes the one fault when this is its labelled moment.
    fn checkpoint(&mut self, at: Fault) -> Outcome<()> {
        if self.fault == Some(at) {
            self.fault = None;
            return Err(Failure::Interrupted(at));
        }
        Ok(())
    }

    /// Queues the solver output the next `simulate(key)` returns.
    pub fn script(&mut self, key: &str, lines: &[impl AsRef<str>]) {
        let lines = lines.iter().map(|line| line.as_ref().to_string()).collect();
        self.scripts.entry(key.into()).or_default().push_back(lines);
    }

    /// Replays one scripted solve against the in-memory installed set.
    pub fn simulate(&mut self, key: &str) -> Outcome<Vec<Action>> {
        self.checkpoint(Fault::Before("simulate"))?;
        let lines = self.scripts.get_mut(key).and_then(VecDeque::pop_front)
            .ok_or_else(|| Failure::Refused(format!("no scripted solver output for {key}")))?;
        self.record(Part::Apt, Effect::Query, format!("simulate {key}: {}", lines.join("; ")));
        let actions = lines.iter().map(|line| self.action(line)).collect::<Outcome<_>>()?;
        self.checkpoint(Fault::After("simulate"))?;
        Ok(actions)
    }

    /// Parses one APT line. A bracketed version is only confirmed against memory;
    /// the line itself never supplies one.
    fn action(&self, line: &str) -> Outcome<Action> {
        let mut words = line.split_whitespace();
        let (Some(kind), Some(package)) = (words.next(), words.next()) else {
            return Err(Failure::Refused(format!("invalid APT simulation line {line:?}")));
        };
        let inside = |open: char, close: char| line.split_once(open).and_then(|(_, tail)| tail.split_once(close))
            .map(|(inner, _)| inner);
        let known = self.status(package).and_then(|state| state.version.as_deref());
        if inside('[', ']').is_some_and(|old| known.is_some_and(|installed| old != installed)) {
            return Err(Failure::Refused(format!("The installed package changed during concrete planning: {package}")));
        }
        let version = match (kind, inside('(', ')')) {
            ("Remv" | "Purg", _) => None,
            ("Inst", Some(body)) => body.split_whitespace().next().map(str::to_string),
            _ => return Err(Failure::Refused(format!("unsupported APT simulation line {line:?}"))),
        };
        Ok(Action { package: package.into(), old_version: known.map(str::to_string), version, purge: kind == "Purg" })
    }

    /// Stops one App: a process effect, not a package write.
    pub fn retire(&mut self, app_id: &str) -> Outcome<()> {
        self.checkpoint(Fault::Before("retire"))?;
        self.state.stopped.insert(app_id.into());
        self.record(Part::Controller, Effect::Stop, format!("retire {app_id}"));
        self.checkpoint(Fault::After("retire"))
    }

    /// Starts the tracked `apt-get` child. dpkg does the writes below.
    pub fn dispatch(&mut self, operation: &str, packages: &[&str]) -> Outcome<()> {
        self.checkpoint(Fault::Before("dispatch"))?;
        self.record(Part::Apt, Effect::Dispatch, format!("apt-get {operation} -- {}", packages.join(" ")));
        self.checkpoint(Fault::After("dispatch"))
    }

    /// The durable package write, as the database reports it afterwards.
    pub fn dpkg_apply(&mut self, action: &Action) -> Outcome<()> {
        self.checkpoint(Fault::Before("dpkg"))?;
        let detail = match &action.version {
            Some(version) => {
                self.install(&action.package, Some(version));
                format!("install {} {version}", action.package)
            }
            None => {
                self.state.installed.remove(&action.package);
                format!("{} {}", if action.purge { "purge" } else { "remove" }, action.package)
            }
        };
        self.record(Part::Dpkg, Effect::Write, detail);
        self.checkpoint(Fault::After("dpkg"))
    }

    /// Writes a new receipt and returns it together with the one it superseded.
    pub fn save_receipt(&mut self, app_id: &str, package: &str, version: &str, digest: &str)
        -> Outcome<(Receipt, Option<Receipt>)> {
        self.checkpoint(Fault::Before("receipt-save"))?;
        let previous = self.state.receipts.get(app_id).cloned();
        self.serial += 1;
        let receipt = Receipt {
            serial: self.serial, app_id: app_id.into(), package: package.into(),
            release_version: version.into(), content_digest: digest.into(), installed_at: self.clock.0,
            synced_files: vec![format!("/usr/local/share/applications/{app_id}.desktop")],
        };
        self.record(Part::Snapshot, Effect::Write, format!("receipt {app_id} #{}", receipt.serial));
        self.state.receipts.insert(app_id.into(), receipt.clone());
        self.checkpoint(Fault::After("receipt-save"))?;
        Ok((receipt, previous))
    }

    /// Removes every receipt of `package` with its synced files, one App at a time.
    pub fn remove_package(&mut self, package: &str) -> Outcome<Vec<Receipt>> {
        let app_ids: Vec<_> = self.state.receipts.values()
            .filter(|receipt| receipt.package == package).map(|receipt| receipt.app_id.clone()).collect();
        let mut removed = Vec::new();
        for app_id in app_ids {
            self.checkpoint(Fault::Before("receipt-remove"))?;
            let receipt = self.state.receipts.remove(&app_id)
                .ok_or_else(|| Failure::Refused(format!("no snapshot receipt for {app_id}")))?;
            self.record(Part::Snapshot, Effect::Write, format!(
                "receipt {app_id} #{} + {} synced files", receipt.serial, receipt.synced_files.len()));
            removed.push(receipt);
            self.checkpoint(Fault::After("receipt-remove"))?;
        }
        Ok(removed)
    }

    /// Read-only libflatpak query of the commit one installation holds.
    pub fn flatpak_commit(&mut self, scope: Scope, reference: &str) -> Outcome<Option<String>> {
        self.record(Part::Flatpak, Effect::Query, format!("commit {scope:?} {reference}"));
        Ok(self.state.flatpaks.get(&(scope, reference.into())).cloned())
    }

    /// Deploys into exactly one installation; user and system never share state.
    pub fn flatpak_deploy(&mut self, scope: Scope, reference: &str, commit: &str) -> Outcome<()> {
        self.checkpoint(Fault::Before("flatpak-deploy"))?;
        self.record(Part::Flatpak, Effect::Dispatch, format!("deploy {scope:?} {reference}"));
        self.state.flatpaks.insert((scope, reference.into()), commit.into());
        self.record(Part::Flatpak, Effect::Write, format!("commit {scope:?} {reference} {commit}"));
        self.checkpoint(Fault::After("flatpak-deploy"))
    }

    /// Retains who invoked `context` on `channel` and returns that binding.
    pub fn bind(&mut self, channel: Channel, context: Context) -> String {
        let binding = format!("{channel:?} {} {} {} {}", context.owner, context.session, context.grant, context.invocation);
        self.bindings.insert(binding.clone(), (channel, context));
        binding
    }

    /// What one caller sees: its own channel's contexts for that invocation.
    pub fn contexts(&self, channel: Channel, invocation: &str) -> Vec<Context> {
        self.retained(invocation).into_iter().filter(|(bound, _)| *bound == channel).map(|(_, context)| context).collect()
    }

    /// Every retained context behind one invocation number. Correlation only.
    pub fn retained(&self, invocation: &str) -> Vec<(Channel, Context)> {
        self.bindings.values().filter(|(_, context)| context.invocation == invocation).cloned().collect()
    }
}
