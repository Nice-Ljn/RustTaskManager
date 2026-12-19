use std::collections::{HashMap, HashSet};

use super::{Group, Process, ProcessId, Row, Sort};

pub struct Application {
    pub summary: Process,
    pub members: Vec<usize>,
}

#[derive(Default)]
pub struct Applications {
    pub items: Vec<Application>,
    pub expanded: HashSet<ProcessId>,
}

impl Applications {
    pub fn rebuild(
        &mut self,
        rows: &mut Vec<Row>,
        processes: &[Process],
        sort: Sort,
        search: &str,
        grouped: bool,
        collapsed: &[bool; 3],
    ) {
        let expanded_applications: Vec<_> = self
            .items
            .iter()
            .filter(|app| self.expanded.contains(&app.summary.id) && !app.summary.desktop_shell)
            .filter_map(|app| {
                registered_id(&app.summary)
                    .zip(app.summary.session)
                    .map(|(key, session)| (app.summary.id, key.to_owned(), session))
            })
            .collect();
        self.items.clear();
        let mut owners = vec![None; processes.len()];
        let mut identities = HashMap::new();
        let by_pid: HashMap<_, _> = processes
            .iter()
            .enumerate()
            .map(|(index, process)| (process.id.pid, index))
            .collect();
        for (index, process) in processes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.group == Group::App)
        {
            let key = registered_id(process)
                .zip(process.session)
                .filter(|_| !process.desktop_shell);
            let application = key
                .and_then(|key| identities.get(&key).copied())
                .unwrap_or_else(|| {
                    let next = self.items.len();
                    self.items.push(Application {
                        summary: process.clone(),
                        members: Vec::new(),
                    });
                    if let Some(key) = key {
                        identities.insert(key, next);
                    }
                    next
                });
            // Toolhelp enumeration order can change between samples. When several
            // visible processes share an app ID, keep the oldest as its representative.
            let representative = &mut self.items[application].summary;
            let order = |p: &Process| (p.id.started == 0, p.id.started, p.id.pid);
            if order(process) < order(representative) {
                *representative = process.clone();
            }
            owners[index] = Some(application);
        }
        for (index, process) in processes.iter().enumerate() {
            if owners[index].is_some() || process.desktop_shell || process.group == Group::System {
                continue;
            }
            let mut child = process;
            loop {
                // A desktop AUMID (such as a browser profile or web app) is
                // just as specific as a packaged AUMID. An EXE path is shared
                // by unrelated instances and cannot identify a background owner.
                if let Some(app_id) = registered_id(child) {
                    owners[index] = child
                        .session
                        .and_then(|s| identities.get(&(app_id, s)).copied());
                    break;
                }
                let Some(&parent_index) = by_pid.get(&child.parent_pid) else {
                    break;
                };
                let parent = &processes[parent_index];
                if child.id.started == 0
                    || parent.id.started == 0
                    || child.id.started <= parent.id.started
                    || child.session.is_none()
                    || child.session != parent.session
                    || parent.group == Group::System
                    || parent.desktop_shell
                    || parent.name.eq_ignore_ascii_case("explorer.exe")
                {
                    break;
                }
                if let Some(application) = owners[parent_index] {
                    owners[index] = Some(application);
                    break;
                }
                child = parent;
            }
        }
        for (index, owner) in owners.iter().enumerate() {
            if let Some(owner) = *owner {
                self.items[owner].members.push(index);
            }
        }
        for application in &mut self.items {
            aggregate(application, processes);
            application
                .members
                .sort_unstable_by(|&a, &b| sort.compare(&processes[a], &processes[b]));
        }
        // Registered app identities survive a representative exiting. A reused
        // PID cannot carry its predecessor's expansion into a new process.
        for (previous, key, session) in expanded_applications {
            if previous.started == 0
                || by_pid
                    .get(&previous.pid)
                    .is_some_and(|&i| processes[i].id != previous)
            {
                continue;
            }
            if let Some(&index) = identities.get(&(key.as_str(), session)) {
                let representative = self.items[index].summary.id;
                if representative != previous && representative.started != 0 {
                    self.expanded.remove(&previous);
                    self.expanded.insert(representative);
                }
            }
        }
        self.expanded.retain(|id| {
            self.items.iter().any(|app| app.summary.id == *id)
                || by_pid
                    .get(&id.pid)
                    .is_some_and(|&i| processes[i].id == *id && !processes[i].services.is_empty())
        });
        rows.clear();
        for (index, application) in self.items.iter().enumerate() {
            if application
                .members
                .iter()
                .any(|&i| matches(&processes[i], search))
            {
                if application.members.len() > 1 {
                    rows.push(Row::Application(index));
                } else {
                    rows.push(Row::Process(application.members[0]));
                }
            }
        }
        rows.extend(processes.iter().enumerate().filter_map(|(index, p)| {
            (p.id.pid != 0 && owners[index].is_none() && matches(p, search))
                .then_some(Row::Process(index))
        }));
        let record = |row: Row| match row {
            Row::Application(index) => &self.items[index].summary,
            Row::Process(index) => &processes[index],
            _ => unreachable!(),
        };
        rows.sort_unstable_by(|&a, &b| {
            let (a, b) = (record(a), record(b));
            if grouped {
                a.group.cmp(&b.group).then_with(|| sort.compare(a, b))
            } else {
                sort.compare(a, b)
            }
        });
        let roots = std::mem::take(rows);
        for group in Group::ALL {
            if !grouped && group != Group::App {
                break;
            }
            let members: Vec<_> = roots
                .iter()
                .copied()
                .filter(|&row| !grouped || record(row).group == group)
                .collect();
            if members.is_empty() {
                continue;
            }
            if grouped {
                rows.push(Row::Group(group, members.len()));
                if collapsed[group as usize] && search.is_empty() {
                    continue;
                }
            }
            for row in members {
                rows.push(row);
                if let Row::Process(i) = row {
                    let host = &processes[i];
                    if self.expanded.contains(&host.id) || !search.is_empty() {
                        rows.extend(
                            (0..host.services.len()).map(|service| Row::Service(i, service)),
                        );
                    }
                }
                if let Row::Application(index) = row {
                    let application = &self.items[index];
                    if !search.is_empty() || self.expanded.contains(&application.summary.id) {
                        rows.extend(application.members.iter().filter_map(|&i| {
                            (search.is_empty() || matches(&processes[i], search))
                                .then_some(Row::Child(i))
                        }));
                    }
                }
            }
        }
    }
}

