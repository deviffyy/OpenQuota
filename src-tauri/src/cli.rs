use crate::{
    models::{
        MetricSource, MetricValueKind, ProviderDefinition, ProviderLayout, ProviderSnapshot,
        QuotaFormat,
    },
    policy::STALE_AFTER,
    providers::{cached, is_account_provider_id, provider_family},
    storage::{Storage, StorageError},
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::{fmt::Write as _, io::Write as _, path::Path};

const HELP:&str="OpenQuota\n  openquota usage [provider] [--json]\n  openquota --version\n\nRead the last measurements for enabled accounts. Open the desktop app to refresh.";
#[derive(Debug, PartialEq)]
struct Request {
    family: Option<String>,
    json: bool,
}

fn parse(args: &[&str]) -> Result<Request, ()> {
    let ["usage", rest @ ..] = args else {
        return Err(());
    };
    let mut request = Request {
        family: None,
        json: false,
    };
    for arg in rest {
        match *arg {
            "--json" if !request.json => request.json = true,
            name if request.family.is_none()
                && cached::definitions()
                    .iter()
                    .any(|p| p.id.eq_ignore_ascii_case(name)) =>
            {
                request.family = Some(name.to_ascii_lowercase());
            }
            _ => return Err(()),
        }
    }
    Ok(request)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    schema_version: u8,
    accounts: Vec<Account>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    provider: String,
    account: usize,
    refreshed_at: Option<DateTime<Utc>>,
    stale: bool,
    quotas: Vec<Quota>,
    values: Vec<Value>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Quota {
    metric: String,
    used_percent: f64,
    resets_at: Option<DateTime<Utc>>,
    period_seconds: u64,
    format: QuotaFormat,
    used_value: Option<f64>,
    limit_value: Option<f64>,
    estimated: bool,
}

#[derive(Serialize)]
struct Value {
    metric: String,
    number: f64,
    kind: MetricValueKind,
    estimated: bool,
}

// Only expose metric names from the built-in catalog and numeric observations.
// Provider responses, local names and account IDs must never reach stdout.
fn account(
    layout: &ProviderLayout,
    definition: &ProviderDefinition,
    index: usize,
    snapshot: Option<ProviderSnapshot>,
    now: DateTime<Utc>,
) -> Account {
    let snapshot = snapshot.filter(|s| s.provider_id == layout.id && s.refreshed_at <= now);
    let mut output = Account {
        provider: definition.id.clone(),
        account: index,
        refreshed_at: snapshot.as_ref().map(|s| s.refreshed_at),
        stale: snapshot
            .as_ref()
            .is_some_and(|s| now - s.refreshed_at >= STALE_AFTER),
        quotas: Vec::new(),
        values: Vec::new(),
    };
    let Some(snapshot) = snapshot else {
        return output;
    };
    for selected in layout.metrics.iter().filter(|m| m.enabled) {
        let Some(key) = selected
            .id
            .strip_prefix(&layout.id)
            .and_then(|id| id.strip_prefix('.'))
        else {
            continue;
        };
        let Some(metric) = definition
            .metrics
            .iter()
            .find(|m| m.id.split_once('.').is_some_and(|(_, id)| id == key))
        else {
            continue;
        };
        let Some(source) = metric.source.source_id() else {
            continue;
        };
        if matches!(
            metric.source,
            MetricSource::Quota { .. } | MetricSource::QuotaOrValue { .. }
        ) {
            if let Some(q) = snapshot.quotas.iter().find(|q| q.id == source) {
                if q.resets_at.is_some_and(|reset| reset <= now) {
                    continue;
                }
                output.quotas.push(Quota {
                    metric: source.to_owned(),
                    used_percent: q.used_percent,
                    resets_at: q.resets_at,
                    period_seconds: q.period_seconds,
                    format: q.format,
                    used_value: q.used_value,
                    limit_value: q.limit_value,
                    estimated: q.estimated,
                });
                continue;
            }
        }
        if matches!(
            metric.source,
            MetricSource::Value { .. } | MetricSource::QuotaOrValue { .. }
        ) {
            if let Some(row) = snapshot.value_metrics.iter().find(|v| v.id == source) {
                output.values.extend(row.values.iter().map(|v| Value {
                    metric: source.to_owned(),
                    number: v.number,
                    kind: v.kind,
                    estimated: v.estimated,
                }));
            }
        }
    }
    output
}

impl Report {
    fn new(accounts: Vec<Account>) -> Self {
        Self {
            schema_version: 1,
            accounts,
        }
    }

    fn text(&self) -> String {
        let mut result = String::new();
        for account in &self.accounts {
            let status = match account.refreshed_at {
                None => "unavailable".to_owned(),
                Some(at) => format!(
                    "{}{}",
                    at.to_rfc3339(),
                    if account.stale { " (stale)" } else { "" }
                ),
            };
            let _ = writeln!(
                result,
                "{} #{}  {}",
                account.provider, account.account, status
            );
            for q in &account.quotas {
                let _ = write!(
                    result,
                    "  {}  {:.1}% left",
                    q.metric,
                    (100.0 - q.used_percent).clamp(0.0, 100.0)
                );
                if q.estimated {
                    result.push_str(" (estimated)");
                }
                if let Some(reset) = q.resets_at {
                    let _ = write!(result, "  resets {}", reset.to_rfc3339());
                }
                result.push('\n');
            }
            for v in &account.values {
                let unit = if v.kind == MetricValueKind::Dollars {
                    "$"
                } else {
                    ""
                };
                let _ = writeln!(
                    result,
                    "  {}  {unit}{}{}",
                    v.metric,
                    v.number,
                    if v.estimated { " (estimated)" } else { "" }
                );
            }
        }
        if result.is_empty() {
            result.push_str("No enabled accounts with saved usage.\n");
        }
        result
    }
}

fn read(path: &Path, request: &Request, now: DateTime<Utc>) -> Result<Report, StorageError> {
    if !path.try_exists().map_err(StorageError::CreateDirectory)? {
        return Ok(Report::new(Vec::new()));
    }
    let storage = Storage::open_read_only(path)?;
    crate::provider_environment::initialize(storage.load_provider_environment()?);
    let Some(settings) = storage.load_settings()? else {
        return Ok(Report::new(Vec::new()));
    };
    let mut accounts = Vec::new();
    for definition in cached::definitions() {
        let family = definition.id.as_str();
        if request
            .family
            .as_ref()
            .is_some_and(|filter| filter != family)
        {
            continue;
        }
        let layouts: Vec<_> = settings
            .providers
            .iter()
            .filter(|p| {
                p.enabled
                    && provider_family(&p.id) == family
                    && (p.id == family || is_account_provider_id(&p.id))
            })
            .collect();
        if layouts.is_empty() {
            continue;
        }
        let mut readings = cached::read(&storage, family, &layouts, now)?;
        for (i, layout) in layouts
            .into_iter()
            .filter(|p| !readings.covered || p.id != family)
            .enumerate()
        {
            accounts.push(account(
                layout,
                &definition,
                i + 1,
                readings.snapshots.remove(&layout.id),
                now,
            ));
        }
    }
    accounts.sort_by_key(|a| {
        settings
            .providers
            .iter()
            .position(|p| p.enabled && provider_family(&p.id) == a.provider)
    });
    Ok(Report::new(accounts))
}

fn print_report(request: &Request, report: Report) -> i32 {
    let mut stdout = std::io::stdout().lock();
    let result = if request.json {
        serde_json::to_writer(&mut stdout, &report).is_ok() && writeln!(stdout).is_ok()
    } else {
        stdout.write_all(report.text().as_bytes()).is_ok()
    };
    if !result || stdout.flush().is_err() {
        return 4;
    }
    if report
        .accounts
        .iter()
        .any(|a| !a.quotas.is_empty() || !a.values.is_empty())
    {
        0
    } else {
        3
    }
}

pub(crate) fn run() -> Option<i32> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let command = args.first()?.to_str()?;
    if !matches!(command, "usage" | "--help" | "-h" | "--version" | "-V") {
        return None;
    }
    #[cfg(windows)]
    attach_terminal();
    match command {
        "--help" | "-h" => {
            println!("{HELP}");
            return Some(0);
        }
        "--version" | "-V" => {
            println!("OpenQuota {}", env!("CARGO_PKG_VERSION"));
            return Some(0);
        }
        _ => {}
    }
    let args: Vec<_> = args
        .iter()
        .map(|arg| arg.to_str().unwrap_or_default())
        .collect();
    if args == ["usage", "--help"] || args == ["usage", "-h"] {
        println!("{HELP}");
        return Some(0);
    }
    let Ok(request) = parse(&args) else {
        eprintln!("Invalid usage command. Run openquota usage --help.");
        return Some(2);
    };
    let Some(root) = dirs::data_dir() else {
        eprintln!("OpenQuota data folder unavailable.");
        return Some(4);
    };
    let db = root
        .join("io.github.deviffyy.openquota")
        .join("openquota.db");
    match read(&db, &request, Utc::now()) {
        Ok(report) => Some(print_report(&request, report)),
        Err(_) => {
            eprintln!("Could not read saved usage. Open OpenQuota to refresh.");
            Some(4)
        }
    }
}

#[cfg(windows)]
fn attach_terminal() {
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    // SAFETY: only query the process handle table. Never replace a caller's output pipe.
    unsafe {
        if GetStdHandle(STD_OUTPUT_HANDLE).is_null() {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

#[cfg(test)]
mod tests;