fn registered_id(process: &Process) -> Option<&str> {
    process
        .application
        .as_deref()
        .filter(|key| !key.is_empty() && !key.contains(['\\', '/']))
}

fn matches(process: &Process, search: &str) -> bool {
    let lowercase_search = search.to_lowercase();
    search.is_empty()
        || search.parse::<u32>().ok() == Some(process.id.pid)
        || process
            .windows
            .iter()
            .map(|(_, title)| title.as_str())
            .chain(
                process
                    .services
                    .iter()
                    .flat_map(|s| [s.name.as_ref(), s.display.as_ref()]),
            )
            .chain([
                &*process.name,
                process.label(),
                process.publisher.as_deref().unwrap_or(""),
                process.application.as_deref().unwrap_or(""),
                process.image.as_deref().unwrap_or(""),
            ])
            .any(|text| {
                if text.is_ascii() && search.is_ascii() {
                    text.as_bytes()
                        .windows(search.len())
                        .any(|part| part.eq_ignore_ascii_case(search.as_bytes()))
                } else {
                    text.to_lowercase().contains(&lowercase_search)
                }
            })
}

fn aggregate(application: &mut Application, processes: &[Process]) {
    let members = &application.members;
    let summary = &mut application.summary;
    let sum = |metric: fn(&Process) -> Option<u64>| {
        members.iter().try_fold(0u64, |total, &i| {
            Some(total.saturating_add(metric(&processes[i])?))
        })
    };
    summary.memory = sum(|p| p.memory);
    summary.disk = sum(|p| p.disk);
    summary.disk_activity = members.iter().try_fold(0.0f64, |total, &i| {
        Some((total + processes[i].disk_activity?).min(100.0))
    });
    summary.network = sum(|p| p.network);
    summary.cpu = members.iter().try_fold(0.0f64, |total, &i| {
        Some((total + processes[i].cpu?).min(100.0))
    });
    let gpu = members
        .iter()
        .filter_map(|&i| processes[i].gpu.map(|v| (i, v)))
        .max_by(|(_, a), (_, b)| a.total_cmp(b));
    summary.gpu = gpu.map(|(_, value)| value);
    summary.gpu_engine = gpu.and_then(|(i, _)| processes[i].gpu_engine.clone());
    let npu = members
        .iter()
        .filter_map(|&i| processes[i].npu.map(|v| (i, v)))
        .max_by(|(_, a), (_, b)| a.total_cmp(b));
    summary.npu = npu.map(|(_, v)| v);
    summary.npu_engine = npu.and_then(|(i, _)| processes[i].npu_engine.clone());
    summary.cpu_time = sum(|p| p.cpu_time);
    (summary.power, summary.power_trend) = summary.power_scale.calculate(summary);
    summary.hung = members.iter().any(|&i| processes[i].hung);
    summary.suspended = members
        .iter()
        .map(|&i| processes[i].suspended)
        .try_fold(true, |all, suspended| Some(all && suspended?));
    summary.efficient = members
        .iter()
        .map(|&i| processes[i].efficient)
        .try_fold(true, |all, efficient| Some(all && efficient?));
}

#[cfg(test)]
#[path = "../../../tests/task-manager/applications.rs"]
mod tests;
